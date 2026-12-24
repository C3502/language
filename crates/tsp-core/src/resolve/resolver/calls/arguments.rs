//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_call_argument_count(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
        contextual_return_type: Option<usize>,
    ) {
        let Some(identifier) = direct_identifier(callee) else {
            if !is_new {
                let callable = if member_access_callee(callee).is_some() {
                    self.property_callee_type(callee)
                } else {
                    self.static_type_for_expression(callee)
                        .map(|ty| (self.display_static_type(ty), ty, callee.span))
                };
                if let Some((label, type_id, span)) = callable {
                    self.check_static_function_type_call(
                        &label,
                        span,
                        type_id,
                        type_arguments,
                        arguments,
                        trailing_closure,
                        contextual_return_type,
                    );
                }
            }
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        if is_new
            && matches!(binding.kind, BindingKind::Function | BindingKind::Import)
            && self.lookup_function_contracts(&identifier.name).is_some()
        {
            return;
        }
        if matches!(binding.kind, BindingKind::Function | BindingKind::Import) {
            if let Some(contracts) = self.lookup_function_contracts(&identifier.name) {
                self.check_function_call_contracts(
                    &identifier.name,
                    identifier.span,
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure,
                    contextual_return_type,
                );
                return;
            }
        }
        if binding.kind != BindingKind::Class && self.binding_constructor_owner(binding).is_some() {
            return;
        }
        let signatures = match binding.kind {
            BindingKind::Class => self
                .classes
                .get(&identifier.name)
                .map(|info| info.constructor_signatures.clone())
                .filter(|signatures| !signatures.is_empty()),
            _ => None,
        };
        let Some(signatures) = signatures else {
            if let Some(ty) = binding.type_id {
                self.check_static_function_type_call(
                    &identifier.name,
                    identifier.span,
                    ty,
                    type_arguments,
                    arguments,
                    trailing_closure,
                    contextual_return_type,
                );
            }
            return;
        };
        let type_parameter_names = self
            .classes
            .get(&identifier.name)
            .map(|info| {
                info.type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if self.has_non_exact_spread(arguments) {
            self.check_sequence_spread_against_rest(
                &identifier.name,
                &signatures,
                &type_parameter_names,
                type_arguments,
                arguments,
            );
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure.is_some());
        let mut count_matched = false;
        let mut unknown = false;
        let mut mismatch = None;
        let mut accepted = Vec::new();
        for (index, signature) in signatures.iter().enumerate() {
            if !signature_accepts_argument_count(signature, argument_count) {
                continue;
            }
            count_matched = true;
            match self.signature_compatibility(signature, arguments, trailing_closure) {
                SignatureCompatibility::Accepted => accepted.push(index),
                SignatureCompatibility::Unknown => unknown = true,
                SignatureCompatibility::Mismatch(index) => mismatch = Some(index),
            }
        }
        if !accepted.is_empty() {
            let best = accepted
                .iter()
                .copied()
                .filter(|candidate| {
                    !accepted.iter().any(|other| {
                        other != candidate
                            && self.signature_more_specific_for_arguments(
                                &signatures[*other],
                                &signatures[*candidate],
                            )
                    })
                })
                .collect::<Vec<_>>();
            if best.len() != 1 {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "ambiguous-overload",
                    format!(
                        "call to `{}` is ambiguous between multiple equally specific overloads",
                        identifier.name
                    ),
                ));
            }
            return;
        }
        if count_matched && !unknown {
            if let Some(index) = mismatch {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "argument-type",
                    format!(
                        "argument {} does not match any overload of `{}`",
                        index + 1,
                        identifier.name
                    ),
                ));
                return;
            }
        }
        if count_matched {
            return;
        }

        let minimum = signatures
            .iter()
            .map(required_parameter_count)
            .min()
            .unwrap_or(0);
        let maximum = signatures
            .iter()
            .map(maximum_parameter_count)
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
            identifier.span,
            "argument-count",
            format!(
                "call to `{}` expects {expected} argument(s), but {argument_count} were provided",
                identifier.name
            ),
        ));
    }

    pub(in crate::resolve) fn check_sequence_spread_against_rest(
        &mut self,
        label: &str,
        signatures: &[FunctionSignature],
        type_parameter_names: &[String],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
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
        for signature in signatures {
            let mut substitutions = HashMap::new();
            for (name, type_argument) in type_parameter_names.iter().zip(type_arguments) {
                let Some(type_id) = self.static_type_for_annotation(type_argument) else {
                    unknown = true;
                    continue;
                };
                substitutions.insert(name.clone(), type_id);
            }
            let Some(rest_index) = signature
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
            let Some(parameter) = signature.parameters.get(rest_index) else {
                continue;
            };
            let accepted = if substitutions.is_empty() {
                self.signature_parameter_accepts_static_type(parameter, actual)
            } else {
                self.rest_parameter_accepts_static_type_with_substitutions(
                    parameter,
                    actual,
                    &substitutions,
                )
            };
            match accepted {
                Some(true) => return,
                Some(false) => {}
                None => unknown = true,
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

    pub(in crate::resolve) fn rest_parameter_accepts_static_type_with_substitutions(
        &mut self,
        parameter: &ParameterSignature,
        actual: usize,
        substitutions: &HashMap<String, usize>,
    ) -> Option<bool> {
        let type_node = parameter.type_node.as_ref()?;
        let element = rest_element_type_node(type_node).unwrap_or(type_node);
        let expected =
            self.static_type_for_annotation_inner(element, substitutions, &mut HashSet::new())?;
        Some(self.static_types_compatible(expected, actual))
    }

    pub(in crate::resolve) fn check_static_sequence_spread_against_rest(
        &mut self,
        label: &str,
        signatures: &[StaticFunctionSignature],
        arguments: &[CallArgument],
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
        for signature in signatures {
            let Some(rest_index) = signature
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
            match self.static_function_parameter_accepts_type(signature, index, actual) {
                Some(true) => return,
                Some(false) => {}
                None => unknown = true,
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
}
