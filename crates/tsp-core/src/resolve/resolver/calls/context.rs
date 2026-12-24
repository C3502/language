//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn contextual_callback_function_type(
        &mut self,
        callee: &Expression,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> Option<usize> {
        if let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        {
            if let Some((value, error)) = self.promise_receiver(object) {
                let parameter = match (property.name.as_str(), argument_index) {
                    ("then", 0) => Some(value),
                    ("then", 1) | ("catch", 0) => Some(error),
                    ("finally", 0) => None,
                    _ => return None,
                };
                let unknown = self.intern_type(StaticType::Unknown);
                let parameters = parameter
                    .map(|type_id| StaticFunctionParameter {
                        type_id,
                        optional: false,
                        is_rest: false,
                    })
                    .into_iter()
                    .collect();
                return Some(self.intern_type(StaticType::Function {
                    signatures: vec![StaticFunctionSignature {
                        type_parameters: Vec::new(),
                        parameters,
                        return_type: unknown,
                        is_construct: false,
                        constructor_owner: None,
                    }],
                }));
            }
        }
        let contracts = self.callable_contracts_for_callee(callee, is_new)?;
        let mut candidates = Vec::new();
        for instance in contracts {
            let Some(type_node) = instance
                .contract
                .parameters
                .get(argument_index)
                .and_then(|parameter| parameter.type_node.as_ref())
            else {
                continue;
            };
            let substitutions = self.contextual_callback_substitutions(
                callee,
                &instance,
                is_new,
                argument_index,
                arguments,
                type_arguments,
            );
            let Some(function_type) = self.static_type_for_annotation_inner(
                type_node,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let function_type = match self.types.get(function_type).cloned() {
                Some(StaticType::Function { .. }) => function_type,
                Some(StaticType::Interface(_) | StaticType::GenericInterface { .. }) => {
                    let Some(signatures) = self.interface_function_signatures(function_type) else {
                        continue;
                    };
                    self.intern_type(StaticType::Function { signatures })
                }
                _ => continue,
            };
            if !candidates.contains(&function_type) {
                candidates.push(function_type);
            }
        }
        if candidates.len() > 1 {
            if let Some(merged) = self.merged_contextual_callback_type(&candidates) {
                return Some(merged);
            }
        }
        (candidates.len() == 1).then(|| candidates[0])
    }

    /// Overloads may agree on the callback's parameter types while differing
    /// only in the callback's return type (for example a synchronous and an
    /// asynchronous mapper overload). In that case the parameters can still be
    /// typed contextually; the body's inferred return type then selects the
    /// overload.
    pub(in crate::resolve) fn merged_contextual_callback_type(
        &mut self,
        candidates: &[usize],
    ) -> Option<usize> {
        let mut signatures = Vec::new();
        for candidate in candidates {
            let Some(StaticType::Function {
                signatures: candidate_signatures,
            }) = self.types.get(*candidate).cloned()
            else {
                return None;
            };
            let [signature] = candidate_signatures.as_slice() else {
                return None;
            };
            if !signature.type_parameters.is_empty() {
                return None;
            }
            signatures.push(signature.clone());
        }
        let first = signatures.first()?;
        if signatures.iter().skip(1).any(|signature| {
            signature.parameters.len() != first.parameters.len()
                || signature
                    .parameters
                    .iter()
                    .zip(&first.parameters)
                    .any(|(left, right)| {
                        left.type_id != right.type_id
                            || left.optional != right.optional
                            || left.is_rest != right.is_rest
                    })
        }) {
            return None;
        }
        let shared_return = if signatures
            .iter()
            .all(|signature| signature.return_type == first.return_type)
        {
            first.return_type
        } else {
            self.intern_type(StaticType::Unknown)
        };
        Some(self.intern_type(StaticType::Function {
            signatures: vec![StaticFunctionSignature {
                type_parameters: Vec::new(),
                parameters: first.parameters.clone(),
                return_type: shared_return,
                is_construct: false,
                constructor_owner: None,
            }],
        }))
    }

    pub(in crate::resolve) fn contextual_callback_substitutions(
        &mut self,
        callee: &Expression,
        instance: &CallableContractInstance,
        is_new: bool,
        argument_index: usize,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> HashMap<String, usize> {
        let contract = &instance.contract;
        let mut parameters = if is_new {
            Vec::new()
        } else {
            contract.type_parameters.clone()
        };
        let base_substitutions = instance.substitutions.clone();
        if is_new {
            if let Some(identifier) = direct_identifier(callee) {
                if let Some(info) = self.classes.get(&identifier.name) {
                    for parameter in &info.type_parameters {
                        if parameters
                            .iter()
                            .any(|candidate| candidate.name.name == parameter.name.name)
                        {
                            continue;
                        }
                        parameters.push(parameter.clone());
                    }
                }
            }
            for parameter in &contract.type_parameters {
                if parameters
                    .iter()
                    .any(|candidate| candidate.name.name == parameter.name.name)
                {
                    continue;
                }
                parameters.push(parameter.clone());
            }
        }

        let mut inference_contract = contract.clone();
        inference_contract.type_parameters = parameters.clone();
        let mut substitutions = self
            .call_substitutions(
                &inference_contract,
                type_arguments,
                arguments.get(..argument_index).unwrap_or_default(),
                &base_substitutions,
            )
            .unwrap_or(base_substitutions);
        for parameter in parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let unknown = self.intern_type(StaticType::Unknown);
            substitutions.insert(parameter.name.name, unknown);
        }
        substitutions
    }

    pub(in crate::resolve) fn contextual_argument_type(
        &mut self,
        callee: &Expression,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> Option<usize> {
        self.contextual_argument_type_with_options(
            callee,
            argument_index,
            is_new,
            arguments,
            type_arguments,
            false,
        )
    }

    /// Contextual type for an array literal argument. Unlike general
    /// argument typing, unresolved type parameters may still appear as
    /// `unknown` placeholders: the literal's shape can then supply the
    /// element types during inference (for example `new Map([["a", 1]])`).
    pub(in crate::resolve) fn contextual_array_literal_argument_type(
        &mut self,
        callee: &Expression,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) -> Option<usize> {
        self.contextual_argument_type_with_options(
            callee,
            argument_index,
            is_new,
            arguments,
            type_arguments,
            true,
        )
    }

    pub(in crate::resolve) fn contextual_argument_type_with_options(
        &mut self,
        callee: &Expression,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
        allow_unknown: bool,
    ) -> Option<usize> {
        let contracts = self.callable_contracts_for_callee(callee, is_new)?;
        let mut candidates = Vec::new();
        for instance in contracts {
            let contract = &instance.contract;
            let Some(parameter) =
                callable_parameter_for_argument(&contract.parameters, argument_index)
            else {
                continue;
            };
            if parameter.type_node.is_none() {
                continue;
            }
            let substitutions = self.contextual_callback_substitutions(
                callee,
                &instance,
                is_new,
                argument_index,
                arguments,
                type_arguments,
            );
            let rest_index = contract
                .parameters
                .iter()
                .position(|parameter| parameter.is_rest);
            let Some(expected) = self.resolved_expected_argument_type(
                parameter,
                argument_index,
                rest_index,
                &substitutions,
            ) else {
                continue;
            };
            if allow_unknown && self.array_literal_expectation_available(expected) {
                // Keep array-shaped contextual expectations even when some
                // type parameters are still `unknown`.
            } else if self.static_type_contains_unknown(expected)
                || matches!(
                    self.types.get(expected),
                    Some(StaticType::Object | StaticType::Union(_))
                )
            {
                continue;
            }
            if !candidates.contains(&expected) {
                candidates.push(expected);
            }
        }
        (candidates.len() == 1).then(|| candidates[0])
    }

    pub(in crate::resolve) fn array_literal_expectation_available(&self, expected: usize) -> bool {
        self.array_literal_element_expectation(expected).is_some()
            || self.array_literal_tuple_expectation(expected).is_some()
    }

    pub(in crate::resolve) fn resolve_call_argument_with_context(
        &mut self,
        callee: &Expression,
        argument: &CallArgument,
        argument_index: usize,
        is_new: bool,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
    ) {
        match argument {
            CallArgument::Expression(expression) => {
                if let ExpressionKind::Arrow(arrow) = &expression.kind {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        argument_index,
                        is_new,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(arrow, contextual_function);
                } else {
                    let mut expected = self.contextual_argument_type(
                        callee,
                        argument_index,
                        is_new,
                        arguments,
                        type_arguments,
                    );
                    if expected.is_none()
                        && matches!(expression.kind, ExpressionKind::ArrayLiteral(_))
                    {
                        expected = self.contextual_array_literal_argument_type(
                            callee,
                            argument_index,
                            is_new,
                            arguments,
                            type_arguments,
                        );
                    }
                    self.resolve_expression_with_expected(expression, expected);
                }
            }
            CallArgument::Spread(spread) => {
                self.resolve_expression(&spread.argument);
                self.check_spread_operand(spread);
            }
        }
    }
}
