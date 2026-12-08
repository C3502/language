//! Name collection for the native emitter.
//!
//! The emitter never emits a user-visible identifier that collides with an
//! internal alias, so every internal name is suffixed until it does not occur
//! anywhere in the syntax tree.

use std::collections::BTreeSet;
use tsp::ast::{Expression, ExpressionKind, SourceFile, Statement, StatementKind};

/// Collects every identifier the module mentions, so the emitter can avoid
/// shadowing or redeclaring them with internal aliases.
#[derive(Debug, Default)]
pub struct NameCollector {
    used: BTreeSet<String>,
}

impl NameCollector {
    pub fn collect(source_file: &SourceFile) -> Self {
        let mut collector = Self::default();
        for statement in &source_file.statements {
            collector.collect_statement(statement);
        }
        collector
    }

    /// Returns the given base name with the smallest numeric suffix that does
    /// not collide with any collected name.
    pub fn unique_internal_name(&self, base: &str) -> String {
        let mut candidate = base.to_owned();
        let mut suffix = 1usize;
        while self.used.contains(&candidate) {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    }

    fn collect_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => {
                for specifier in &import.named_imports {
                    if specifier.is_type_only {
                        continue;
                    }
                    if let Some(identifier) = specifier.imported.as_identifier() {
                        self.used.insert(identifier.name.clone());
                    }
                    if let Some(local) = &specifier.local {
                        self.used.insert(local.name.clone());
                    }
                }
            }
            StatementKind::Variable(variable) => {
                for declarator in &variable.declarations {
                    self.collect_pattern_names(&declarator.pattern);
                    if let Some(initializer) = &declarator.initializer {
                        self.collect_expression(initializer);
                    }
                }
            }
            StatementKind::Function(function) => {
                self.used.insert(function.name.name.clone());
                for parameter in &function.parameters {
                    self.collect_pattern_names(&parameter.pattern);
                }
                for statement in &function.body.statements {
                    self.collect_statement(statement);
                }
            }
            StatementKind::If(statement) => {
                self.collect_expression(&statement.condition);
                self.collect_statement(&statement.then_branch);
                if let Some(branch) = &statement.else_branch {
                    self.collect_statement(branch);
                }
            }
            StatementKind::While(statement) => {
                self.collect_expression(&statement.condition);
                self.collect_statement(&statement.body);
            }
            StatementKind::Expression(statement) => {
                self.collect_expression(&statement.expression);
            }
            StatementKind::Return(statement) => {
                if let Some(expression) = &statement.argument {
                    self.collect_expression(expression);
                }
            }
            _ => {}
        }
    }

    fn collect_pattern_names(&mut self, pattern: &tsp::ast::BindingPattern) {
        match pattern {
            tsp::ast::BindingPattern::Identifier(identifier) => {
                self.used.insert(identifier.name.clone());
            }
            tsp::ast::BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        tsp::ast::ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            self.collect_pattern_names(pattern);
                            if let Some(expression) = default_value {
                                self.collect_expression(expression);
                            }
                        }
                        tsp::ast::ArrayBindingElement::Hole(_) => {}
                        tsp::ast::ArrayBindingElement::Rest(rest) => {
                            self.collect_pattern_names(&rest.pattern);
                        }
                    }
                }
            }
        }
    }

    fn collect_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                self.used.insert(identifier.name.clone());
            }
            ExpressionKind::Parenthesized(inner) => {
                self.collect_expression(inner);
            }
            ExpressionKind::Unary { operand, .. } => {
                self.collect_expression(operand);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.collect_expression(left);
                self.collect_expression(right);
            }
            ExpressionKind::Call {
                callee, arguments, ..
            } => {
                self.collect_expression(callee);
                for argument in arguments {
                    if let tsp::ast::CallArgument::Expression(expression) = argument {
                        self.collect_expression(expression);
                    }
                }
            }
            ExpressionKind::Member { object, .. } => {
                self.collect_expression(object);
            }
            ExpressionKind::Index { object, index, .. } => {
                self.collect_expression(object);
                self.collect_expression(index);
            }
            _ => {}
        }
    }
}
