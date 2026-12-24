//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_static_function_type_call(
        &mut self,
        label: &str,
        span: Span,
        type_id: usize,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) {
        if let Some(StaticType::Function { signatures }) = self.types.get(type_id).cloned() {
            self.check_static_call_signatures(
                label,
                span,
                &signatures,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_static_call_signatures(
        &mut self,
        label: &str,
        span: Span,
        signatures: &[StaticFunctionSignature],
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) {
        if signatures.is_empty() {
            return;
        }
        let Some(actuals) = self.static_call_arguments(arguments, trailing_closure) else {
            self.check_static_sequence_spread_against_rest(label, signatures, arguments);
            return;
        };
        let argument_count = actuals.len();
        match self.match_static_call(signatures, type_arguments, &actuals, contextual_return_type) {
            Ok((signature, substitutions)) => {
                self.record_static_call_descriptors(
                    signature,
                    &substitutions,
                    type_arguments,
                    span,
                );
                for (index, argument) in actuals.iter().enumerate() {
                    let Some(actual) = argument.ty.filter(|ty| self.is_generic_callback(*ty))
                    else {
                        continue;
                    };
                    let Some((expected, _)) = self.static_call_parameter(signature, index) else {
                        continue;
                    };
                    let expected = self.resolve_static_type_parameters(
                        expected,
                        &substitutions,
                        &mut HashSet::new(),
                    );
                    self.record_callback_instantiation(
                        expected,
                        actual,
                        argument.expression.map_or(span, |expr| expr.span),
                    );
                }
                return;
            }
            Err(StaticCallFailure::ArgumentCount) => {}
            Err(StaticCallFailure::TypeArgumentCount) => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "type-argument-count",
                    format!(
                        "no overload of `{label}` accepts {} explicit type argument(s)",
                        type_arguments.len()
                    ),
                ));
                return;
            }
            Err(StaticCallFailure::Ambiguous) => {
                if actuals.iter().all(|arg| arg.ty.is_some()) {
                    self.diagnostics.push(Diagnostic::error_with_code(span, "ambiguous-overload", format!("call to `{label}` is ambiguous between multiple equally specific overloads")));
                }
                return;
            }
            Err(StaticCallFailure::Inference(failure)) => {
                if !matches!(failure, CallInferenceFailure::Unresolved { .. })
                    || actuals.iter().all(|arg| arg.ty.is_some())
                {
                    self.report_call_inference_failure(span, label, failure);
                }
                return;
            }
        }
        let minimum = signatures
            .iter()
            .map(static_function_minimum_arity)
            .min()
            .unwrap_or(0);
        let maximum = signatures
            .iter()
            .map(static_function_maximum_arity)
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
    }

    pub(in crate::resolve) fn static_function_parameter_accepts_type(
        &mut self,
        signature: &StaticFunctionSignature,
        index: usize,
        actual: usize,
    ) -> Option<bool> {
        let (expected, optional) = self.static_call_parameter(signature, index)?;
        Some(
            self.provided_argument_type(actual, optional)
                .is_none_or(|actual| self.call_types_compatible(expected, actual)),
        )
    }

    pub(in crate::resolve) fn static_call_parameter(
        &self,
        signature: &StaticFunctionSignature,
        index: usize,
    ) -> Option<(usize, bool)> {
        let parameter = signature.parameters.get(index).or_else(|| {
            signature
                .parameters
                .last()
                .filter(|parameter| parameter.is_rest)
        })?;
        let expected = if parameter.is_rest {
            match self.types.get(parameter.type_id) {
                Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => *element,
                _ => parameter.type_id,
            }
        } else {
            parameter.type_id
        };
        Some((expected, parameter.optional))
    }
}
