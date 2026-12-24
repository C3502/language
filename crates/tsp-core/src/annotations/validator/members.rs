//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn check_nested_annotation(&mut self, annotation: &'a Annotation) {
        let name = annotation_name(annotation);
        match self.semantics.resolve_annotation(&annotation.name) {
            AnnotationSymbol::UserAnnotation(rule) => {
                self.validate_annotation_call(annotation, &rule);
            }
            AnnotationSymbol::Diagnostic | AnnotationSymbol::External => {}
            AnnotationSymbol::Unknown => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "unknown-annotation",
                    format!("unknown nested annotation `@{name}`"),
                ));
            }
            AnnotationSymbol::Macro
            | AnnotationSymbol::BuiltinMacro(_)
            | AnnotationSymbol::StdEnum(_)
            | AnnotationSymbol::MetaAnnotation(_)
            | AnnotationSymbol::Namespace(_) => {
                self.error(
                    annotation.span,
                    format!("`@{name}` is not valid as a nested annotation value"),
                );
            }
        }
    }

    pub(crate) fn check_arrow_function(&mut self, arrow: &'a ArrowFunctionExpression) {
        self.check_parameters(&arrow.parameters, None);
        let mut scope = ConstantScope::new();
        for parameter in &arrow.parameters {
            collect_runtime_bindings(&parameter.pattern, &mut scope);
        }
        self.with_constant_scope(scope, |validator| match &arrow.body {
            ArrowFunctionBody::Expression(expression) => validator.check_expression(expression),
            ArrowFunctionBody::Block(block) => validator.check_statements(&block.statements),
        });
    }

    pub(crate) fn record_class_parent(&mut self, class: &ClassDeclaration) {
        let Some(scope) = self.declaration_scope() else {
            return;
        };
        let names = match &class.extends {
            Some(ClassHeritage::Type(ty)) => match &ty.kind {
                TypeNodeKind::Named { name, .. } => vec![name.clone()],
                TypeNodeKind::Qualified { name, .. } => name.segments.clone(),
                _ => return,
            },
            Some(ClassHeritage::Expression(expr)) => match nominal::member_path(expr) {
                Some(names) => names,
                None => return,
            },
            None => return,
        };
        let local = if let [name] = names.as_slice() {
            match self.identifier_constant_binding(name) {
                Some((_, ConstantBinding::Class(span))) => Some(AnnotationSite {
                    path: scope.path.to_owned(),
                    span: *span,
                }),
                Some(_) => return,
                None => None,
            }
        } else {
            None
        };
        let base = local.or_else(|| {
            let LinkedType::Class {
                canonical,
                declaration,
            } = scope.lookup(&names, class.name.span, false)?
            else {
                return None;
            };
            Some(AnnotationSite {
                path: scope.for_identity(&canonical).path.to_owned(),
                span: declaration.name.span,
            })
        });
        if let Some(base) = base {
            let subject = AnnotationSite {
                path: scope.path.to_owned(),
                span: class.name.span,
            };
            self.metadata.parents.push((subject, base));
        }
    }

    pub(crate) fn check_class_members(&mut self, members: &'a [ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassFieldDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    if let Some(initializer) = &field.initializer {
                        self.check_expression(initializer);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassMethodDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::ClassMethodParameterDeclaration),
                    );
                    self.check_body(&method.parameters, &method.body);
                }
                ClassMemberKind::Getter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassGetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                    if let Some(body) = &accessor.body {
                        self.check_body(&accessor.parameters, body);
                    }
                }
                ClassMemberKind::Setter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassSetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                    if let Some(body) = &accessor.body {
                        self.check_body(&accessor.parameters, body);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_parameters(&constructor.parameters, None);
                    self.check_body(&constructor.parameters, &constructor.body);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_statements(&block.body.statements);
                }
                ClassMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, member.span, &member.annotations);
                }
            }
        }
    }

    pub(crate) fn check_interface_members(&mut self, members: &'a [InterfaceMember]) {
        for member in members {
            match &member.kind {
                InterfaceMemberKind::Field(_) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceFieldDeclaration),
                        member.span,
                        &member.annotations,
                    );
                }
                InterfaceMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceMethodDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::InterfaceMethodParameterDeclaration),
                    );
                }
                InterfaceMemberKind::Getter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceGetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::Setter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceSetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_parameters(&signature.parameters, None);
                }
                InterfaceMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, member.span, &member.annotations);
                }
            }
            if let InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) = &member.kind
            {
                if let Some(body) = &method.body {
                    self.check_body(&method.parameters, body);
                }
            }
        }
    }

    pub(crate) fn check_parameters(
        &mut self,
        parameters: &'a [Parameter],
        target: Option<AnnotationTarget>,
    ) {
        for parameter in parameters {
            self.check_annotations(target, parameter.span, &parameter.annotations);
            if let Some(default_value) = &parameter.default_value {
                self.check_expression(default_value);
            }
        }
    }
}
