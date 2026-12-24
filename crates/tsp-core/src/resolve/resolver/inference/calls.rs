//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn call_substitutions(
        &mut self,
        contract: &CallableContract,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        base_substitutions: &HashMap<String, usize>,
    ) -> Result<HashMap<String, usize>, CallInferenceFailure> {
        self.call_substitutions_with_context(
            contract,
            type_arguments,
            arguments,
            base_substitutions,
            None,
            false,
        )
    }

    pub(in crate::resolve) fn call_substitutions_with_context(
        &mut self,
        contract: &CallableContract,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        base_substitutions: &HashMap<String, usize>,
        contextual_return_type: Option<usize>,
        require_all: bool,
    ) -> Result<HashMap<String, usize>, CallInferenceFailure> {
        let generic_names = contract
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        let explicit_names = contract
            .type_parameters
            .iter()
            .zip(type_arguments)
            .map(|(parameter, _)| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        let inference_names = generic_names
            .difference(&explicit_names)
            .cloned()
            .collect::<HashSet<_>>();
        let mut substitutions = base_substitutions.clone();
        for name in &generic_names {
            substitutions.remove(name);
        }

        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
            let type_id = self.static_type_for_annotation(argument).ok_or_else(|| {
                CallInferenceFailure::Unresolved {
                    parameter: parameter.name.name.clone(),
                }
            })?;
            substitutions.insert(parameter.name.name.clone(), type_id);
        }

        let expanded_arguments = self.expanded_argument_types(arguments);
        self.infer_callable_arguments(
            &contract.parameters,
            arguments,
            expanded_arguments.as_deref(),
            &inference_names,
            &mut substitutions,
        )?;

        self.infer_contextual_return_type(
            contract,
            contextual_return_type,
            &inference_names,
            &mut substitutions,
        )?;

        // A declared default is authoritative when no argument or contextual
        // type constrained the parameter. Falling back to the constraint
        // before the default would let a defaulted parameter trivially satisfy
        // its own constraint (for example `sort<Element extends Comparable<T> = T>()`).
        for parameter in &contract.type_parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            let type_id = self
                .static_type_for_annotation_inner(default, &substitutions, &mut HashSet::new())
                .ok_or_else(|| CallInferenceFailure::Unresolved {
                    parameter: parameter.name.name.clone(),
                })?;
            substitutions.insert(parameter.name.name.clone(), type_id);
        }

        loop {
            let unresolved = contract
                .type_parameters
                .iter()
                .filter(|parameter| !substitutions.contains_key(&parameter.name.name))
                .map(|parameter| parameter.name.name.clone())
                .collect::<HashSet<_>>();
            if unresolved.is_empty() {
                break;
            }
            let mut progressed = false;
            for parameter in &contract.type_parameters {
                if !unresolved.contains(&parameter.name.name) {
                    continue;
                }
                let Some(constraint) = &parameter.constraint else {
                    continue;
                };
                if type_node_has_unresolved_parameter(
                    constraint,
                    &contract.type_parameters,
                    &substitutions,
                ) {
                    continue;
                }
                let type_id = self.static_type_for_annotation_inner(
                    constraint,
                    &substitutions,
                    &mut HashSet::new(),
                );
                let Some(type_id) = type_id else {
                    continue;
                };
                substitutions.insert(parameter.name.name.clone(), type_id);
                progressed = true;
            }
            if !progressed {
                break;
            }
        }

        for parameter in &contract.type_parameters {
            let Some(argument) = substitutions.get(&parameter.name.name).copied() else {
                continue;
            };
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation_inner(
                constraint,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if !self.static_types_compatible(constraint_type, argument) {
                return Err(CallInferenceFailure::Constraint {
                    parameter: parameter.name.name.clone(),
                    argument,
                    constraint: constraint_type,
                });
            }
        }

        if require_all {
            if let Some(parameter) = contract
                .type_parameters
                .iter()
                .find(|parameter| !substitutions.contains_key(&parameter.name.name))
            {
                return Err(CallInferenceFailure::Unresolved {
                    parameter: parameter.name.name.clone(),
                });
            }
        }

        let rest_index = contract
            .parameters
            .iter()
            .position(|parameter| parameter.is_rest);
        if let Some(expanded_arguments) = &expanded_arguments {
            for (index, actual) in expanded_arguments.iter().copied().enumerate() {
                let Some(parameter) = callable_parameter_for_argument(&contract.parameters, index)
                else {
                    continue;
                };
                let Some(expected) = self.resolved_expected_argument_type(
                    parameter,
                    index,
                    rest_index,
                    &substitutions,
                ) else {
                    continue;
                };
                let Some(provided) = self.provided_argument_type(actual, parameter.optional) else {
                    continue;
                };
                let argument_expression = (arguments.len() == expanded_arguments.len())
                    .then(|| arguments.get(index))
                    .flatten()
                    .and_then(|argument| match argument {
                        CallArgument::Expression(expression) => Some(expression),
                        CallArgument::Spread(_) => None,
                    });
                if !self.call_types_compatible(expected, provided)
                    && !argument_expression.is_some_and(|expression| {
                        self.static_array_literal_accepts_type(expected, expression)
                    })
                {
                    return Err(CallInferenceFailure::Argument {
                        index,
                        expected,
                        actual,
                    });
                }
            }
        } else {
            for (index, argument) in arguments.iter().enumerate() {
                let CallArgument::Expression(expression) = argument else {
                    continue;
                };
                let Some(parameter) = callable_parameter_for_argument(&contract.parameters, index)
                else {
                    continue;
                };
                let Some(expected) = self.resolved_expected_argument_type(
                    parameter,
                    index,
                    rest_index,
                    &substitutions,
                ) else {
                    continue;
                };
                let Some(actual) = self.static_type_for_expression(expression) else {
                    continue;
                };
                let Some(provided) = self.provided_argument_type(actual, parameter.optional) else {
                    continue;
                };
                if !self.call_types_compatible(expected, provided)
                    && !self.static_array_literal_accepts_type(expected, expression)
                {
                    return Err(CallInferenceFailure::Argument {
                        index,
                        expected,
                        actual,
                    });
                }
            }
        }

        Ok(substitutions)
    }

    pub(in crate::resolve) fn infer_contextual_return_type(
        &mut self,
        contract: &CallableContract,
        contextual_return_type: Option<usize>,
        inference_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let Some(contextual_return_type) = contextual_return_type else {
            return Ok(());
        };
        if self.static_type_contains_unknown(contextual_return_type)
            || matches!(
                self.types.get(contextual_return_type),
                Some(StaticType::Object)
            )
        {
            return Ok(());
        }
        let Some(return_type) = &contract.return_type else {
            return Ok(());
        };
        let unresolved_names = inference_names
            .iter()
            .filter(|name| !substitutions.contains_key(*name))
            .cloned()
            .collect::<HashSet<_>>();
        if !unresolved_names.is_empty() {
            self.infer_generic_type_arguments(
                return_type,
                contextual_return_type,
                &unresolved_names,
                substitutions,
            )?;
        }

        let literal_names = inference_names
            .iter()
            .filter(|name| {
                substitutions.get(*name).is_some_and(|type_id| {
                    matches!(self.types.get(*type_id), Some(StaticType::Literal(_)))
                })
            })
            .cloned()
            .collect::<HashSet<_>>();
        if literal_names.is_empty() {
            return Ok(());
        }
        let mut inferred = HashMap::new();
        if self
            .infer_generic_type_arguments(
                return_type,
                contextual_return_type,
                &literal_names,
                &mut inferred,
            )
            .is_err()
        {
            return Ok(());
        }
        for (name, type_id) in inferred {
            let Some(existing) = substitutions.get(&name).copied() else {
                continue;
            };
            if matches!(self.types.get(existing), Some(StaticType::Literal(_)))
                && self.static_types_compatible(type_id, existing)
            {
                substitutions.insert(name, type_id);
            }
        }
        Ok(())
    }

    pub(in crate::resolve) fn infer_callable_arguments(
        &mut self,
        parameters: &[ParameterContract],
        arguments: &[CallArgument],
        expanded_arguments: Option<&[usize]>,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        for (index, parameter) in parameters.iter().enumerate() {
            let Some(expected) = parameter.type_node.as_ref() else {
                continue;
            };
            if parameter.is_rest {
                if let Some(element) = rest_element_type_node(expected) {
                    if let Some(expanded) = expanded_arguments {
                        let rest = expanded.get(index..).unwrap_or_default();
                        if rest.is_empty() {
                            let never = self.intern_type(StaticType::Never);
                            self.infer_generic_type_arguments(
                                element,
                                never,
                                generic_names,
                                substitutions,
                            )?;
                        } else {
                            for actual in rest {
                                self.infer_generic_type_arguments(
                                    element,
                                    *actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                        }
                    } else {
                        let mut inferred = false;
                        for argument in arguments.get(index..).unwrap_or_default() {
                            match argument {
                                CallArgument::Expression(expression) => {
                                    let Some(actual) = self.static_type_for_expression(expression)
                                    else {
                                        continue;
                                    };
                                    inferred = true;
                                    self.infer_generic_type_arguments(
                                        element,
                                        actual,
                                        generic_names,
                                        substitutions,
                                    )?;
                                }
                                CallArgument::Spread(spread) => {
                                    let Some(actual) =
                                        self.static_type_for_expression(&spread.argument)
                                    else {
                                        continue;
                                    };
                                    inferred = true;
                                    self.infer_spread_argument(
                                        element,
                                        false,
                                        actual,
                                        generic_names,
                                        substitutions,
                                    )?;
                                }
                            }
                        }
                        if !inferred {
                            let never = self.intern_type(StaticType::Never);
                            self.infer_generic_type_arguments(
                                element,
                                never,
                                generic_names,
                                substitutions,
                            )?;
                        }
                    }
                    return Ok(());
                }

                let expanded_rest = expanded_arguments.map(|expanded| {
                    self.intern_type(StaticType::Tuple(
                        expanded.get(index..).unwrap_or_default().to_vec(),
                    ))
                });
                if let Some(actual) = expanded_rest.or_else(|| {
                    self.rest_arguments_static_type(arguments.get(index..).unwrap_or_default())
                }) {
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                } else {
                    let remaining = arguments.get(index..).unwrap_or_default();
                    for argument in remaining {
                        match argument {
                            CallArgument::Expression(expression) => {
                                let Some(actual) = self.static_type_for_expression(expression)
                                else {
                                    continue;
                                };
                                self.infer_rest_argument(
                                    expected,
                                    actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                            CallArgument::Spread(spread) => {
                                let Some(actual) =
                                    self.static_type_for_expression(&spread.argument)
                                else {
                                    continue;
                                };
                                self.infer_spread_argument(
                                    expected,
                                    true,
                                    actual,
                                    generic_names,
                                    substitutions,
                                )?;
                            }
                        }
                    }
                }
                return Ok(());
            }
            let actual = if let Some(expanded) = expanded_arguments {
                expanded.get(index).copied()
            } else {
                match arguments.get(index) {
                    Some(CallArgument::Expression(expression)) => {
                        self.static_type_for_expression(expression)
                    }
                    Some(CallArgument::Spread(spread)) => {
                        if let Some(actual) = self.static_type_for_expression(&spread.argument) {
                            self.infer_spread_argument(
                                expected,
                                false,
                                actual,
                                generic_names,
                                substitutions,
                            )?;
                        }
                        continue;
                    }
                    None => None,
                }
            };
            if let Some(actual) =
                actual.and_then(|actual| self.provided_argument_type(actual, parameter.optional))
            {
                self.infer_generic_type_arguments(expected, actual, generic_names, substitutions)?;
            }
        }
        Ok(())
    }

    pub(in crate::resolve) fn expanded_argument_types(
        &mut self,
        arguments: &[CallArgument],
    ) -> Option<Vec<usize>> {
        let mut expanded = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    expanded.push(self.static_type_for_expression(expression)?);
                }
                CallArgument::Spread(spread) => match self.spread_expansion(spread) {
                    SpreadExpansion::Exact(elements) => expanded.extend(elements),
                    SpreadExpansion::Sequence(_)
                    | SpreadExpansion::Unknown
                    | SpreadExpansion::Invalid(_) => return None,
                },
            }
        }
        Some(expanded)
    }

    pub(in crate::resolve) fn has_non_exact_spread(&mut self, arguments: &[CallArgument]) -> bool {
        arguments.iter().any(|argument| match argument {
            CallArgument::Spread(spread) => {
                !matches!(self.spread_expansion(spread), SpreadExpansion::Exact(_))
            }
            CallArgument::Expression(_) => false,
        })
    }
}
