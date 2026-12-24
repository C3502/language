//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_namespace_value_call(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
        contextual_return_type: Option<usize>,
    ) {
        if !is_new {
            if let Some((label, contracts)) = self.namespace_member_function_contracts(callee) {
                self.check_function_call_contracts(
                    &label,
                    callee.span,
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure,
                    contextual_return_type,
                );
                return;
            }
        }
        let Some(type_id) = self.namespace_member_expression_type(callee) else {
            return;
        };
        let Some(StaticType::Function { signatures }) = self.types.get(type_id).cloned() else {
            return;
        };
        let signatures = signatures
            .into_iter()
            .filter(|signature| signature.is_construct == is_new)
            .collect::<Vec<_>>();
        self.check_static_call_signatures(
            &self.display_static_type(type_id),
            callee.span,
            &signatures,
            type_arguments,
            arguments,
            trailing_closure,
            contextual_return_type,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_intersection_interface_call_contracts(
        &mut self,
        type_id: usize,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
        contextual_return_type: Option<usize>,
    ) {
        let groups = self.direct_call_contract_groups(type_id, is_new);
        if groups.is_empty() || self.has_non_exact_spread(arguments) {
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
        let label = self.display_static_type(type_id);
        if !contracts.iter().any(|instance| {
            Self::callable_accepts_argument_count(&instance.contract, argument_count)
        }) {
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
                callee.span,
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
                callee.span,
                "type-argument-count",
                format!(
                    "no call signature of `{label}` accepts {} explicit type argument(s)",
                    type_arguments.len()
                ),
            ));
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            callee.span,
            "argument-type",
            format!("arguments do not match any call signature of `{label}`"),
        ));
    }

    pub(in crate::resolve) fn check_interface_call_contracts(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        is_new: bool,
        contextual_return_type: Option<usize>,
    ) {
        let Some(type_id) = self.static_type_for_expression(callee) else {
            return;
        };
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return;
        };
        if matches!(static_type, StaticType::Intersection(_)) {
            self.check_intersection_interface_call_contracts(
                type_id,
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                is_new,
                contextual_return_type,
            );
            return;
        }
        let Some((contract, base_substitutions)) = self.interface_contract_instance(&static_type)
        else {
            return;
        };
        let contracts = if is_new || !contract.construct_signatures.is_empty() {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if contracts.is_empty() {
            return;
        }

        let label = direct_identifier(callee)
            .map(|identifier| identifier.name.clone())
            .unwrap_or_else(|| match &static_type {
                StaticType::Interface(name)
                | StaticType::GenericInterface { name, .. }
                | StaticType::Class(name)
                | StaticType::GenericClass { name, .. } => name.clone(),
                _ => self.display_static_type(type_id),
            });
        if self.has_non_exact_spread(arguments) {
            self.check_callable_sequence_spread_against_rest(
                &label,
                contracts,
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
        let mut arity_matched = type_arguments.is_empty();
        let mut candidates = 0usize;
        let mut first_failure = None;
        for signature in contracts {
            if !Self::callable_accepts_argument_count(signature, argument_count) {
                continue;
            }
            count_matched = true;
            if !type_arguments.is_empty() {
                if !type_parameter_arity(&signature.type_parameters).accepts(type_arguments.len()) {
                    continue;
                }
                arity_matched = true;
            }
            match self.call_substitutions_with_context(
                signature,
                type_arguments,
                arguments,
                &base_substitutions,
                contextual_return_type,
                true,
            ) {
                Ok(_) => candidates += 1,
                Err(failure) => {
                    if first_failure.is_none() {
                        first_failure = Some(failure);
                    }
                }
            }
        }
        if candidates != 0 {
            return;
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
                callee.span,
                "argument-count",
                format!(
                    "call to `{label}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }
        if !arity_matched {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "type-argument-count",
                format!(
                    "no call signature of `{label}` accepts {} explicit type argument(s)",
                    type_arguments.len()
                ),
            ));
            return;
        }
        if let Some(failure) = first_failure {
            self.report_call_inference_failure(callee.span, &label, failure);
        } else {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "argument-type",
                format!("arguments do not match any call signature of `{label}`"),
            ));
        }
    }
}
