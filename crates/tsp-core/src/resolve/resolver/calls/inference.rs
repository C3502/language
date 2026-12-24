//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_implicit_generic_call(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_return_type: Option<usize>,
    ) {
        let Some(identifier) = direct_identifier(callee) else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };

        let class_name = if binding.kind == BindingKind::Class {
            identifier.name.clone()
        } else {
            let Some(owner) = self.binding_constructor_owner(binding) else {
                return;
            };
            owner
        };
        let Some(info) = self.classes.get(&class_name) else {
            return;
        };
        let parameters = info.type_parameters.clone();
        let contracts = info.constructors.clone();
        if contracts.is_empty() {
            return;
        }
        if !type_arguments.is_empty()
            && !type_parameter_arity(&parameters).accepts(type_arguments.len())
        {
            if self.reported_call_errors.insert((
                callee.span.start,
                callee.span.end,
                "type-argument-count",
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "type-argument-count",
                    format!(
                        "call to `{}` expects {} type argument(s), but {} were provided",
                        identifier.name,
                        parameters.len(),
                        type_arguments.len()
                    ),
                ));
            }
            return;
        }
        let argument_count = self
            .expanded_argument_types(arguments)
            .as_ref()
            .map_or(arguments.len(), Vec::len)
            + usize::from(trailing_closure);
        let mut failure = None;
        let mut count_matched = false;
        for contract in &contracts {
            if !Self::callable_accepts_argument_count(contract, argument_count) {
                continue;
            }
            count_matched = true;
            let mut generic_parameters = parameters.clone();
            for parameter in &contract.type_parameters {
                if generic_parameters
                    .iter()
                    .any(|candidate| candidate.name.name == parameter.name.name)
                {
                    continue;
                }
                generic_parameters.push(parameter.clone());
            }
            let generic_names = generic_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect::<HashSet<_>>();
            let mut inference_contract = contract.clone();
            inference_contract.type_parameters = generic_parameters;
            if let Some(node) = self.class_instance_type_node(&class_name, &parameters) {
                inference_contract.return_type = Some(node);
            }
            for parameter in &mut inference_contract.type_parameters {
                if parameter.default.is_none()
                    && parameter.constraint.is_none()
                    && parameters
                        .iter()
                        .any(|class_parameter| class_parameter.name.name == parameter.name.name)
                {
                    parameter.default = std_type_node("unknown");
                }
            }
            match self.call_substitutions_with_context(
                &inference_contract,
                type_arguments,
                arguments,
                &HashMap::new(),
                contextual_return_type,
                true,
            ) {
                Ok(substitutions) => {
                    if generic_names
                        .iter()
                        .all(|name| substitutions.contains_key(name))
                    {
                        return;
                    }
                    if failure.is_none() {
                        failure = generic_names.iter().find_map(|name| {
                            (!substitutions.contains_key(name)).then(|| {
                                CallInferenceFailure::Unresolved {
                                    parameter: name.clone(),
                                }
                            })
                        });
                    }
                }
                Err(error) => {
                    if failure.is_none() {
                        failure = Some(error);
                    }
                }
            }
        }

        if contracts.is_empty() || !count_matched {
            if arguments.is_empty() && contracts.is_empty() {
                return;
            }
            return;
        }
        let Some(failure) = failure else {
            return;
        };
        let key = (
            callee.span.start,
            callee.span.end,
            match failure {
                CallInferenceFailure::Constraint { .. } => "type-argument-constraint",
                _ => "generic-inference",
            },
        );
        if !self.reported_call_errors.insert(key) {
            return;
        }
        let label = identifier.name.clone();
        match failure {
            CallInferenceFailure::Conflict {
                parameter,
                first,
                second,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "generic-inference",
                    format!(
                        "cannot infer a unique type for `{parameter}` in call to `{label}`: `{}` and `{}` both constrain it",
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
                    callee.span,
                    "type-argument-constraint",
                    format!(
                        "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                        self.display_static_type(argument),
                        self.display_static_type(constraint)
                    ),
                ));
            }
            CallInferenceFailure::Argument {
                index,
                expected,
                actual,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "argument-type",
                    format!(
                        "argument {} of `{label}` expects `{}`, but received `{}`",
                        index + 1,
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            CallInferenceFailure::Unresolved { parameter } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    callee.span,
                    "generic-inference",
                    format!(
                        "cannot infer type parameter `{parameter}` for call to `{label}`; provide explicit type arguments"
                    ),
                ));
            }
        }
    }

    pub(in crate::resolve) fn report_call_inference_failure(
        &mut self,
        span: Span,
        label: &str,
        failure: CallInferenceFailure,
    ) {
        let code = match failure {
            CallInferenceFailure::Constraint { .. } => "type-argument-constraint",
            CallInferenceFailure::Argument { .. } => "argument-type",
            CallInferenceFailure::Conflict { .. } | CallInferenceFailure::Unresolved { .. } => {
                "generic-inference"
            }
        };
        if !self
            .reported_call_errors
            .insert((span.start, span.end, code))
        {
            return;
        }
        match failure {
            CallInferenceFailure::Conflict {
                parameter,
                first,
                second,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "cannot infer a unique type for `{parameter}` in call to `{label}`: `{}` and `{}` both constrain it",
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
                    span,
                    code,
                    format!(
                        "inferred type `{}` does not satisfy constraint `{}` for type parameter `{parameter}` of `{label}`",
                        self.display_static_type(argument),
                        self.display_static_type(constraint)
                    ),
                ));
            }
            CallInferenceFailure::Argument {
                index,
                expected,
                actual,
            } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "argument {} of `{label}` expects `{}`, but received `{}`",
                        index + 1,
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            CallInferenceFailure::Unresolved { parameter } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "cannot infer type parameter `{parameter}` for call to `{label}`; provide explicit type arguments"
                    ),
                ));
            }
        }
    }
}
