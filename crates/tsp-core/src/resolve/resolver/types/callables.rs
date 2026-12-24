//! Resolver types: callables.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn namespace_member_expression_type(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        let (namespace, member) = self.namespace_member_access(expression)?;
        self.namespace_member_static_type(&namespace, &member)
    }

    pub(in crate::resolve) fn static_function_signature_for_contract(
        &mut self,
        contract: &CallableContract,
    ) -> StaticFunctionSignature {
        self.static_function_signature_for_contract_with_substitutions(contract, &HashMap::new())
    }

    pub(in crate::resolve) fn static_function_signature_for_contract_with_substitutions(
        &mut self,
        contract: &CallableContract,
        base_substitutions: &HashMap<String, usize>,
    ) -> StaticFunctionSignature {
        let mut substitutions = base_substitutions.clone();
        let mut parameter_type_ids = Vec::with_capacity(contract.type_parameters.len());
        for parameter in &contract.type_parameters {
            let type_id = self.fresh_type_parameter(&parameter.name.name);
            substitutions.insert(parameter.name.name.clone(), type_id);
            parameter_type_ids.push(type_id);
        }
        let type_parameters = contract
            .type_parameters
            .iter()
            .zip(parameter_type_ids)
            .map(|(parameter, type_id)| StaticTypeParameter {
                type_id,
                constraint: parameter.constraint.as_ref().and_then(|constraint| {
                    self.static_type_for_annotation_inner(
                        constraint,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                }),
                default: parameter.default.as_ref().and_then(|default| {
                    self.static_type_for_annotation_inner(
                        default,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                }),
            })
            .collect();
        let parameters = contract
            .parameters
            .iter()
            .map(|parameter| {
                let type_id = parameter
                    .type_node
                    .as_ref()
                    .and_then(|type_node| {
                        self.static_type_for_annotation_inner(
                            type_node,
                            &substitutions,
                            &mut HashSet::new(),
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticFunctionParameter {
                    type_id,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                }
            })
            .collect();
        let mut return_type = contract.inferred_return_type.unwrap_or_else(|| {
            contract
                .return_type
                .as_ref()
                .and_then(|return_type| {
                    self.static_type_for_annotation_inner(
                        return_type,
                        &substitutions,
                        &mut HashSet::new(),
                    )
                })
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
        });
        if contract.is_async
            && !matches!(
                self.types.get(return_type),
                Some(StaticType::Promise { .. })
            )
        {
            let error = self.intern_type(StaticType::Never);
            return_type = self.intern_type(StaticType::Promise {
                value: return_type,
                error,
            });
        }
        StaticFunctionSignature {
            type_parameters,
            parameters,
            return_type,
            is_construct: contract.is_construct,
            constructor_owner: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn callable_contract(
        &mut self,
        span: Span,
        access: MemberAccess,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        return_type: Option<&TypeNode>,
        optional: bool,
        is_async: bool,
        is_construct: bool,
    ) -> CallableContract {
        CallableContract {
            span,
            is_std_parse_ast: false,
            descriptor_owner: None,
            namespace_block: None,
            access,
            type_parameters: type_parameters.to_vec(),
            parameters: self.parameter_contracts(parameters),
            return_type: return_type.cloned(),
            inferred_return_type: None,
            optional,
            is_async,
            is_construct,
        }
    }

    pub(in crate::resolve) fn parameter_contracts(
        &mut self,
        parameters: &[Parameter],
    ) -> Vec<ParameterContract> {
        let infer_defaults = parameters.iter().any(parameter_infers_default);
        if infer_defaults {
            self.push_scope();
        }
        let mut contracts: Vec<ParameterContract> = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            let mut annotation = parameter.type_node.clone();
            if infer_defaults {
                if annotation.is_none() {
                    if let Some(default) = &parameter.default_value {
                        // Retain a previous parameter's symbolic generic annotation.
                        if let ExpressionKind::Identifier(id) = &default.kind {
                            annotation = parameters
                                .iter()
                                .zip(&contracts)
                                .rev()
                                .find(|(earlier, _)| {
                                    earlier
                                        .pattern
                                        .as_identifier()
                                        .is_some_and(|name| name.name == id.name)
                                        && !earlier.optional
                                })
                                .and_then(|(_, contract)| contract.type_node.clone());
                        }
                        if annotation.is_none() {
                            annotation = self
                                .inferred_default_type(default)
                                .and_then(|id| self.type_node_for_static_type_argument(id));
                        }
                    }
                }
                self.declare_binding_pattern(&parameter.pattern, BindingKind::Parameter, true);
                let type_id = annotation
                    .as_ref()
                    .and_then(|node| self.static_type_for_annotation(node));
                if let Some(name) = parameter.pattern.as_identifier() {
                    self.set_binding_type(&name.name, type_id);
                } else {
                    self.apply_binding_pattern_type(&parameter.pattern, type_id, false);
                }
            }
            contracts.push(ParameterContract {
                span: parameter.span,
                type_node: annotation,
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
            });
        }
        if infer_defaults {
            self.pop_scope();
        }
        contracts
    }

    pub(in crate::resolve) fn inferred_default_type(
        &mut self,
        default: &Expression,
    ) -> Option<usize> {
        let inferred = self.static_type_for_expression(default)?;
        Some(self.widen_literal_type(inferred))
    }

    pub(in crate::resolve) fn callable_static_type(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        return_type: Option<&TypeNode>,
        inferred_return_type: Option<usize>,
        is_async: bool,
    ) -> usize {
        let mut contract = self.callable_contract(
            Span::empty(0),
            MemberAccess::Public,
            type_parameters,
            parameters,
            return_type,
            false,
            is_async,
            false,
        );
        contract.inferred_return_type = inferred_return_type;
        let signature = self.static_function_signature_for_contract(&contract);
        self.intern_type(StaticType::Function {
            signatures: vec![signature],
        })
    }

    pub(in crate::resolve) fn arrow_function_static_type(
        &mut self,
        arrow: &ArrowFunctionExpression,
        contextual: Option<&StaticFunctionSignature>,
    ) -> Option<usize> {
        if let Some(type_id) = self
            .expression_static_types
            .get(&(arrow.span.start, arrow.span.end))
            .copied()
        {
            return Some(type_id);
        }

        if arrow.type_parameters.is_empty() {
            return Some(self.arrow_static_type_in_scope(arrow, contextual));
        }
        self.push_function_scope();
        self.bind_arrow_type_parameters(arrow);
        let type_id = self.arrow_static_type_in_scope(arrow, contextual);
        self.pop_scope();
        Some(type_id)
    }

    pub(in crate::resolve) fn bind_arrow_type_parameters(
        &mut self,
        arrow: &ArrowFunctionExpression,
    ) {
        if arrow.type_parameters.is_empty() {
            return;
        }
        let owner = self.descriptor_callable("<arrow>", arrow.span);
        self.bind_callable_type_parameters(&arrow.type_parameters, Some(&owner));
    }

    pub(in crate::resolve) fn arrow_static_type_in_scope(
        &mut self,
        arrow: &ArrowFunctionExpression,
        contextual: Option<&StaticFunctionSignature>,
    ) -> usize {
        let type_parameters = if arrow.type_parameters.is_empty() {
            contextual
                .map(|sig| sig.type_parameters.clone())
                .unwrap_or_default()
        } else {
            arrow
                .type_parameters
                .iter()
                .map(|formal| StaticTypeParameter {
                    type_id: self
                        .lookup_runtime_type_parameter(&formal.name.name)
                        .expect("arrow type parameters are bound"),
                    constraint: formal
                        .constraint
                        .as_ref()
                        .and_then(|node| self.static_type_for_annotation(node)),
                    default: formal
                        .default
                        .as_ref()
                        .and_then(|node| self.static_type_for_annotation(node)),
                })
                .collect()
        };
        let parameters = arrow
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                let type_id = parameter
                    .type_node
                    .as_ref()
                    .and_then(|type_node| self.static_type_for_annotation(type_node))
                    .or_else(|| {
                        contextual
                            .and_then(|contextual| contextual.parameters.get(index))
                            .map(|parameter| parameter.type_id)
                    })
                    .or_else(|| {
                        parameter
                            .default_value
                            .as_ref()
                            .and_then(|default| self.inferred_default_type(default))
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticFunctionParameter {
                    type_id,
                    optional: parameter.optional || parameter.default_value.is_some(),
                    is_rest: parameter.is_rest,
                }
            })
            .collect::<Vec<_>>();

        let annotated_return_type = arrow
            .return_type
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        let mut return_type = annotated_return_type
            .or_else(|| {
                self.arrow_return_overrides
                    .get(&(arrow.span.start, arrow.span.end))
                    .copied()
            })
            .or_else(|| contextual.map(|contextual| contextual.return_type))
            .unwrap_or_else(|| match &arrow.body {
                ArrowFunctionBody::Expression(expression) => self
                    .static_type_for_expression(expression)
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
                ArrowFunctionBody::Block(_) => self.intern_type(StaticType::Unknown),
            });
        if arrow.is_async
            && arrow.return_type.is_none()
            && !matches!(
                self.types.get(return_type),
                Some(StaticType::Promise { .. })
            )
        {
            let error = self.intern_type(StaticType::Never);
            return_type = self.intern_type(StaticType::Promise {
                value: return_type,
                error,
            });
        }

        self.intern_type(StaticType::Function {
            signatures: vec![StaticFunctionSignature {
                type_parameters,
                parameters,
                return_type,
                is_construct: false,
                constructor_owner: None,
            }],
        })
    }
}
