//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_promise_method_call(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some((value, error)) = self.promise_receiver(object) else {
            return;
        };
        let method = property.name.as_str();
        let argument_count = arguments.len() + usize::from(trailing_closure.is_some());
        let expected = match method {
            "then" => (0, 2),
            "catch" => (1, 1),
            "finally" => (0, 1),
            _ => return,
        };
        if argument_count < expected.0 || argument_count > expected.1 {
            let expected_text = if expected.0 == expected.1 {
                expected.0.to_string()
            } else {
                format!("{} to {}", expected.0, expected.1)
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `Promise.{method}` expects {expected_text} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }

        let callbacks = match method {
            "then" => vec![(0, Some(value)), (1, Some(error))],
            "catch" => vec![(0, Some(error))],
            "finally" => vec![(0, None)],
            _ => Vec::new(),
        };
        for (index, expected_parameter) in callbacks {
            if self.promise_callback_is_absent(arguments, trailing_closure, index) {
                continue;
            }
            let span = if let Some(CallArgument::Expression(expression)) = arguments.get(index) {
                expression.span
            } else if index == arguments.len() {
                trailing_closure.map_or(property.span, |closure| closure.span)
            } else {
                property.span
            };
            let Some(callback_type) =
                self.promise_callback_static_type(arguments, trailing_closure, index)
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("callback {index} of `Promise.{method}` must be a function"),
                ));
                continue;
            };
            let Some(StaticType::Function { signatures }) = self.types.get(callback_type).cloned()
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "argument-type",
                    format!("callback {index} of `Promise.{method}` must be a function"),
                ));
                continue;
            };
            let compatible = signatures.iter().any(|signature| {
                if let Some(expected_parameter) = expected_parameter {
                    signature.parameters.first().is_none_or(|parameter| {
                        self.static_types_compatible(parameter.type_id, expected_parameter)
                    })
                } else {
                    static_function_minimum_arity(signature) == 0
                }
            });
            if compatible {
                continue;
            }
            let detail = expected_parameter.map_or_else(
                || "must not require parameters".to_owned(),
                |expected_parameter| {
                    format!(
                        "must accept `{}`",
                        self.display_static_type(expected_parameter)
                    )
                },
            );
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "argument-type",
                format!("callback {index} of `Promise.{method}` {detail}"),
            ));
        }
    }

    pub(in crate::resolve) fn check_promise_static_call(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
    ) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        if !self.is_promise_static_expression(object) {
            return;
        }
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            return;
        }
        let method = property.name.as_str();
        let (minimum, maximum) = match method {
            "resolve" => (0, 1),
            "reject" | "any" | "race" => (1, 1),
            "all" => (1, 2),
            _ => return,
        };
        let argument_count = arguments.len();
        if argument_count < minimum || argument_count > maximum {
            let expected = if minimum == maximum {
                minimum.to_string()
            } else {
                format!("{minimum} to {maximum}")
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "argument-count",
                format!(
                    "call to `Promise.{method}` expects {expected} argument(s), but {argument_count} were provided"
                ),
            ));
            return;
        }
        if method == "reject" {
            let Some(CallArgument::Expression(expression)) = arguments.first() else {
                return;
            };
            let Some(type_id) = self.static_type_for_expression(expression) else {
                return;
            };
            let error_type = self
                .static_type_for_annotation(&TypeNode {
                    span: expression.span,
                    kind: TypeNodeKind::Named {
                        name: Identifier::new(expression.span, "Error"),
                        arguments: Vec::new(),
                    },
                })
                .unwrap_or_else(|| self.intern_type(StaticType::Class("Error".to_owned())));
            if !self.static_types_compatible(error_type, type_id) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "argument-type",
                    format!(
                        "argument 1 of `Promise.reject` must extend `Error`, but received `{}`",
                        self.display_static_type(type_id)
                    ),
                ));
            }
            return;
        }

        if method == "all" {
            if let Some(CallArgument::Expression(expression)) = arguments.get(1) {
                let mode_valid =
                    self.static_type_for_expression(expression)
                        .is_some_and(|type_id| match self.types.get(type_id) {
                            Some(StaticType::Undefined) => true,
                            Some(StaticType::EnumMember { enum_name, member }) => {
                                (member == "FailFast" || member == "AllSettled")
                                    && (enum_name.as_str() == "SettleMode"
                                        || self.same_std_nominal_identity(enum_name, "SettleMode"))
                            }
                            _ => false,
                        });
                if !mode_valid {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        expression.span,
                        "argument-type",
                        "argument 2 of `Promise.all` must be `SettleMode.FailFast` or `SettleMode.AllSettled`",
                    ));
                }
            }
        }

        if matches!(method, "all" | "any" | "race") {
            let Some(CallArgument::Expression(expression)) = arguments.first() else {
                return;
            };
            let Some(type_id) = self.static_type_for_expression(expression) else {
                return;
            };
            let Some(iteration) = self.iteration_source_element(type_id, &mut HashSet::new())
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "argument-type",
                    format!(
                        "argument 1 of `Promise.{method}` must implement synchronous Iterable, but received `{}`",
                        self.display_static_type(type_id)
                    ),
                ));
                return;
            };
            if iteration.semantics != IterationSemantics::Sync {
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "argument-type",
                    format!(
                        "argument 1 of `Promise.{method}` must implement synchronous Iterable, but received an asynchronous iterable"
                    ),
                ));
            }
        }
    }

    pub(in crate::resolve) fn contract_type_argument_constraint_failure(
        &mut self,
        contract: &CallableContract,
        type_arguments: &[TypeNode],
        base_substitutions: &HashMap<String, usize>,
    ) -> Option<(Span, usize, usize, String)> {
        let mut substitutions = base_substitutions.clone();
        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
            if let Some(argument_type) =
                self.static_type_for_annotation_inner(argument, &substitutions, &mut HashSet::new())
            {
                substitutions.insert(parameter.name.name.clone(), argument_type);
            }
        }
        for (parameter, argument) in contract.type_parameters.iter().zip(type_arguments) {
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
            let Some(argument_type) = self.static_type_for_annotation_inner(
                argument,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if self.static_types_compatible(constraint_type, argument_type) {
                continue;
            }
            return Some((
                argument.span,
                argument_type,
                constraint_type,
                parameter.name.name.clone(),
            ));
        }
        None
    }
}
