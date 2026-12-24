//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn linked_export_semantic(
        &self,
        origin: Option<&str>,
    ) -> Option<LinkedExportSemantic> {
        let project = &self.linked_imports.as_ref()?.project;
        project.export_semantic(origin?)
    }

    pub(in crate::resolve) fn linked_semantic_value_type(
        &mut self,
        origin: Option<&str>,
    ) -> Option<usize> {
        let linked = self.linked_export_semantic(origin)?.value_type?;
        Some(self.intern_linked_semantic_type(&linked))
    }

    pub(in crate::resolve) fn apply_linked_callable_returns(
        &mut self,
        contracts: &mut [CallableContract],
        origin: Option<&str>,
    ) {
        let Some(semantic) = self.linked_export_semantic(origin) else {
            return;
        };
        let inferred = semantic
            .callable_returns
            .into_iter()
            .map(|(span, linked)| (span, self.intern_linked_semantic_type(&linked)))
            .collect::<Vec<_>>();
        apply_default_parameter_types(contracts, &semantic.default_parameter_types);
        for contract in contracts {
            if let Some((_, inferred)) = inferred.iter().find(|(span, _)| *span == contract.span) {
                contract.inferred_return_type = Some(*inferred);
            }
        }
    }

    pub(in crate::resolve) fn apply_linked_function_returns(
        &mut self,
        name: &str,
        origin: Option<&str>,
    ) {
        let Some(semantic) = self.linked_export_semantic(origin) else {
            return;
        };
        let inferred = semantic
            .callable_returns
            .into_iter()
            .map(|(span, linked)| (span, self.intern_linked_semantic_type(&linked)))
            .collect::<Vec<_>>();
        if let Some(contracts) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.function_contracts.get_mut(name))
        {
            apply_default_parameter_types(contracts, &semantic.default_parameter_types);
        }
        for (span, inferred) in inferred {
            self.set_function_inferred_return(name, span, inferred);
        }
    }

    pub(in crate::resolve) fn apply_linked_class_returns(
        &mut self,
        class_name: &str,
        origin: Option<&str>,
    ) {
        let Some(semantic) = self.linked_export_semantic(origin) else {
            return;
        };
        let inferred = semantic
            .callable_returns
            .into_iter()
            .map(|(span, linked)| (span, self.intern_linked_semantic_type(&linked)))
            .collect::<Vec<_>>();
        let Some(info) = self.classes.get_mut(class_name) else {
            return;
        };
        apply_default_parameter_types(&mut info.constructors, &semantic.default_parameter_types);
        for contracts in info
            .instance_methods
            .values_mut()
            .chain(info.static_methods.values_mut())
        {
            apply_default_parameter_types(contracts, &semantic.default_parameter_types);
            for contract in contracts {
                if let Some((_, inferred)) =
                    inferred.iter().find(|(span, _)| *span == contract.span)
                {
                    contract.inferred_return_type = Some(*inferred);
                }
            }
        }
    }

    pub(in crate::resolve) fn reexported_module(
        &self,
        origin: Option<&str>,
    ) -> Option<Rc<LinkedModule>> {
        let path = origin?.strip_suffix("::<namespace>")?;
        self.linked_imports.as_ref()?.project.module(path)
    }

    pub(in crate::resolve) fn linked_value_static_type(
        &mut self,
        value: &LinkedValue,
        module: &LinkedModule,
        origin: Option<&str>,
    ) -> Option<usize> {
        if matches!(value, LinkedValue::Namespace) {
            if let Some(module) = self.reexported_module(origin) {
                return Some(self.module_namespace_type(&module));
            }
        }
        if !matches!(value, LinkedValue::Class { .. }) {
            if let Some(type_id) = self.linked_semantic_value_type(origin) {
                return Some(type_id);
            }
        }
        let definition = self.register_linked_namespace_member_module(origin, module);
        let module = definition.as_deref().unwrap_or(module);
        match value {
            LinkedValue::Variable {
                type_node,
                initializer,
                ..
            } => {
                if let Some(type_node) = type_node {
                    let rewritten = self.rewrite_linked_type_node(type_node, module);
                    self.static_type_for_annotation(&rewritten)
                } else {
                    let initializer = initializer
                        .as_ref()
                        .and_then(|expression| self.rewrite_linked_expression(expression))?;
                    self.static_type_for_expression(&initializer)
                }
            }
            LinkedValue::Class { canonical, .. } => Some(self.constructor_static_type(canonical)),
            LinkedValue::Enum { canonical, .. } => {
                Some(self.intern_type(StaticType::Enum(canonical.clone())))
            }
            LinkedValue::Annotation(_) | LinkedValue::Macro(_) => None,
            LinkedValue::Functions(functions) => {
                let signatures = functions
                    .iter()
                    .map(|function| {
                        let function = self.rewrite_linked_function(function, module);
                        let contract = self.callable_contract(
                            function.span,
                            MemberAccess::Public,
                            &function.type_parameters,
                            &function.parameters,
                            function.return_type.as_ref(),
                            false,
                            function.is_async && !function.is_generator,
                            false,
                        );
                        self.static_function_signature_for_contract(&contract)
                    })
                    .collect::<Vec<_>>();
                (!signatures.is_empty())
                    .then(|| self.intern_type(StaticType::Function { signatures }))
            }
            LinkedValue::Expression(expression) => {
                let expression = self.rewrite_linked_expression(expression)?;
                self.static_type_for_expression(&expression)
            }
            LinkedValue::Namespace => Some(self.intern_type(StaticType::Object)),
        }
    }

    pub(in crate::resolve) fn linked_module_for_specifier(
        &self,
        specifier: &str,
    ) -> Option<Rc<LinkedModule>> {
        self.linked_imports.as_ref()?.resolve_module(specifier)
    }

    pub(in crate::resolve) fn module_namespace_type(&mut self, module: &Rc<LinkedModule>) -> usize {
        if let Some(type_id) = self.module_namespace_type_ids.get(&module.path) {
            return *type_id;
        }
        self.register_linked_module_types(module);
        let name = format!("module({})", module.path.display());
        let type_id = self.intern_type(StaticType::Interface(name));
        self.module_namespace_type_ids
            .insert(module.path.clone(), type_id);
        self.module_namespace_types.insert(type_id, module.clone());
        type_id
    }

    pub(in crate::resolve) fn module_initialization_error_type(
        &mut self,
        module: &Rc<LinkedModule>,
    ) -> usize {
        if let Some(type_id) = self
            .module_initialization_error_type_ids
            .get(&module.path)
            .copied()
        {
            return type_id;
        }
        let module_load_error = self.error_base_type();
        let linked_modules = self
            .linked_imports
            .as_ref()
            .map(|environment| environment.project.modules().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for error_module in &linked_modules {
            self.register_linked_module_types(error_module);
        }
        let mut errors = vec![module_load_error];
        for error in module.initialization_errors.clone() {
            if let Some(type_id) = self.static_type_for_annotation(&error) {
                if !matches!(self.types.get(type_id), Some(StaticType::Unknown)) {
                    errors.push(type_id);
                }
            }
        }
        let type_id = self.intern_union(errors);
        self.module_initialization_error_type_ids
            .insert(module.path.clone(), type_id);
        type_id
    }
}
