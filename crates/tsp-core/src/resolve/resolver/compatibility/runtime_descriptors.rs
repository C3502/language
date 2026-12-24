//! Resolver compatibility: runtime descriptors.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn descriptor_callable(
        &self,
        qualified: &str,
        span: Span,
    ) -> DescriptorCallable {
        DescriptorCallable {
            origin: self
                .linked_origin_for_name(qualified)
                .unwrap_or_else(|| qualified.to_owned()),
            span,
        }
    }

    pub(in crate::resolve) fn function_descriptor_callable(
        &self,
        function: &FunctionDeclaration,
    ) -> DescriptorCallable {
        let name = if function.name.name.is_empty() {
            "default"
        } else {
            &function.name.name
        };
        self.descriptor_callable(&self.current_qualified_name(name), function.span)
    }

    pub(in crate::resolve) fn bind_callable_type_parameters(
        &mut self,
        parameters: &[TypeParameter],
        owner: Option<&DescriptorCallable>,
    ) {
        for (index, parameter) in parameters.iter().enumerate() {
            let name = &parameter.name.name;
            let type_id = self.fresh_type_parameter(name);
            let scope = self.scopes.last_mut().expect("scope exists");
            scope.runtime_type_parameters.insert(name.clone(), type_id);
            scope.type_parameters.insert(name.clone());
            if let Some(owner) = owner {
                self.runtime_type_parameters
                    .insert(type_id, owner.parameter(index));
            }
        }
    }

    pub(in crate::resolve) fn lookup_runtime_type_parameter(&self, name: &str) -> Option<usize> {
        let scope =
            self.scopes.iter().rev().find(|scope| {
                scope.type_parameters.contains(name) || scope.types.contains_key(name)
            })?;
        scope.runtime_type_parameters.get(name).copied()
    }

    pub(in crate::resolve) fn record_runtime_type_import(
        &mut self,
        import: &LinkedType,
        type_only: bool,
    ) {
        if let Some(canonical) = import.canonical() {
            self.runtime_type_imports
                .entry(canonical.to_owned())
                .and_modify(|available| *available |= !type_only)
                .or_insert(!type_only);
        }
    }

    pub(in crate::resolve) fn check_runtime_target(&mut self, target: &TypeNode) {
        let descriptor = self.annotation_descriptor(target);
        let kind = RuntimeDescriptorKind::RuntimeCheck;
        if descriptor.supports(kind) {
            for parameter in descriptor.parameters {
                self.runtime_descriptors.require(parameter, kind);
            }
        } else {
            self.diagnostics.push(Diagnostic::error_with_code(
                target.span,
                "runtime-check-unavailable",
                "this check requires a runtime type descriptor; use a runtime import and a checkable target type",
            ));
        }
    }

    pub(in crate::resolve) fn annotation_descriptor(
        &mut self,
        target: &TypeNode,
    ) -> DescriptorArgument {
        self.describe_annotation_descriptor(
            target,
            self.scopes.len(),
            &HashMap::new(),
            &mut HashSet::new(),
        )
    }

    pub(in crate::resolve) fn record_generic_call_descriptors(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
        type_arguments: &[TypeNode],
        span: Span,
    ) {
        let Some(owner) = &contract.descriptor_owner else {
            return;
        };
        for (index, formal) in contract.type_parameters.iter().enumerate() {
            let Some(argument_type) = substitutions.get(&formal.name.name).copied() else {
                continue;
            };
            let site = self.descriptor_use(
                &formal.name.name,
                argument_type,
                type_arguments.get(index),
                span,
            );
            self.runtime_descriptors.call(owner.parameter(index), site);
        }
    }

    pub(in crate::resolve) fn record_static_call_descriptors(
        &mut self,
        signature: &StaticFunctionSignature,
        substitutions: &HashMap<usize, usize>,
        type_arguments: &[TypeNode],
        span: Span,
    ) {
        for (index, formal) in signature.type_parameters.iter().enumerate() {
            if let Some(slot) = self.runtime_type_parameters.get(&formal.type_id).cloned() {
                let name = self.display_static_type(formal.type_id);
                let site = self.descriptor_use(
                    &name,
                    substitutions[&formal.type_id],
                    type_arguments.get(index),
                    span,
                );
                self.runtime_descriptors.call(slot, site);
            }
        }
    }

    pub(in crate::resolve) fn is_generic_callback(&self, ty: usize) -> bool {
        matches!(self.types.get(ty), Some(StaticType::Function { signatures }) if signatures.iter().any(|sig| !sig.type_parameters.is_empty()))
    }

    pub(in crate::resolve) fn record_contract_callback_descriptors(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
        arguments: &[CallArgument],
        trailing: Option<&ArrowFunctionExpression>,
        span: Span,
    ) {
        let Some(actuals) = self.static_call_arguments(arguments, trailing) else {
            return;
        };
        let rest_index = contract.parameters.iter().position(|p| p.is_rest);
        for (index, argument) in actuals.iter().enumerate() {
            let Some(actual) = argument.ty.filter(|ty| self.is_generic_callback(*ty)) else {
                continue;
            };
            let Some(formal) = callable_parameter_for_argument(&contract.parameters, index) else {
                continue;
            };
            if let Some(expected) =
                self.resolved_expected_argument_type(formal, index, rest_index, substitutions)
            {
                self.record_callback_instantiation(
                    expected,
                    actual,
                    argument.expression.map_or(span, |expr| expr.span),
                );
            }
        }
    }

    pub(in crate::resolve) fn descriptor_use(
        &mut self,
        formal: &str,
        argument_type: usize,
        explicit: Option<&TypeNode>,
        span: Span,
    ) -> DescriptorUse {
        let argument = if let Some(explicit) = explicit {
            self.annotation_descriptor(explicit)
        } else {
            self.static_type_descriptor(argument_type, &mut HashSet::new())
        };
        DescriptorUse {
            module: self.current_module.clone(),
            span: explicit.map_or(span, |argument| argument.span),
            formal: formal.to_owned(),
            argument,
        }
    }

    pub(in crate::resolve) fn check_constructor_runtime_descriptors(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) {
        let owner = if let Some(identifier) = direct_identifier(callee) {
            self.lookup(&identifier.name).and_then(|binding| {
                if binding.kind == BindingKind::Class {
                    self.value_class_name(&identifier.name)
                } else {
                    self.binding_constructor_owner(binding)
                }
            })
        } else {
            self.static_type_for_expression(callee)
                .and_then(|type_id| self.constructor_owner_for_static_type(type_id))
        };
        let Some(owner) = owner else {
            return;
        };
        let Some(info) = self.classes.get(&owner).filter(|info| {
            !info.type_parameters.is_empty()
                || info
                    .constructors
                    .iter()
                    .any(|constructor| constructor.descriptor_owner.is_some())
        }) else {
            return;
        };
        let Some(descriptor_owner) = info.descriptor_owner.clone() else {
            return;
        };
        let formals = info.type_parameters.clone();
        let constructors = info.constructors.clone();
        if constructors
            .iter()
            .any(|constructor| constructor.descriptor_owner.is_some())
        {
            if let Some((selected, substitutions)) = self.class_constructor_substitutions(
                &owner,
                &formals,
                &constructors,
                type_arguments,
                arguments,
                trailing_closure,
                None,
            ) {
                self.record_generic_call_descriptors(
                    &constructors[selected],
                    &substitutions,
                    type_arguments.get(formals.len()..).unwrap_or_default(),
                    callee.span,
                );
            }
        }
        let instance = self.class_constructor_result_type(
            &owner,
            type_arguments,
            arguments,
            trailing_closure,
            None,
        );
        let actuals = match instance.and_then(|type_id| self.types.get(type_id)) {
            Some(StaticType::GenericClass { arguments, .. }) => arguments.clone(),
            Some(StaticType::Promise { value, error }) => vec![*value, *error],
            _ => return,
        };
        let kind = RuntimeDescriptorKind::TypeIdentity;
        for (index, (formal, actual)) in formals.iter().zip(actuals).enumerate() {
            let site = self.descriptor_use(
                &formal.name.name,
                actual,
                type_arguments.get(index),
                callee.span,
            );
            let parameter = descriptor_owner.parameter(index);
            self.runtime_descriptors.require(parameter.clone(), kind);
            self.runtime_descriptors.call(parameter, site);
        }
    }
}
