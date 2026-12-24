//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn constructor_call_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_type: Option<usize>,
    ) -> Option<usize> {
        let Some(identifier) = direct_identifier(callee) else {
            return self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_type,
            );
        };
        let Some(class_name) = self.value_class_name(&identifier.name) else {
            return self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_type,
            );
        };
        self.class_constructor_result_type(
            &class_name,
            type_arguments,
            arguments,
            trailing_closure.is_some(),
            contextual_type,
        )
    }

    pub(in crate::resolve) fn class_constructor_result_type(
        &mut self,
        class_name: &str,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_type: Option<usize>,
    ) -> Option<usize> {
        let internal_name = internal_std_type_name(class_name);
        if class_name == "Promise" || internal_name == Some("Promise") {
            let value = type_arguments
                .first()
                .and_then(|argument| self.static_type_for_annotation(argument))
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
            let error = type_arguments
                .get(1)
                .and_then(|argument| self.static_type_for_annotation(argument))
                .unwrap_or_else(|| self.intern_type(StaticType::Never));
            return Some(self.intern_type(StaticType::Promise { value, error }));
        }
        if !self.classes.contains_key(class_name) {
            let arguments = type_arguments
                .iter()
                .map(|argument| self.static_type_for_annotation(argument))
                .collect::<Option<Vec<_>>>()?;
            let instance = match (class_name, arguments.as_slice()) {
                ("Array", [element]) => StaticType::Array(*element),
                (_, []) => StaticType::Class(class_name.to_owned()),
                _ => StaticType::GenericClass {
                    name: class_name.to_owned(),
                    arguments,
                },
            };
            return Some(self.intern_type(instance));
        }

        let (parameters, constructors) = self
            .classes
            .get(class_name)
            .map(|info| (info.type_parameters.clone(), info.constructors.clone()))
            .unwrap_or_default();
        if parameters.is_empty() {
            return Some(self.intern_type(StaticType::Class(class_name.to_owned())));
        }

        let substitutions = self
            .class_constructor_substitutions(
                class_name,
                &parameters,
                &constructors,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_type,
            )
            .map(|(_, substitutions)| substitutions);
        let mut substitutions = match substitutions {
            Some(substitutions) => substitutions,
            None => {
                let mut substitutions = HashMap::new();
                for (parameter, argument) in parameters.iter().zip(type_arguments) {
                    let type_id = self.static_type_for_annotation(argument)?;
                    substitutions.insert(parameter.name.name.clone(), type_id);
                }
                for parameter in &parameters {
                    if substitutions.contains_key(&parameter.name.name) {
                        continue;
                    }
                    let default = parameter.default.as_ref()?;
                    let type_id = self.static_type_for_annotation(default)?;
                    substitutions.insert(parameter.name.name.clone(), type_id);
                }
                substitutions
            }
        };
        self.fill_unresolved_class_parameters(
            class_name,
            &parameters,
            &mut substitutions,
            contextual_type,
        );
        let arguments = parameters
            .iter()
            .map(|parameter| substitutions.get(&parameter.name.name).copied())
            .collect::<Option<Vec<_>>>()?;
        let instance = if internal_name == Some("Array") && arguments.len() == 1 {
            StaticType::Array(arguments[0])
        } else {
            StaticType::GenericClass {
                name: class_name.to_owned(),
                arguments,
            }
        };
        Some(self.intern_type(instance))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn class_constructor_substitutions(
        &mut self,
        class_name: &str,
        class_parameters: &[TypeParameter],
        constructors: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_type: Option<usize>,
    ) -> Option<(usize, HashMap<String, usize>)> {
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut candidates = Vec::new();
        for (index, constructor) in constructors.iter().enumerate() {
            if !Self::callable_accepts_argument_count(constructor, argument_count) {
                continue;
            }
            let mut inference_contract = constructor.clone();
            inference_contract.type_parameters = class_parameters.to_vec();
            inference_contract.type_parameters.extend(
                constructor
                    .type_parameters
                    .iter()
                    .filter(|parameter| {
                        !class_parameters
                            .iter()
                            .any(|class_parameter| class_parameter.name.name == parameter.name.name)
                    })
                    .cloned(),
            );
            if let Some(node) = self.class_instance_type_node(class_name, class_parameters) {
                inference_contract.return_type = Some(node);
            }
            for parameter in &mut inference_contract.type_parameters {
                if parameter.default.is_none()
                    && parameter.constraint.is_none()
                    && class_parameters
                        .iter()
                        .any(|class_parameter| class_parameter.name.name == parameter.name.name)
                {
                    parameter.default = std_type_node("unknown");
                }
            }
            if let Ok(substitutions) = self.call_substitutions_with_context(
                &inference_contract,
                type_arguments,
                arguments,
                &HashMap::new(),
                contextual_type,
                true,
            ) {
                let mut substitutions = substitutions;
                for (index, parameter) in class_parameters.iter().enumerate() {
                    if index < type_arguments.len() || parameter.default.is_some() {
                        continue;
                    }
                    if let Some(type_id) = substitutions.get(&parameter.name.name).copied() {
                        substitutions.insert(
                            parameter.name.name.clone(),
                            self.widen_literal_type(type_id),
                        );
                    }
                }
                candidates.push((index, substitutions));
            }
        }
        let mut best = candidates.iter().filter(|(index, substitutions)| {
            !candidates.iter().any(|(other, other_substitutions)| {
                other != index
                    && self.contract_more_specific(
                        &constructors[*other],
                        other_substitutions,
                        &constructors[*index],
                        substitutions,
                    )
            })
        });
        let selected = best.next()?;
        best.next().is_none().then(|| selected.clone())
    }

    pub(in crate::resolve) fn class_instance_type_node(
        &self,
        class_name: &str,
        parameters: &[TypeParameter],
    ) -> Option<TypeNode> {
        let span = Span::empty(0);
        Some(TypeNode {
            span,
            kind: TypeNodeKind::Named {
                name: Identifier::new(span, class_name.to_owned()),
                arguments: parameters
                    .iter()
                    .map(|parameter| TypeNode {
                        span,
                        kind: TypeNodeKind::Named {
                            name: Identifier::new(span, parameter.name.name.clone()),
                            arguments: Vec::new(),
                        },
                    })
                    .collect(),
            },
        })
    }

    pub(in crate::resolve) fn fill_unresolved_class_parameters(
        &mut self,
        class_name: &str,
        parameters: &[TypeParameter],
        substitutions: &mut HashMap<String, usize>,
        contextual_type: Option<usize>,
    ) {
        let unresolved = parameters
            .iter()
            .filter(|parameter| !substitutions.contains_key(&parameter.name.name))
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        if unresolved.is_empty() {
            return;
        }
        if let Some(contextual_type) = contextual_type {
            if let Some(node) = self.class_instance_type_node(class_name, parameters) {
                let _ = self.infer_generic_type_arguments(
                    &node,
                    contextual_type,
                    &unresolved,
                    substitutions,
                );
            }
        }
        for parameter in parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            if parameter.constraint.is_none() && parameter.default.is_none() {
                let unknown = self.intern_type(StaticType::Unknown);
                substitutions.insert(parameter.name.name.clone(), unknown);
            }
        }
    }

    pub(in crate::resolve) fn constructor_value_call_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_type: Option<usize>,
    ) -> Option<usize> {
        let type_id = self.static_type_for_expression(callee)?;
        if let Some(owner) = self.constructor_owner_for_static_type(type_id) {
            if self.classes.contains_key(&owner) {
                return self.class_constructor_result_type(
                    &owner,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    contextual_type,
                );
            }
        }
        let signatures = match self.types.get(type_id).cloned() {
            Some(StaticType::Function { signatures }) => signatures,
            Some(StaticType::Interface(_) | StaticType::GenericInterface { .. }) => {
                self.interface_construct_signatures(type_id)?
            }
            _ => return None,
        };
        let signatures = signatures
            .into_iter()
            .filter(|signature| signature.is_construct)
            .collect::<Vec<_>>();
        self.static_signatures_call_return(
            &signatures,
            type_arguments,
            arguments,
            trailing_closure,
            None,
        )
    }
}
