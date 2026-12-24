//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn callable_instances_accept_arguments(
        &mut self,
        contracts: &[CallableContractInstance],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) -> bool {
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        contracts.iter().any(|instance| {
            Self::callable_accepts_argument_count(&instance.contract, argument_count)
                && (type_arguments.is_empty()
                    || type_parameter_arity(&instance.contract.type_parameters)
                        .accepts(type_arguments.len()))
                && self
                    .call_substitutions_with_context(
                        &instance.contract,
                        type_arguments,
                        arguments,
                        &instance.substitutions,
                        contextual_return_type,
                        true,
                    )
                    .is_ok()
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_intersection_method_call_contracts(
        &mut self,
        receiver: &KnownReceiver,
        property: &Identifier,
        groups: Vec<Vec<CallableContractInstance>>,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) {
        if self.has_non_exact_spread(arguments) {
            return;
        }
        if groups.iter().any(|group| {
            self.callable_instances_accept_arguments(
                group,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            )
        }) {
            return;
        }

        let contracts = groups.into_iter().flatten().collect::<Vec<_>>();
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let count_matched = contracts.iter().any(|instance| {
            Self::callable_accepts_argument_count(&instance.contract, argument_count)
        });
        let label = format!("{}.{}", receiver.display_name(), property.name);
        if !count_matched {
            let minimum = contracts
                .iter()
                .map(|instance| required_callable_parameter_count(&instance.contract))
                .min()
                .unwrap_or(0);
            let maximum = contracts
                .iter()
                .map(|instance| maximum_callable_parameter_count(&instance.contract))
                .reduce(|left, right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    _ => None,
                })
                .flatten();
            let expected = match maximum {
                Some(maximum) if maximum == minimum => format!("{minimum}"),
                Some(maximum) => format!("{minimum} to {maximum}"),
                None => format!("at least {minimum}"),
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `{label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }
        if !type_arguments.is_empty()
            && !contracts.iter().any(|instance| {
                type_parameter_arity(&instance.contract.type_parameters)
                    .accepts(type_arguments.len())
            })
        {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "type-argument-count",
                format!(
                    "no overload of `{label}` accepts {} explicit type argument(s)",
                    type_arguments.len()
                ),
            ));
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            property.span,
            "argument-type",
            format!("arguments do not match any overload of `{label}`"),
        ));
    }

    pub(in crate::resolve) fn check_method_call_contracts(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) {
        if direct_identifier(callee).is_some() {
            return;
        }
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        if self.promise_receiver(object).is_some()
            && matches!(property.name.as_str(), "then" | "catch" | "finally")
        {
            return;
        }
        if self.is_promise_static_expression(object)
            && matches!(
                property.name.as_str(),
                "resolve" | "reject" | "all" | "any" | "race"
            )
        {
            return;
        }
        let Some(receiver) = self.known_receiver(object) else {
            return;
        };
        let groups = self.receiver_method_contract_groups(&receiver, &property.name);
        if groups.is_empty() {
            return;
        }
        if receiver.is_intersection {
            self.check_intersection_method_call_contracts(
                &receiver,
                property,
                groups,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            );
            return;
        }
        let group = &groups[0];
        let contracts = group
            .iter()
            .map(|instance| instance.contract.clone())
            .collect::<Vec<_>>();
        let base_substitutions = group
            .first()
            .map(|instance| instance.substitutions.clone())
            .unwrap_or_default();

        let method_label = format!("{}.{}", receiver.display_name(), property.name);
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                &method_label,
                &contracts,
                type_arguments,
                arguments,
                &base_substitutions,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut type_arity_matched = type_arguments.is_empty();
        let mut explicit_type_arguments_valid = type_arguments.is_empty();
        let mut first_constraint_failure = None;
        let mut first_inference_failure = None;
        let mut candidates = Vec::new();

        for (index, contract) in contracts.iter().enumerate() {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            count_matched = true;
            if !type_arguments.is_empty() {
                let arity = type_parameter_arity(&contract.type_parameters);
                if !arity.accepts(type_arguments.len()) {
                    continue;
                }
            }
            type_arity_matched = true;
            if !type_arguments.is_empty() {
                if let Some(failure) = self.contract_type_argument_constraint_failure(
                    contract,
                    type_arguments,
                    &base_substitutions,
                ) {
                    if first_constraint_failure.is_none() {
                        first_constraint_failure = Some(failure);
                    }
                    continue;
                }
            }
            explicit_type_arguments_valid = true;
            let substitutions = match self.call_substitutions_with_context(
                contract,
                type_arguments,
                arguments,
                &base_substitutions,
                contextual_return_type,
                true,
            ) {
                Ok(substitutions) => substitutions,
                Err(error) => {
                    if first_inference_failure.is_none() {
                        first_inference_failure = Some(error);
                    }
                    continue;
                }
            };
            candidates.push((index, substitutions));
        }

        if !count_matched {
            let minimum = contracts
                .iter()
                .map(required_callable_parameter_count)
                .min()
                .unwrap_or(0);
            let maximum = contracts
                .iter()
                .map(maximum_callable_parameter_count)
                .reduce(|left, right| match (left, right) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    _ => None,
                })
                .flatten();
            let expected = match maximum {
                Some(maximum) if maximum == minimum => format!("{minimum}"),
                Some(maximum) => format!("{minimum} to {maximum}"),
                None => format!("at least {minimum}"),
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `{method_label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        if candidates.is_empty() {
            if !type_arity_matched {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "type-argument-count",
                    format!(
                        "no overload of `{method_label}` accepts {} explicit type argument(s)",
                        type_arguments.len()
                    ),
                ));
            } else if !explicit_type_arguments_valid {
                if let Some((span, actual, constraint, parameter)) = first_constraint_failure {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "type-argument-constraint",
                        format!(
                            "type argument `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{method_label}`",
                            self.display_static_type(actual),
                            self.display_static_type(constraint)
                        ),
                    ));
                }
            } else if let Some(failure) = first_inference_failure {
                match failure {
                    CallInferenceFailure::Conflict {
                        parameter,
                        first,
                        second,
                    } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "generic-inference",
                            format!(
                                "cannot infer a unique type for `{parameter}` in call to `{method_label}`: `{}` and `{}` both constrain it",
                                self.display_static_type(first),
                                self.display_static_type(second)
                            ),
                        ));
                    }
                    CallInferenceFailure::Constraint {
                        parameter,
                        argument,
                        constraint,
                    } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "type-argument-constraint",
                            format!(
                                "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{method_label}`",
                                self.display_static_type(argument),
                                self.display_static_type(constraint)
                            ),
                        ));
                    }
                    CallInferenceFailure::Unresolved { parameter } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "generic-inference",
                            format!(
                                "cannot infer type parameter `{parameter}` for call to `{method_label}`; provide explicit type arguments"
                            ),
                        ));
                    }
                    CallInferenceFailure::Argument { .. } => {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            property.span,
                            "argument-type",
                            format!("arguments do not match any overload of `{method_label}`"),
                        ));
                    }
                }
            } else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    property.span,
                    "argument-type",
                    format!("arguments do not match any overload of `{method_label}`"),
                ));
            }
            return;
        }

        let best = candidates
            .iter()
            .filter(|(candidate_index, candidate_substitutions)| {
                !candidates.iter().any(|(other_index, other_substitutions)| {
                    other_index != candidate_index
                        && self.contract_more_specific(
                            &contracts[*other_index],
                            other_substitutions,
                            &contracts[*candidate_index],
                            candidate_substitutions,
                        )
                })
            })
            .collect::<Vec<_>>();
        if let [(index, substitutions)] = best.as_slice() {
            self.record_contract_callback_descriptors(
                &contracts[*index],
                substitutions,
                arguments,
                trailing_closure,
                property.span,
            );
            self.record_generic_call_descriptors(
                &contracts[*index],
                substitutions,
                type_arguments,
                property.span,
            );
        } else {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "ambiguous-overload",
                format!(
                    "call to `{method_label}` is ambiguous between multiple equally specific overloads"
                ),
            ));
        }
    }
}
