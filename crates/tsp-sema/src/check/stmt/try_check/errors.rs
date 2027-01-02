//! Error-type collection for `try` groups: escaping throws, pattern coverage,
//! and `throw` statement checking.

use tsp_syntax::ast::{
    BlockStmt, CatchBinding, CatchClause, Expr, ExprKind, Pattern, PatternKind, Statement, StmtKind,
};

use super::super::TypeChecker;
use crate::ty::arena::TypeId;

impl<'a> TypeChecker<'a> {
    pub(crate) fn check_throw_statement(&mut self, throw_stmt: &tsp_syntax::ast::ThrowStmt) {
        let expected = self.catch_error_type();
        let _ = self.check_expr(&throw_stmt.value, Some(expected));
    }

    pub(super) fn collect_block_errors(&self, block: &BlockStmt, out: &mut Vec<TypeId>) {
        for statement in &block.statements {
            self.collect_statement_errors(statement, out);
        }
    }

    fn collect_statement_errors(&self, statement: &Statement, out: &mut Vec<TypeId>) {
        match &statement.kind {
            StmtKind::Block(block) => self.collect_block_errors(block, out),
            StmtKind::Throw(throw_stmt) => {
                if let Some(ty) = self
                    .result
                    .expr_types
                    .get(&(self.module, throw_stmt.value.id))
                {
                    if !matches!(*ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER) {
                        out.push(*ty);
                    }
                }
            }
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.collect_expr_errors(default, out);
                }
            }
            StmtKind::If(if_stmt) => {
                self.collect_expr_errors(&if_stmt.condition, out);
                self.collect_statement_errors(&if_stmt.then_branch, out);
                if let Some(branch) = &if_stmt.else_branch {
                    self.collect_statement_errors(branch, out);
                }
            }
            StmtKind::While(stmt) => {
                self.collect_expr_errors(&stmt.condition, out);
                self.collect_statement_errors(&stmt.body, out);
            }
            StmtKind::DoWhile(stmt) => {
                self.collect_statement_errors(&stmt.body, out);
                self.collect_expr_errors(&stmt.condition, out);
            }
            StmtKind::For(stmt) => {
                if let Some(condition) = &stmt.condition {
                    self.collect_expr_errors(condition, out);
                }
                self.collect_statement_errors(&stmt.body, out);
            }
            StmtKind::ForIn(stmt) => {
                self.collect_expr_errors(&stmt.iterable, out);
                self.collect_statement_errors(&stmt.body, out);
            }
            StmtKind::ForOf(stmt) => {
                self.collect_expr_errors(&stmt.iterable, out);
                self.collect_statement_errors(&stmt.body, out);
            }
            StmtKind::Return(value) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &value.value {
                    self.collect_expr_errors(expr, out);
                }
            }
            StmtKind::Try(try_stmt) => {
                self.collect_try_errors(
                    &try_stmt.body,
                    &try_stmt.catches,
                    try_stmt.finally.as_ref(),
                    out,
                );
            }
            StmtKind::Expr { expr, .. } => self.collect_expr_errors(expr, out),
            _ => {}
        }
    }

    fn collect_expr_errors(&self, expr: &Expr, out: &mut Vec<TypeId>) {
        if let ExprKind::Call { .. } = &expr.kind {
            if let Some(throws) = self.result.call_throws.get(&(self.module, expr.id)) {
                if !matches!(*throws, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER) {
                    out.push(*throws);
                }
            }
        }
        match &expr.kind {
            ExprKind::Paren(inner) | ExprKind::Unary { operand: inner, .. } => {
                self.collect_expr_errors(inner, out)
            }
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.collect_expr_errors(&element.expr, out);
                }
            }
            ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
                self.collect_expr_errors(left, out);
                self.collect_expr_errors(right, out);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.collect_expr_errors(condition, out);
                self.collect_expr_errors(then_branch, out);
                self.collect_expr_errors(else_branch, out);
            }
            ExprKind::Await(inner) => {
                self.collect_expr_errors(inner, out);
                if let Some(ty) = self.result.expr_types.get(&(self.module, inner.id)) {
                    out.extend(crate::flow::promise_rejections(&self.world.arena, *ty));
                }
            }
            ExprKind::Call { callee, args, .. } => {
                self.collect_expr_errors(callee, out);
                for arg in args {
                    self.collect_expr_errors(&arg.expr, out);
                }
            }
            ExprKind::Member { object, .. } => self.collect_expr_errors(object, out),
            ExprKind::Index { object, index, .. } => {
                self.collect_expr_errors(object, out);
                self.collect_expr_errors(index, out);
            }
            ExprKind::Try(try_expr) => {
                self.collect_try_errors(
                    &try_expr.body,
                    &try_expr.catches,
                    try_expr.finally.as_ref(),
                    out,
                );
            }
            _ => {}
        }
    }

    /// Collects the errors that may escape a `try` group: the body's errors
    /// minus those covered by an unguarded catch pattern, plus any errors
    /// raised by guards, handler bodies, and `finally`.
    fn collect_try_errors(
        &self,
        body: &BlockStmt,
        catches: &[CatchClause],
        finally: Option<&BlockStmt>,
        out: &mut Vec<TypeId>,
    ) {
        let mut remaining = Vec::new();
        self.collect_block_errors(body, &mut remaining);
        remaining.sort_unstable();
        remaining.dedup();
        for catch in catches {
            if let Some(guard) = &catch.guard {
                self.collect_expr_errors(guard, out);
            }
            self.collect_block_errors(&catch.body, out);
            if catch.guard.is_none() {
                match &catch.binding {
                    // Effect handlers cover every error that reaches them.
                    Some(CatchBinding::Effect(_)) => remaining.clear(),
                    Some(CatchBinding::Pattern(pattern)) => {
                        self.clear_errors_covered_by_pattern(pattern, &mut remaining);
                    }
                    None => remaining.clear(),
                }
            }
        }
        out.extend(remaining);
        if let Some(finally) = finally {
            self.collect_block_errors(finally, out);
        }
    }

    pub(super) fn clear_errors_covered_by_pattern(
        &self,
        pattern: &Pattern,
        remaining: &mut Vec<TypeId>,
    ) {
        let mut catches_all = false;
        let mut covered = Vec::new();
        self.collect_pattern_coverage(pattern, &mut catches_all, &mut covered, 0);
        if catches_all {
            remaining.clear();
            return;
        }
        for ty in covered {
            if matches!(ty, TypeId::ERROR | TypeId::UNKNOWN) {
                continue;
            }
            remaining.retain(|member| !self.is_assignable(*member, ty));
        }
    }

    fn collect_pattern_coverage(
        &self,
        pattern: &Pattern,
        catches_all: &mut bool,
        covered: &mut Vec<TypeId>,
        depth: u32,
    ) {
        if depth > 32 || *catches_all {
            return;
        }
        match &pattern.kind {
            PatternKind::Ident { .. } | PatternKind::Wildcard => *catches_all = true,
            PatternKind::Type { name, .. } => {
                if let Some(ty) = self
                    .symbol_at(name.span)
                    .and_then(|symbol| self.result.binding_types.get(&symbol).copied())
                {
                    covered.push(ty);
                }
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.collect_pattern_coverage(alternative, catches_all, covered, depth + 1);
                }
            }
            PatternKind::Literal(_) | PatternKind::FloatConstant(_) | PatternKind::Enum { .. } => {}
            PatternKind::Array { .. } => {}
        }
    }

    pub(super) fn catch_error_type(&mut self) -> TypeId {
        match self.well_known().error {
            Some(symbol) => self.arena_mut().nominal(symbol, Vec::new()),
            None => TypeId::UNKNOWN,
        }
    }
}
