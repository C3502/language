//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn check_annotations(
        &mut self,
        target: Option<AnnotationTarget>,
        target_span: Span,
        annotations: &'a [Annotation],
    ) {
        self.check_annotations_impl(target, target_span, annotations);
    }

    pub(crate) fn check_import_annotations(&mut self, annotations: &'a [Annotation]) {
        for annotation in annotations {
            let name = annotation_name(annotation);
            match self.semantics.resolve_annotation(&annotation.name) {
                AnnotationSymbol::Macro | AnnotationSymbol::External => {}
                AnnotationSymbol::UserAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!(
                            "ordinary annotation `@{name}` cannot modify an import; only macros may do so"
                        ),
                    );
                }
                AnnotationSymbol::BuiltinMacro(builtin) => {
                    self.validate_conditional_macro_arguments(annotation, builtin);
                }
                AnnotationSymbol::MetaAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!("built-in meta-annotation `@{name}` cannot modify an import"),
                    );
                }
                AnnotationSymbol::Diagnostic => {
                    self.error(
                        annotation.span,
                        "`@Diagnostic` is only valid as a nested annotation value",
                    );
                }
                AnnotationSymbol::StdEnum(_)
                | AnnotationSymbol::Namespace(_)
                | AnnotationSymbol::Unknown => {
                    self.unknown_annotation(annotation, &name);
                }
            }
        }
    }

    pub(crate) fn check_macro_annotations(&mut self, annotations: &'a [Annotation]) {
        self.check_annotations_impl(None, Span::empty(0), annotations);
    }

    pub(crate) fn check_annotations_impl(
        &mut self,
        target: Option<AnnotationTarget>,
        target_span: Span,
        annotations: &'a [Annotation],
    ) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for annotation in annotations {
            let name = annotation_name(annotation);
            match self.semantics.resolve_annotation(&annotation.name) {
                AnnotationSymbol::UserAnnotation(rule) => {
                    if let Some(target) = target {
                        if rule
                            .targets
                            .as_ref()
                            .is_some_and(|targets| !targets.contains(&target))
                        {
                            self.error(
                                annotation.span,
                                format!(
                                    "annotation `@{name}` is not allowed on a {}",
                                    target.description()
                                ),
                            );
                        }
                    } else {
                        self.error(
                            annotation.span,
                            format!("annotation `@{name}` is not allowed in this position"),
                        );
                    }

                    let count = counts
                        .entry(self.annotation_identity(annotation, &rule))
                        .or_insert(0);
                    *count += 1;
                    if *count > 1 && !rule.repeatable {
                        self.error(
                            annotation.span,
                            format!("annotation `@{name}` is not repeatable"),
                        );
                    }
                    match self.evaluate_annotation_call_with_rule(annotation, &rule) {
                        Ok(ConstantValue::Annotation { name: identity, .. }) => {
                            if let (Some(target), Some(scope)) = (target, self.declaration_scope())
                            {
                                let site = AnnotationSite {
                                    path: scope.path.to_owned(),
                                    span: target_span,
                                };
                                self.metadata.declarations.push((
                                    EffectiveAnnotation {
                                        identity,
                                        retention: rule.retention,
                                        target,
                                        declared_on: site.clone(),
                                        effective_on: site,
                                        application_span: annotation.span,
                                    },
                                    rule.inherited,
                                    rule.repeatable,
                                ));
                            }
                        }
                        Ok(_) => {}
                        Err(error) => self.report_constant_error(error),
                    }
                }
                AnnotationSymbol::Macro | AnnotationSymbol::External => {}
                AnnotationSymbol::BuiltinMacro(builtin) => {
                    self.validate_conditional_macro_arguments(annotation, builtin);
                }
                AnnotationSymbol::MetaAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!(
                            "built-in meta-annotation `@{name}` is only allowed on annotation declarations"
                        ),
                    );
                }
                AnnotationSymbol::Diagnostic => {
                    self.error(
                        annotation.span,
                        "`@Diagnostic` is only valid as a nested annotation value",
                    );
                }
                AnnotationSymbol::StdEnum(_)
                | AnnotationSymbol::Namespace(_)
                | AnnotationSymbol::Unknown => {
                    self.unknown_annotation(annotation, &name);
                }
            }
        }
    }

    pub(crate) fn unknown_annotation(&mut self, annotation: &'a Annotation, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            annotation.span,
            "unknown-annotation",
            format!("unknown annotation or macro `@{name}`"),
        ));
    }

    pub(crate) fn validate_conditional_macro_arguments(
        &mut self,
        annotation: &'a Annotation,
        builtin: BuiltinMacro,
    ) {
        self.diagnostics
            .extend(conditional_macro_argument_diagnostics(
                annotation,
                builtin,
                self.semantics,
            ));
    }

    pub(crate) fn validate_annotation_default(
        &mut self,
        expression: &'a Expression,
        type_node: &TypeNode,
    ) {
        match self.evaluate_annotation_constant(expression) {
            Ok(value) => {
                if !self.annotation_type_accepts(type_node, Some(&value), self.declaration_scope())
                {
                    self.error_with_code(
                        expression.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        format!(
                            "annotation default value type `{}` is not assignable to parameter type `{}`",
                            value.category(),
                            annotation_type_display(type_node)
                        ),
                    );
                }
            }
            Err(error) => self.report_constant_error(error),
        }
    }

    pub(crate) fn validate_annotation_call(
        &mut self,
        annotation: &'a Annotation,
        rule: &UserAnnotationRule,
    ) {
        if let Err(error) = self.evaluate_annotation_call_with_rule(annotation, rule) {
            self.report_constant_error(error);
        }
    }

    pub(crate) fn report_constant_error(&mut self, error: ConstantEvaluationError) {
        let span = error.span;
        let (code, message) = split_constant_error(error);
        self.error_with_code(span, code, message);
    }

    pub(crate) fn annotation_identity(
        &self,
        annotation: &Annotation,
        rule: &UserAnnotationRule,
    ) -> String {
        match self
            .declaration_scope()
            .and_then(|scope| scope.lookup(&annotation.name.segments, annotation.span, true))
        {
            Some(LinkedType::Annotation { canonical, .. }) => canonical,
            _ => rule.identity.clone(),
        }
    }
}
