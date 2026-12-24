//! Annotations: validator state and diagnostics.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn declaration_scope(&self) -> Option<DeclarationScope<'_>> {
        self.semantics
            .quote_project
            .as_ref()
            .map(|project| DeclarationScope {
                project,
                path: &self.semantics.module_path,
            })
            .or_else(|| {
                self.compile_time
                    .as_ref()
                    .map(crate::compile_time::Context::declaration_scope)
            })
    }

    pub(crate) fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    pub(crate) fn error_with_code(
        &mut self,
        span: Span,
        code: &'static str,
        message: impl Into<String>,
    ) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    pub(crate) fn with_constant_scope<T>(
        &mut self,
        scope: ConstantScope<'a>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.constant_scopes.push(scope);
        let result = run(self);
        self.constant_scopes.pop();
        result
    }

    pub(crate) fn check_statements(&mut self, statements: &'a [Statement]) {
        self.with_constant_scope(constant_scope_for_statements(statements), |validator| {
            for statement in statements {
                validator.check_statement(statement);
            }
        });
    }

    pub(crate) fn check_body(&mut self, parameters: &[Parameter], body: &'a BlockStatement) {
        let mut scope = ConstantScope::new();
        for parameter in parameters {
            collect_runtime_bindings(&parameter.pattern, &mut scope);
        }
        self.with_constant_scope(scope, |validator| {
            validator.check_statements(&body.statements)
        });
    }

    pub(crate) fn check_statement(&mut self, statement: &'a Statement) {
        match &statement.kind {
            StatementKind::Import(import) => {
                self.check_import_annotations(&import.annotations);
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.check_statement(inner);
                }
                ExportKind::DefaultExpression(expression) => self.check_expression(expression),
                _ => {}
            },
            StatementKind::Function(function) => {
                self.check_annotations(
                    Some(AnnotationTarget::FunctionDeclaration),
                    function.span,
                    &function.annotations,
                );
                self.check_parameters(
                    &function.parameters,
                    Some(AnnotationTarget::FunctionParameterDeclaration),
                );
                self.check_body(&function.parameters, &function.body);
            }
            StatementKind::Class(class) => {
                self.record_class_parent(class);
                self.check_annotations(
                    Some(AnnotationTarget::ClassDeclaration),
                    class.name.span,
                    &class.annotations,
                );
                self.check_class_members(&class.members);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.check_annotations(
                    Some(AnnotationTarget::EnumDeclaration),
                    enum_declaration.span,
                    &enum_declaration.annotations,
                );
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.check_annotations(
                    Some(AnnotationTarget::InterfaceDeclaration),
                    interface.span,
                    &interface.annotations,
                );
                self.check_interface_members(&interface.members);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.check_annotations(None, type_alias.span, &type_alias.annotations);
            }
            StatementKind::Namespace(namespace) => {
                self.check_annotations(None, namespace.span, &namespace.annotations);
                self.check_statements(&namespace.body);
            }
            StatementKind::Annotation(annotation) => {
                self.check_annotation_declaration(annotation);
            }
            StatementKind::Macro(macro_declaration) => {
                self.check_macro_declaration(macro_declaration);
                self.check_body(&macro_declaration.parameters, &macro_declaration.body);
            }
            StatementKind::DeclareGlobal(global) => self.check_statements(&global.body),
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.check_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.check_expression(&if_statement.condition);
                self.check_statements(std::slice::from_ref(&*if_statement.then_branch));
                if let Some(branch) = &if_statement.else_branch {
                    self.check_statements(std::slice::from_ref(&**branch));
                }
            }
            StatementKind::While(while_statement) => {
                self.check_expression(&while_statement.condition);
                self.check_statements(std::slice::from_ref(&*while_statement.body));
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.check_statements(std::slice::from_ref(&*do_while_statement.body));
                self.check_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                let mut scope = ConstantScope::new();
                if let Some(ForInitializer::Variable(variable)) = &for_statement.initializer {
                    collect_variable_bindings(variable, &mut scope);
                }
                self.with_constant_scope(scope, |validator| {
                    if let Some(initializer) = &for_statement.initializer {
                        match initializer {
                            ForInitializer::Variable(variable) => {
                                for declaration in &variable.declarations {
                                    if let Some(initializer) = &declaration.initializer {
                                        validator.check_expression(initializer);
                                    }
                                }
                            }
                            ForInitializer::Expression(expression) => {
                                validator.check_expression(expression);
                            }
                        }
                    }
                    if let Some(condition) = &for_statement.condition {
                        validator.check_expression(condition);
                    }
                    if let Some(update) = &for_statement.update {
                        validator.check_expression(update);
                    }
                    validator.check_statements(std::slice::from_ref(&*for_statement.body));
                });
            }
            StatementKind::ForIn(for_in_statement) => {
                self.check_for_each(
                    &for_in_statement.binding,
                    &for_in_statement.expression,
                    &for_in_statement.body,
                );
            }
            StatementKind::ForOf(for_of_statement) => {
                self.check_for_each(
                    &for_of_statement.binding,
                    &for_of_statement.expression,
                    &for_of_statement.body,
                );
            }
            StatementKind::Try(try_statement) => {
                self.check_statements(&try_statement.body.statements);
                for clause in &try_statement.catch_clauses {
                    let mut scope = ConstantScope::new();
                    if let Some(parameter) = &clause.parameter {
                        scope.insert(parameter.name.name.clone(), ConstantBinding::Runtime);
                        if let Some(pattern) = &parameter.pattern {
                            collect_runtime_pattern_bindings(pattern, &mut scope);
                        }
                    }
                    self.with_constant_scope(scope, |validator| {
                        if let Some(guard) =
                            clause.parameter.as_ref().and_then(|p| p.guard.as_ref())
                        {
                            validator.check_expression(guard);
                        }
                        validator.check_statements(&clause.body.statements);
                    });
                }
                if let Some(body) = &try_statement.finally_body {
                    self.check_statements(&body.statements);
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.check_expression(&declaration.initializer);
                }
            }
            StatementKind::Block(block) => self.check_statements(&block.statements),
            StatementKind::Expression(expression_statement) => {
                self.check_expression(&expression_statement.expression);
            }
        }
    }
}
