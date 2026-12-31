//! Conservative back-edge effects, resolved by symbol rather than spelling.
use std::collections::HashSet;

use tsp_syntax::ast::*;

use super::{terminates, SymbolId, TypeChecker};

#[derive(Default)]
pub(crate) struct LoopEffects {
    pub(crate) body_writes: HashSet<SymbolId>,
    pub(crate) has_break: bool,
}

struct Scan<'a, 'b> {
    checker: &'a TypeChecker<'b>,
    label: Option<&'a str>,
    nested_loops: usize,
    effects: LoopEffects,
}

impl TypeChecker<'_> {
    pub(crate) fn invalidate_loop_entry(
        &mut self,
        body: &Statement,
        label: Option<&Ident>,
        condition: Option<&Expr>,
        update: Option<&Expr>,
    ) -> LoopEffects {
        let mut scan = Scan {
            checker: self,
            label: label.map(|label| label.name.as_str()),
            nested_loops: 0,
            effects: LoopEffects::default(),
        };
        scan.stmt(body);
        let body_writes = std::mem::take(&mut scan.effects.body_writes);
        scan.maybe_expr(condition);
        scan.maybe_expr(update);
        let LoopEffects {
            body_writes: other_writes,
            has_break,
        } = scan.effects;
        for symbol in body_writes.iter().chain(&other_writes) {
            self.clear_narrowed(*symbol);
        }
        LoopEffects {
            body_writes,
            has_break,
        }
    }
}

impl Scan<'_, '_> {
    fn write(&mut self, target: &Expr) {
        if let Some(symbol) = self.checker.narrowable_symbol(target) {
            self.effects.body_writes.insert(symbol);
        }
    }

    fn block(&mut self, block: &BlockStmt) {
        for stmt in &block.statements {
            self.stmt(stmt);
            if terminates(stmt) {
                break;
            }
        }
    }

    fn target(&mut self, target: &ForTarget, assignment: bool) {
        match target {
            ForTarget::Variable(var) => self.maybe_expr(var.default.as_deref()),
            ForTarget::Expr(expr) => {
                if assignment {
                    self.write(expr);
                }
                self.expr(expr);
            }
        }
    }

    fn nested(&mut self, body: &Statement) {
        self.nested_loops += 1;
        self.stmt(body);
        self.nested_loops -= 1;
    }

    fn stmt(&mut self, stmt: &Statement) {
        match &stmt.kind {
            StmtKind::Block(block) => self.block(block),
            StmtKind::Throw(throw_stmt) => self.expr(&throw_stmt.value),
            StmtKind::Variable(var) => self.maybe_expr(var.default.as_deref()),
            StmtKind::If(branch) => {
                self.expr(&branch.condition);
                let known = boolean(&branch.condition);
                if known != Some(false) {
                    self.stmt(&branch.then_branch);
                }
                if known != Some(true) {
                    if let Some(other) = &branch.else_branch {
                        self.stmt(other);
                    }
                }
            }
            StmtKind::While(stmt) => {
                self.expr(&stmt.condition);
                self.nested(&stmt.body);
            }
            StmtKind::DoWhile(stmt) => {
                self.nested(&stmt.body);
                self.expr(&stmt.condition);
            }
            StmtKind::For(stmt) => {
                if let Some(init) = &stmt.init {
                    self.target(init, false);
                }
                self.maybe_expr(stmt.condition.as_deref());
                self.nested(&stmt.body);
                self.maybe_expr(stmt.update.as_deref());
            }
            StmtKind::ForIn(stmt) => {
                self.target(&stmt.target, true);
                self.expr(&stmt.iterable);
                self.nested(&stmt.body);
            }
            StmtKind::ForOf(stmt) => {
                self.target(&stmt.target, true);
                self.expr(&stmt.iterable);
                self.nested(&stmt.body);
            }
            StmtKind::Try(stmt) => {
                self.block(&stmt.body);
                for catch in &stmt.catches {
                    self.maybe_expr(catch.guard.as_ref());
                    self.block(&catch.body);
                }
                if let Some(finally) = &stmt.finally {
                    self.block(finally);
                }
            }
            StmtKind::Return(stmt) => {
                if let Some(ReturnValue::Expr(expr)) = &stmt.value {
                    self.expr(expr);
                }
            }
            StmtKind::Break(stmt) => {
                self.effects.has_break |= match &stmt.label {
                    Some(label) => self.label == Some(label.name.as_str()),
                    None => self.nested_loops == 0,
                };
            }
            StmtKind::Expr { expr, .. } => self.expr(expr),
            StmtKind::Decl(decl) => {
                if let Declaration::Function(function) = decl.as_ref() {
                    self.callable(|scan| {
                        scan.params(&function.params);
                        if let Some(body) = &function.body {
                            scan.block(body);
                        }
                    });
                }
            }
            StmtKind::TypeAlias(_) | StmtKind::Continue(_) => {}
        }
    }

    /// Include captured writes in back-edge effects, without treating jumps
    /// inside a callable as exits from the surrounding loop.
    fn callable(&mut self, body: impl FnOnce(&mut Self)) {
        let old_break = self.effects.has_break;
        self.nested_loops += 1;
        body(self);
        self.nested_loops -= 1;
        self.effects.has_break = old_break;
    }

    fn params(&mut self, params: &[Parameter]) {
        for param in params {
            self.maybe_expr(param.default.as_ref());
        }
    }

    fn maybe_expr(&mut self, expr: Option<&Expr>) {
        if let Some(expr) = expr {
            self.expr(expr);
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Assign { left, right, .. } => {
                self.write(left);
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Update { operand, .. } => {
                self.write(operand);
                self.expr(operand);
            }
            ExprKind::Paren(value)
            | ExprKind::Await(value)
            | ExprKind::As { expr: value, .. }
            | ExprKind::InstanceOf { expr: value, .. }
            | ExprKind::Unary { operand: value, .. }
            | ExprKind::Member { object: value, .. }
            | ExprKind::Yield {
                value: Some(YieldValue::Expr(value)),
                ..
            } => self.expr(value),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                object: left,
                index: right,
                ..
            } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr(condition);
                self.expr(then_branch);
                self.expr(else_branch);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.expr(callee);
                for arg in args {
                    self.expr(&arg.expr);
                }
                if let Some(block) = trailing_closure {
                    self.callable(|scan| scan.block(block));
                }
            }
            ExprKind::ArrowFunction(arrow) => self.callable(|scan| {
                if let ArrowFnParams::List { params, .. } = &arrow.params {
                    scan.params(params);
                }
                match &arrow.body {
                    ArrowBody::Block(body) => scan.block(body),
                    ArrowBody::Expr(expr) => scan.expr(expr),
                }
            }),
            ExprKind::GeneratorFunction(generator) => self.callable(|scan| {
                scan.params(&generator.params);
                scan.block(&generator.body);
            }),
            ExprKind::Array(items) => {
                for item in items.iter().flatten() {
                    self.expr(&item.expr);
                }
            }
            ExprKind::Template(template) => {
                self.maybe_expr(template.tag.as_deref());
                for part in &template.parts {
                    if let TemplatePart::Interpolation(part) = part {
                        self.expr(&part.expr);
                    }
                }
            }
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let QuotePart::Interpolation(part) = part {
                        self.expr(&part.expr);
                    }
                }
            }
            ExprKind::Match(matched) => {
                self.expr(&matched.scrutinee);
                for arm in &matched.arms {
                    self.maybe_expr(arm.guard.as_deref());
                    match &arm.body {
                        MatchArmBody::Expr(expr) => self.expr(expr),
                        MatchArmBody::Block(block) => self.block(block),
                    }
                }
            }
            _ => {}
        }
    }
}

fn boolean(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::Paren(inner) => boolean(inner),
        ExprKind::Literal(Literal {
            kind: LiteralKind::Boolean(value),
            ..
        }) => Some(*value),
        _ => None,
    }
}
