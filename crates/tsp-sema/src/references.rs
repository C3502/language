//! Pass 2: expression, pattern, and value-reference resolution.
//!
//! Walks every expression form and binding pattern, writing resolved symbol
//! identities into `value_refs` and diagnosing unresolved names, type-only
//! import misuse, and missing member accesses. Type-level references live in
//! [`crate::types`]. The AST is never mutated.

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, Expr, ExprKind, Ident, MatchArm, MatchArmBody, NodeId,
    Pattern, PatternKind, QualifiedName, QuotePart, TemplatePart, VariableKind, YieldValue,
};

use crate::resolve::Resolver;
use crate::symbol::{ScopeId, ScopeKind, SymbolId, SymbolKind};

impl Resolver<'_> {
    // ------------------------------------------------------------------
    // Expressions and patterns
    // ------------------------------------------------------------------

    /// Resolves every name occurring inside `expr`.
    pub(crate) fn resolve_expr(&mut self, expr: &Expr, scope: ScopeId) {
        let _ = self.resolve_expr_symbol(expr, scope);
    }

    /// Tracks direct binding writes, independent of flow. A closure can
    /// escape, so these bindings cannot inherit a fact from its creation site.
    pub(crate) fn resolve_write_target(&mut self, mut expr: &Expr, scope: ScopeId) {
        while let ExprKind::Paren(inner) = &expr.kind {
            expr = inner;
        }
        let symbol = self.resolve_expr_symbol(expr, scope);
        if matches!(expr.kind, ExprKind::Ident(_)) {
            self.written_bindings.extend(symbol);
        }
    }

    /// Resolves an expression and returns the symbol it directly denotes.
    fn resolve_expr_symbol(&mut self, expr: &Expr, scope: ScopeId) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Literal(_) | ExprKind::This | ExprKind::Super | ExprKind::Import(_) => None,
            ExprKind::Ident(ident) => self.resolve_value_ident(ident, expr.id, scope),
            ExprKind::Paren(inner) => self.resolve_expr_symbol(inner, scope),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.resolve_expr(&element.expr, scope);
                }
                None
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    self.resolve_expr(tag, scope);
                }
                for argument in &template.type_args {
                    self.resolve_type(argument, scope);
                }
                for part in &template.parts {
                    if let TemplatePart::Interpolation(interpolation) = part {
                        self.resolve_expr(&interpolation.expr, scope);
                    }
                }
                None
            }
            ExprKind::Unary { operand, .. } => {
                self.resolve_expr(operand, scope);
                None
            }
            ExprKind::Update { operand, .. } => {
                self.resolve_write_target(operand, scope);
                None
            }
            ExprKind::Assign { left, right, .. } => {
                self.resolve_write_target(left, scope);
                self.resolve_expr(right, scope);
                None
            }
            ExprKind::Binary { left, right, .. } => {
                self.resolve_expr(left, scope);
                self.resolve_expr(right, scope);
                None
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.resolve_expr(condition, scope);
                self.resolve_expr(then_branch, scope);
                self.resolve_expr(else_branch, scope);
                None
            }
            ExprKind::InstanceOf { expr, ty } | ExprKind::As { expr, ty } => {
                self.resolve_expr(expr, scope);
                self.resolve_type(ty, scope);
                None
            }
            ExprKind::Await(inner) => {
                self.resolve_expr(inner, scope);
                None
            }
            ExprKind::Yield { value, .. } => {
                if let Some(value) = value {
                    match value {
                        YieldValue::Expr(inner) => self.resolve_expr(inner, scope),
                        YieldValue::Type(ty) => self.resolve_type(ty, scope),
                    }
                }
                None
            }
            ExprKind::Member {
                object, property, ..
            } => {
                let object_symbol = self.resolve_expr_symbol(object, scope)?;
                match self
                    .symbols
                    .lookup_member_in_namespace(object_symbol, &property.name)
                {
                    Some(symbol) => {
                        self.value_refs.insert((self.module, expr.id), symbol);
                        Some(symbol)
                    }
                    None => {
                        if self.symbols.symbol(object_symbol).namespace_scope.is_some() {
                            self.report_missing_member(object_symbol, property, property.span);
                        }
                        None
                    }
                }
            }
            ExprKind::Index { object, index, .. } => {
                self.resolve_expr(object, scope);
                self.resolve_expr(index, scope);
                None
            }
            ExprKind::Call {
                callee,
                type_args,
                effect_args,
                args,
                trailing_closure,
                ..
            } => {
                self.resolve_expr(callee, scope);
                for argument in type_args {
                    self.resolve_type(argument, scope);
                }
                for argument in effect_args {
                    self.resolve_type(argument, scope);
                }
                for argument in args {
                    self.resolve_expr(&argument.expr, scope);
                }
                if let Some(closure) = trailing_closure {
                    self.resolve_isolated_block(closure, scope, ScopeKind::Function);
                }
                None
            }
            ExprKind::ArrowFunction(arrow) => {
                self.resolve_arrow_function(arrow, scope);
                None
            }
            ExprKind::GeneratorFunction(generator) => {
                self.resolve_callable(
                    scope,
                    &generator.type_params,
                    &generator.params,
                    generator.return_type.as_deref(),
                    &[],
                    Some(&generator.body),
                );
                None
            }
            ExprKind::Match(match_expr) => {
                self.resolve_expr(&match_expr.scrutinee, scope);
                for arm in &match_expr.arms {
                    self.resolve_match_arm(arm, scope);
                }
                None
            }
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let QuotePart::Interpolation(interpolation) = part {
                        self.resolve_expr(&interpolation.expr, scope);
                    }
                }
                None
            }
            ExprKind::Try(try_expr) => {
                self.resolve_try_parts(
                    &try_expr.body,
                    &try_expr.catches,
                    try_expr.finally.as_ref(),
                    scope,
                );
                None
            }
        }
    }

    fn resolve_arrow_function(&mut self, arrow: &ArrowFnExpr, scope: ScopeId) {
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let function_scope = self.symbols.add_scope(Some(scope), ScopeKind::Function);
        let type_scope = match &arrow.params {
            ArrowFnParams::Ident(name) => {
                if !name.name.is_empty() {
                    let symbol = self.symbols.add_symbol(
                        name.name.clone(),
                        SymbolKind::Parameter,
                        self.module,
                        name.span,
                        None,
                        false,
                    );
                    self.symbols
                        .bind_value(function_scope, name.name.clone(), symbol);
                }
                function_scope
            }
            ArrowFnParams::List {
                type_params,
                params,
            } => {
                let type_scope = self.resolve_type_params(type_params, function_scope);
                self.resolve_parameters(params, function_scope, type_scope);
                type_scope
            }
        };
        if let Some(return_type) = &arrow.return_type {
            self.resolve_type(return_type, type_scope);
        }
        for effect in &arrow.with_effects {
            self.resolve_type(effect, type_scope);
        }
        match &arrow.body {
            ArrowBody::Block(block) => self.resolve_block(block, function_scope),
            ArrowBody::Expr(expr) => self.resolve_expr(expr, function_scope),
        }
        self.loop_stack = saved_loops;
    }

    fn resolve_match_arm(&mut self, arm: &MatchArm, scope: ScopeId) {
        let arm_scope = self.symbols.add_scope(Some(scope), ScopeKind::MatchArm);
        self.bind_pattern(&arm.pattern, arm_scope);
        if let Some(guard) = &arm.guard {
            self.resolve_expr(guard, arm_scope);
        }
        match &arm.body {
            MatchArmBody::Block(block) => self.resolve_block(block, arm_scope),
            MatchArmBody::Expr(expr) => self.resolve_expr(expr, arm_scope),
        }
    }

    /// Binds the names introduced by `pattern` into `scope` and resolves any
    /// types or enum paths the pattern mentions.
    pub(crate) fn bind_pattern(&mut self, pattern: &Pattern, scope: ScopeId) {
        match &pattern.kind {
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.bind_pattern(alternative, scope);
                }
            }
            PatternKind::Ident { is_mutable, name } => {
                self.bind_pattern_value(scope, name, *is_mutable, pattern.id);
            }
            PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::FloatConstant(_) => {}
            PatternKind::Type {
                is_mutable,
                name,
                ty,
            } => {
                self.resolve_type(ty, scope);
                self.bind_pattern_value(scope, name, *is_mutable, pattern.id);
            }
            PatternKind::Array { elements, rest } => {
                for element in elements.iter().flatten() {
                    self.bind_pattern(element, scope);
                }
                if let Some(rest) = rest {
                    self.bind_pattern(rest, scope);
                }
            }
            PatternKind::Enum { path, args } => {
                // A trailing dot is an intentionally incomplete editor state
                // (`Enum.`).  The parser keeps an empty final path segment so
                // the LSP index can offer variants; do not turn that state
                // into a missing-member diagnostic until a name is authored.
                if path.parts.last().is_some_and(|part| !part.name.is_empty()) {
                    self.resolve_qualified_value(path, pattern.id, scope);
                }
                if let Some(args) = args {
                    for arg in args {
                        self.bind_pattern(arg, scope);
                    }
                }
            }
        }
    }

    fn bind_pattern_value(&mut self, scope: ScopeId, name: &Ident, is_mutable: bool, node: NodeId) {
        if name.name.is_empty() {
            return;
        }
        if let Some(existing) = self.symbols.lookup_value_in_scope(scope, &name.name) {
            self.value_refs.insert((self.module, node), existing);
            self.span_refs.insert(name.span, existing);
            return;
        }
        let variable_kind = if is_mutable {
            VariableKind::Let
        } else {
            VariableKind::Const
        };
        let symbol = self.symbols.add_symbol(
            name.name.clone(),
            SymbolKind::Variable(variable_kind),
            self.module,
            name.span,
            Some(node),
            false,
        );
        self.symbols.bind_value(scope, name.name.clone(), symbol);
        self.value_refs.insert((self.module, node), symbol);
        self.span_refs.insert(name.span, symbol);
    }

    // ------------------------------------------------------------------
    // Lookup helpers and diagnostics
    // ------------------------------------------------------------------

    fn resolve_value_ident(
        &mut self,
        ident: &Ident,
        node: NodeId,
        scope: ScopeId,
    ) -> Option<SymbolId> {
        if let Some(symbol) = self.symbols.lookup_value(scope, &ident.name) {
            self.value_refs.insert((self.module, node), symbol);
            return Some(symbol);
        }
        if let Some(symbol) = self.symbols.lookup_type_only_binding(scope, &ident.name) {
            let binding_span = self.symbols.symbol(symbol).decl_span;
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "cannot use type-only import as a value: `{}`",
                    ident.name
                ))
                .with_code("E2006")
                .with_primary(ident.span, "used as a value here")
                .with_secondary(binding_span, "imported as a type here"),
            );
            return None;
        }
        self.report_unresolved_value(ident.span, &ident.name);
        None
    }

    /// Resolves a dotted value path and records the final symbol under `node`.
    pub(crate) fn resolve_qualified_value(
        &mut self,
        name: &QualifiedName,
        node: NodeId,
        scope: ScopeId,
    ) -> Option<SymbolId> {
        let first = name.parts.first()?;
        let mut symbol = self.resolve_value_ident(first, node, scope)?;
        self.span_refs.entry(first.span).or_insert(symbol);
        let mut seen = HashSet::new();
        seen.insert(symbol);
        for part in &name.parts[1..] {
            let Some(next) = self.symbols.lookup_member_in_namespace(symbol, &part.name) else {
                self.report_missing_member(symbol, part, part.span);
                return None;
            };
            if !seen.insert(next) {
                return None;
            }
            symbol = next;
            self.span_refs.entry(part.span).or_insert(symbol);
        }
        self.value_refs.insert((self.module, node), symbol);
        self.span_refs.entry(name.span).or_insert(symbol);
        Some(symbol)
    }

    fn report_missing_member(&mut self, owner: SymbolId, member: &Ident, span: Span) {
        let owner = self.symbols.symbol(owner).name.clone();
        self.diagnostics.push(
            Diagnostic::error(format!("cannot find member `{}` in `{owner}`", member.name))
                .with_code("E2008")
                .with_primary(span, "member not found"),
        );
    }

    fn report_unresolved_value(&mut self, span: Span, name: &str) {
        self.diagnostics.push(
            Diagnostic::error(format!("cannot find name `{name}`"))
                .with_code("E2008")
                .with_primary(span, "not found in this scope"),
        );
    }
}
