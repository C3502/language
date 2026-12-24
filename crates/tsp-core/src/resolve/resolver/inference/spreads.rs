//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn spread_expansion(
        &mut self,
        spread: &SpreadElement,
    ) -> SpreadExpansion {
        if let ExpressionKind::ArrayLiteral(elements) = &spread.argument.kind {
            return self.array_literal_spread_expansion(elements);
        }
        let Some(type_id) = self.static_type_for_expression(&spread.argument) else {
            return SpreadExpansion::Unknown;
        };
        self.spread_expansion_for_type(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn array_literal_spread_expansion(
        &mut self,
        elements: &[ArrayElement],
    ) -> SpreadExpansion {
        let mut exact = Vec::new();
        let mut sequence = Vec::new();
        for element in elements {
            match element {
                ArrayElement::Expression(expression) => {
                    let Some(type_id) = self.static_type_for_expression(expression) else {
                        return SpreadExpansion::Unknown;
                    };
                    exact.push(type_id);
                }
                ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                    SpreadExpansion::Exact(types) => exact.extend(types),
                    SpreadExpansion::Sequence(element) => {
                        sequence.append(&mut exact);
                        sequence.push(element);
                    }
                    SpreadExpansion::Unknown => return SpreadExpansion::Unknown,
                    SpreadExpansion::Invalid(type_id) => {
                        return SpreadExpansion::Invalid(type_id);
                    }
                },
                ArrayElement::Hole => return SpreadExpansion::Unknown,
            }
        }
        if sequence.is_empty() {
            SpreadExpansion::Exact(exact)
        } else {
            sequence.extend(exact);
            SpreadExpansion::Sequence(self.intern_union(sequence))
        }
    }

    pub(in crate::resolve) fn spread_expansion_for_type(
        &mut self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> SpreadExpansion {
        if !visited.insert(type_id) {
            return SpreadExpansion::Unknown;
        }
        let result = match self.types.get(type_id).cloned() {
            Some(StaticType::Unknown) | None => SpreadExpansion::Unknown,
            Some(StaticType::Never) => SpreadExpansion::Exact(Vec::new()),
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                SpreadExpansion::Exact(elements)
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                SpreadExpansion::Sequence(element)
            }
            Some(StaticType::String | StaticType::Literal(StaticLiteral::String(_))) => {
                SpreadExpansion::Sequence(self.intern_type(StaticType::String))
            }
            Some(StaticType::Union(members)) => {
                let mut expansion = None;
                for member in members {
                    let next = self.spread_expansion_for_type(member, visited);
                    expansion = Some(match expansion {
                        Some(previous) => self.combine_spread_expansions(previous, next),
                        None => next,
                    });
                }
                expansion.unwrap_or(SpreadExpansion::Unknown)
            }
            Some(
                StaticType::Interface(_)
                | StaticType::GenericInterface { .. }
                | StaticType::Class(_)
                | StaticType::GenericClass { .. },
            ) => match self.iteration_source_element(type_id, &mut HashSet::new()) {
                Some(IterationElement {
                    element_type,
                    semantics: IterationSemantics::Sync,
                    ..
                }) => SpreadExpansion::Sequence(element_type),
                Some(_) | None => SpreadExpansion::Invalid(type_id),
            },
            Some(_) => SpreadExpansion::Invalid(type_id),
        };
        visited.remove(&type_id);
        result
    }

    pub(in crate::resolve) fn combine_spread_expansions(
        &mut self,
        left: SpreadExpansion,
        right: SpreadExpansion,
    ) -> SpreadExpansion {
        match (left, right) {
            (SpreadExpansion::Unknown, _) | (_, SpreadExpansion::Unknown) => {
                SpreadExpansion::Unknown
            }
            (SpreadExpansion::Invalid(type_id), _) | (_, SpreadExpansion::Invalid(type_id)) => {
                SpreadExpansion::Invalid(type_id)
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Exact(right))
                if left.len() == right.len() =>
            {
                SpreadExpansion::Exact(
                    left.into_iter()
                        .zip(right)
                        .map(|(left, right)| self.intern_union([left, right]))
                        .collect(),
                )
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Exact(right)) => {
                let mut members = left;
                members.extend(right);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Exact(left), SpreadExpansion::Sequence(right)) => {
                let mut members = left;
                members.push(right);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Sequence(left), SpreadExpansion::Exact(right)) => {
                let mut members = right;
                members.push(left);
                SpreadExpansion::Sequence(self.intern_union(members))
            }
            (SpreadExpansion::Sequence(left), SpreadExpansion::Sequence(right)) => {
                SpreadExpansion::Sequence(self.intern_union([left, right]))
            }
        }
    }

    pub(in crate::resolve) fn check_spread_operand(&mut self, spread: &SpreadElement) {
        let SpreadExpansion::Invalid(type_id) = self.spread_expansion(spread) else {
            return;
        };
        if !self
            .reported_call_errors
            .insert((spread.span.start, spread.span.end, "spread-type"))
        {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "spread-type",
            format!(
                "cannot spread `{}`; a spread operand must be an array, tuple, or iterable",
                self.display_static_type(type_id)
            ),
        ));
    }

    pub(in crate::resolve) fn resolved_expected_argument_type(
        &mut self,
        parameter: &ParameterContract,
        index: usize,
        rest_index: Option<usize>,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        let expected = parameter.type_node.as_ref()?;
        let expected = if parameter.is_rest {
            rest_element_type_node(expected).unwrap_or(expected)
        } else {
            expected
        };
        let expected =
            self.static_type_for_annotation_inner(expected, substitutions, &mut HashSet::new())?;
        if !parameter.is_rest {
            return Some(expected);
        }
        Some(match self.types.get(expected).cloned() {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => elements
                .get(index.saturating_sub(rest_index.unwrap_or(index)))
                .copied()
                .unwrap_or(expected),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => element,
            _ => expected,
        })
    }

    pub(in crate::resolve) fn check_callable_sequence_spread_against_rest(
        &mut self,
        label: &str,
        contracts: &[CallableContract],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        substitutions: &HashMap<String, usize>,
    ) {
        let Some((index, spread)) =
            arguments
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, argument)| match argument {
                    CallArgument::Spread(spread) => Some((index, spread)),
                    CallArgument::Expression(_) => None,
                })
        else {
            return;
        };
        if index + 1 != arguments.len() {
            return;
        }
        let SpreadExpansion::Sequence(actual) = self.spread_expansion(spread) else {
            return;
        };
        let mut has_rest = false;
        let mut unknown = false;
        for contract in contracts {
            let mut contract_substitutions = substitutions.clone();
            for (parameter, type_argument) in contract.type_parameters.iter().zip(type_arguments) {
                let Some(type_id) = self.static_type_for_annotation(type_argument) else {
                    unknown = true;
                    continue;
                };
                contract_substitutions.insert(parameter.name.name.clone(), type_id);
            }
            let Some(rest_index) = contract
                .parameters
                .iter()
                .position(|parameter| parameter.is_rest)
            else {
                continue;
            };
            if index < rest_index {
                continue;
            }
            has_rest = true;
            let Some(parameter) = contract.parameters.get(rest_index) else {
                continue;
            };
            let Some(expected) = self.resolved_expected_argument_type(
                parameter,
                index,
                Some(rest_index),
                &contract_substitutions,
            ) else {
                unknown = true;
                continue;
            };
            if self.static_types_compatible(expected, actual) {
                return;
            }
        }
        if !has_rest || unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            spread.span,
            "argument-type",
            format!("spread argument does not match the rest parameter of `{label}`"),
        ));
    }

    pub(in crate::resolve) fn rest_arguments_static_type(
        &mut self,
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let mut elements = Vec::new();
        for (index, argument) in arguments.iter().enumerate() {
            match argument {
                CallArgument::Expression(expression) => {
                    elements.push(self.static_type_for_expression(expression)?);
                }
                CallArgument::Spread(spread) => {
                    let actual = self.static_type_for_expression(&spread.argument)?;
                    match self.types.get(actual).cloned() {
                        Some(StaticType::Tuple(members) | StaticType::ReadonlyTuple(members)) => {
                            elements.extend(members);
                        }
                        Some(StaticType::Array(element) | StaticType::ReadonlyArray(element))
                            if arguments.len() == index + 1 =>
                        {
                            return Some(self.intern_type(StaticType::Array(element)));
                        }
                        _ => return None,
                    }
                }
            }
        }
        Some(self.intern_type(StaticType::Tuple(elements)))
    }
}
