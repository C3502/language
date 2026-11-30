use super::{
    constant_scope_for_statements, AnnotationSemantics, AnnotationValidator, ConstantBinding,
    ConstantScope, ConstantValue, TypeEnvironment,
};
use crate::ast::{
    CatchParameter, EnumDeclaration, Expression, ExpressionKind, ForEachBinding, ForInitializer,
    Statement,
};
use crate::compile_time::Context;
use std::collections::HashMap;

#[derive(Debug)]
enum Binding {
    Constant(Box<Expression>),
    Enum(Box<EnumDeclaration>),
    Runtime,
}

/// The graph and the validator visit different ASTs. Keep declarations in their lexical
/// scopes and evaluate the requested expression with the language's constant evaluator.
#[derive(Debug, Default)]
pub(crate) struct ConstantStrings<'a> {
    scopes: Vec<HashMap<String, Binding>>,
    semantics: AnnotationSemantics,
    environment: TypeEnvironment,
    compile_time: Option<Context<'a>>,
}

impl<'a> ConstantStrings<'a> {
    pub(crate) fn new(
        statements: &[Statement],
        semantics: &AnnotationSemantics,
        compile_time: Option<Context<'a>>,
    ) -> Self {
        Self {
            scopes: Vec::new(),
            environment: TypeEnvironment::collect(statements, semantics),
            semantics: semantics.clone(),
            compile_time,
        }
    }

    pub(crate) fn push_scope(&mut self, statements: &[Statement]) {
        self.push_bindings(constant_scope_for_statements(statements));
    }

    pub(crate) fn push_for_scope(&mut self, init: Option<&ForInitializer>) {
        let mut scope = ConstantScope::new();
        if let Some(ForInitializer::Variable(variable)) = init {
            super::collect_variable_bindings(variable, &mut scope);
        }
        self.push_bindings(scope);
    }

    pub(crate) fn push_iteration_scope(&mut self, binding: &ForEachBinding) {
        let mut scope = ConstantScope::new();
        if let ForEachBinding::Variable(variable) = binding {
            for decl in &variable.declarations {
                super::collect_runtime_bindings(&decl.pattern, &mut scope);
            }
        }
        self.push_bindings(scope);
    }

    pub(crate) fn push_catch_scope(&mut self, param: Option<&CatchParameter>) {
        let mut scope = ConstantScope::new();
        if let Some(param) = param {
            scope.insert(param.name.name.clone(), ConstantBinding::Runtime);
            if let Some(pattern) = &param.pattern {
                super::collect_runtime_pattern_bindings(pattern, &mut scope);
            }
        }
        self.push_bindings(scope);
    }

    fn push_bindings(&mut self, bindings: ConstantScope<'_>) {
        let scope = bindings
            .into_iter()
            .map(|(name, binding)| {
                let binding = match binding {
                    ConstantBinding::Initializer(e) => Binding::Constant(Box::new(e.clone())),
                    ConstantBinding::Enum(e) => Binding::Enum(Box::new(e.clone())),
                    ConstantBinding::Class(_) | ConstantBinding::Runtime => Binding::Runtime,
                    ConstantBinding::Value(_) => unreachable!("new scopes contain declarations"),
                };
                (name, binding)
            })
            .collect();
        self.scopes.push(scope);
    }

    pub(crate) fn push_shadow_scope(&mut self, names: impl IntoIterator<Item = impl Into<String>>) {
        self.scopes.push(
            names
                .into_iter()
                .map(|name| (name.into(), Binding::Runtime))
                .collect(),
        );
    }

    pub(crate) fn shadows_import(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .skip(1)
            .any(|scope| scope.contains_key(name))
    }

    pub(crate) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// A run-time property key may use a different implementation of a function,
    /// or read a mutated array. Fold only expressions built from immutable scalars.
    pub(crate) fn property_key(&self, expr: &Expression) -> Option<String> {
        if let ExpressionKind::StringLiteral(literal) = &expr.kind {
            return Some(literal.value.clone());
        }
        if matches!(
            expr.kind,
            ExpressionKind::NumberLiteral(_) | ExpressionKind::BigIntLiteral(_)
        ) {
            return None;
        }
        Self::scalar_expression(&self.scopes, expr, &mut HashMap::new())
            .then(|| self.resolve(expr))
            .flatten()
    }

    fn scalar_expression(
        scopes: &[HashMap<String, Binding>],
        expr: &Expression,
        constants: &mut HashMap<*const Expression, bool>,
    ) -> bool {
        match &expr.kind {
            ExpressionKind::Identifier(id) => {
                if id.quote_origin.is_some() {
                    return false;
                }
                let Some((i, Binding::Constant(init))) = scopes
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(i, scope)| scope.get(&id.name).map(|binding| (i, binding)))
                else {
                    return false;
                };
                let ptr = std::ptr::from_ref(init.as_ref());
                if let Some(result) = constants.get(&ptr) {
                    return *result;
                }
                // An initializer encountered again while evaluating itself is cyclic.
                constants.insert(ptr, false);
                let result = Self::scalar_expression(&scopes[..=i], init, constants);
                constants.insert(ptr, result);
                result
            }
            ExpressionKind::Parenthesized(inner) | ExpressionKind::Unary { operand: inner, .. } => {
                Self::scalar_expression(scopes, inner, constants)
            }
            ExpressionKind::Binary { left, right, .. } => {
                Self::scalar_expression(scopes, left, constants)
                    && Self::scalar_expression(scopes, right, constants)
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => [condition, when_true, when_false]
                .iter()
                .all(|e| Self::scalar_expression(scopes, e, constants)),
            ExpressionKind::Template(t) => t
                .expressions
                .iter()
                .all(|e| Self::scalar_expression(scopes, e, constants)),
            ExpressionKind::StringLiteral(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => true,
            _ => false,
        }
    }

    pub(crate) fn resolve(&self, expression: &Expression) -> Option<String> {
        if let ExpressionKind::StringLiteral(literal) = &expression.kind {
            return Some(literal.value.clone());
        }
        let constant_scopes = self
            .scopes
            .iter()
            .map(|scope| {
                scope
                    .iter()
                    .map(|(name, binding)| {
                        let binding = match binding {
                            Binding::Constant(e) => ConstantBinding::Initializer(e),
                            Binding::Enum(e) => ConstantBinding::Enum(e),
                            Binding::Runtime => ConstantBinding::Runtime,
                        };
                        (name.clone(), binding)
                    })
                    .collect::<ConstantScope>()
            })
            .collect();
        let mut evaluator = AnnotationValidator {
            metadata: Default::default(),
            semantics: &self.semantics,
            environment: &self.environment,
            compile_time: self.compile_time.clone(),
            constant_scopes,
            diagnostics: Vec::new(),
            evaluating_initializers: Vec::new(),
        };
        match evaluator.evaluate_constant(expression).ok()? {
            ConstantValue::String(path) => Some(path),
            _ => None,
        }
    }
}
