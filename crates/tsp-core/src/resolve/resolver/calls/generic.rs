//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_generic_call_arguments(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
    ) {
        if type_arguments.is_empty() {
            return;
        }
        if let Some(identifier) = direct_identifier(callee) {
            if let Some(binding) = self.lookup(&identifier.name) {
                let parameters = match binding.kind {
                    BindingKind::Class => self
                        .classes
                        .get(&identifier.name)
                        .map(|info| info.type_parameters.clone()),
                    BindingKind::Function => return,
                    _ => self.binding_constructor_owner(binding).and_then(|owner| {
                        self.classes
                            .get(&owner)
                            .map(|info| info.type_parameters.clone())
                    }),
                };
                if let Some(parameters) = parameters.filter(|parameters| !parameters.is_empty()) {
                    self.check_type_argument_constraints(
                        &identifier.name,
                        &parameters,
                        type_arguments,
                    );
                    return;
                }
            }
        }
        if let Some(contract) = self.standard_type_contract_for_callee(callee) {
            let parameters = standard_contract_type_parameters(contract);
            self.check_type_argument_constraints(contract.name, &parameters, type_arguments);
        }
    }

    pub(in crate::resolve) fn check_std_constructor_type_arguments(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
    ) {
        if !type_arguments.is_empty() {
            return;
        }
        let Some(contract) = self.standard_type_contract_for_callee(callee) else {
            return;
        };
        let parameters = standard_contract_type_parameters(contract);
        if parameters.is_empty() {
            return;
        }
        let Some((_, constructor)) = stdlib::contract_member(contract, "constructor", false) else {
            return;
        };
        let infer_substitutions = parameters
            .iter()
            .map(|parameter| {
                (
                    parameter.name.name.clone(),
                    TypeNode {
                        span: Span::empty(0),
                        kind: TypeNodeKind::Infer {
                            name: parameter.name.clone(),
                            constraint: None,
                        },
                    },
                )
            })
            .collect::<HashMap<_, _>>();
        let mut bindings = HashMap::new();
        for (argument, parameter) in arguments.iter().zip(constructor.parameters) {
            let CallArgument::Expression(expression) = argument else {
                continue;
            };
            let Some(actual_type) = self.static_type_for_expression(expression) else {
                continue;
            };
            let Some(expected_type) = standard_member_parameter_type_node(parameter)
                .map(|type_node| substitute_type_node(&type_node, &infer_substitutions))
            else {
                continue;
            };
            let Some(inferred) = self.match_type_pattern(
                &expected_type,
                actual_type,
                &HashMap::new(),
                &mut HashSet::new(),
            ) else {
                continue;
            };
            merge_infer_bindings(&mut bindings, inferred);
        }
        for parameter in &parameters {
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(argument_type) = bindings.get(&parameter.name.name).copied() else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation(constraint) else {
                continue;
            };
            if self.static_types_compatible(constraint_type, argument_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                arguments
                    .first()
                    .map_or(callee.span, |argument| match argument {
                        CallArgument::Expression(expression) => expression.span,
                        CallArgument::Spread(spread) => spread.span,
                    }),
                "type-argument-constraint",
                format!(
                    "inferred type argument `{}` does not satisfy constraint `{}` for type parameter `{}` of `{}`",
                    self.display_static_type(argument_type),
                    self.display_static_type(constraint_type),
                    parameter.name.name,
                    contract.name
                ),
            ));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_function_call_contracts(
        &mut self,
        label: &str,
        span: Span,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) {
        if contracts.is_empty() {
            return;
        }
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                label,
                contracts,
                type_arguments,
                arguments,
                &HashMap::new(),
            );
            let mut accepted = false;
            let mut first_inference_failure = None;
            for contract in contracts {
                match self.call_substitutions_with_context(
                    contract,
                    type_arguments,
                    arguments,
                    &HashMap::new(),
                    contextual_return_type,
                    true,
                ) {
                    Ok(_) => {
                        accepted = true;
                        break;
                    }
                    Err(
                        failure @ (CallInferenceFailure::Conflict { .. }
                        | CallInferenceFailure::Constraint { .. }
                        | CallInferenceFailure::Unresolved { .. }),
                    ) => {
                        if first_inference_failure.is_none() {
                            first_inference_failure = Some(failure);
                        }
                    }
                    Err(CallInferenceFailure::Argument { .. }) => {}
                }
            }
            if !accepted {
                if let Some(failure) = first_inference_failure {
                    self.report_call_inference_failure(span, label, failure);
                }
            }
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
            if !type_arguments.is_empty()
                && !type_parameter_arity(&contract.type_parameters).accepts(type_arguments.len())
            {
                continue;
            }
            type_arity_matched = true;
            if !type_arguments.is_empty() {
                if let Some(failure) = self.contract_type_argument_constraint_failure(
                    contract,
                    type_arguments,
                    &HashMap::new(),
                ) {
                    if first_constraint_failure.is_none() {
                        first_constraint_failure = Some(failure);
                    }
                    continue;
                }
            }
            explicit_type_arguments_valid = true;
            match self.call_substitutions_with_context(
                contract,
                type_arguments,
                arguments,
                &HashMap::new(),
                contextual_return_type,
                true,
            ) {
                Ok(substitutions) => candidates.push((index, substitutions)),
                Err(error) => {
                    if first_inference_failure.is_none() {
                        first_inference_failure = Some(error);
                    }
                }
            }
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
                span,
                "argument-count",
                format!(
                    "call to `{label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        if candidates.is_empty() {
            if !type_arity_matched {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "type-argument-count",
                    format!(
                        "no overload of `{label}` accepts {} explicit type argument(s)",
                        type_arguments.len()
                    ),
                ));
            } else if !explicit_type_arguments_valid {
                if let Some((failure_span, actual, constraint, parameter)) =
                    first_constraint_failure
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        failure_span,
                        "type-argument-constraint",
                        format!(
                            "type argument `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                            self.display_static_type(actual),
                            self.display_static_type(constraint)
                        ),
                    ));
                }
            } else if let Some(failure) = first_inference_failure {
                self.report_call_inference_failure(span, label, failure);
            } else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("arguments do not match any overload of `{label}`"),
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
                span,
            );
            self.record_generic_call_descriptors(
                &contracts[*index],
                substitutions,
                type_arguments,
                span,
            );
        } else {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "ambiguous-overload",
                format!(
                    "call to `{label}` is ambiguous between multiple equally specific overloads"
                ),
            ));
        }
    }
}
