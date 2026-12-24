//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_call_arguments<'a>(
        &mut self,
        arguments: &'a [CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> Option<Vec<StaticCallArgument<'a>>> {
        let mut actuals = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => actuals.push(StaticCallArgument {
                    ty: self.static_type_for_expression(expression),
                    expression: Some(expression),
                }),
                CallArgument::Spread(spread) => {
                    let SpreadExpansion::Exact(elements) = self.spread_expansion(spread) else {
                        return None;
                    };
                    actuals.extend(elements.into_iter().map(|ty| StaticCallArgument {
                        ty: Some(ty),
                        expression: None,
                    }));
                }
            }
        }
        if let Some(closure) = trailing_closure {
            actuals.push(StaticCallArgument {
                ty: self.arrow_function_static_type(closure, None),
                expression: None,
            });
        }
        Some(actuals)
    }

    pub(in crate::resolve) fn match_static_call<'a>(
        &mut self,
        signatures: &'a [StaticFunctionSignature],
        type_arguments: &[TypeNode],
        actuals: &[StaticCallArgument<'_>],
        contextual_return_type: Option<usize>,
    ) -> Result<(&'a StaticFunctionSignature, HashMap<usize, usize>), StaticCallFailure> {
        let mut candidates = Vec::new();
        let mut failure = StaticCallFailure::ArgumentCount;
        for signature in signatures {
            if actuals.len() < static_function_minimum_arity(signature)
                || static_function_maximum_arity(signature).is_some_and(|max| actuals.len() > max)
            {
                continue;
            }
            if !type_arguments.is_empty()
                && (type_arguments.len() > signature.type_parameters.len()
                    || signature.type_parameters[type_arguments.len()..]
                        .iter()
                        .any(|parameter| parameter.default.is_none()))
            {
                if matches!(failure, StaticCallFailure::ArgumentCount) {
                    failure = StaticCallFailure::TypeArgumentCount;
                }
                continue;
            }
            match self.static_signature_call_substitutions(
                signature,
                type_arguments,
                actuals,
                contextual_return_type,
            ) {
                Ok(substitutions) => candidates.push((signature, substitutions)),
                Err(error) => {
                    if matches!(
                        failure,
                        StaticCallFailure::ArgumentCount | StaticCallFailure::TypeArgumentCount
                    ) {
                        failure = StaticCallFailure::Inference(error);
                    }
                }
            }
        }
        if candidates.is_empty() {
            return Err(failure);
        }
        let selected = if candidates.len() == 1 {
            0
        } else {
            let priorities = candidates
                .iter()
                .map(|(signature, substitutions)| {
                    OverloadSpecificity::new(
                        signature.type_parameters.len(),
                        signature.parameters.iter().map(|parameter| {
                            let ty = self.resolve_static_type_parameters(
                                parameter.type_id,
                                substitutions,
                                &mut HashSet::new(),
                            );
                            (
                                Some(self.call_parameter_domain(ty, parameter.optional)),
                                parameter.optional,
                                parameter.is_rest,
                            )
                        }),
                    )
                })
                .collect::<Vec<_>>();
            let mut best = (0..priorities.len()).filter(|&candidate| {
                !priorities
                    .iter()
                    .any(|other| self.overload_more_specific(other, &priorities[candidate]))
            });
            let selected = best.next().ok_or(StaticCallFailure::Ambiguous)?;
            if best.next().is_some() {
                return Err(StaticCallFailure::Ambiguous);
            }
            selected
        };
        Ok(candidates.swap_remove(selected))
    }

    // At an optional/defaulted position, undefined supplies no value or inference evidence.
    pub(in crate::resolve) fn provided_argument_type(
        &mut self,
        actual: usize,
        optional: bool,
    ) -> Option<usize> {
        if !optional {
            return Some(actual);
        }
        let actual = self.expand_cast_domain(actual);
        self.remove_undefined_type(actual)
    }
}
