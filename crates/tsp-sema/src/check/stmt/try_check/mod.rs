//! `try` statement and `try` expression checking, including dual-parameter
//! `catch (Eff.op(...), resume)` handlers.
//!
//! The shared driver lives here; `effect_catch` resolves and binds
//! `catch (Eff.op(...), resume)` clauses and `errors` collects the error types
//! escaping a `try` group.

use tsp_syntax::ast::{
    BlockStmt, CatchBinding, CatchClause, Expr, ExprKind, Statement, StmtKind, TryExpr, TryStmt,
    TypeReference,
};
use tsp_syntax::visit::{walk_expr, Visitor};

use std::collections::HashMap;

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::TypeId;
use crate::ty::lower::TypeLowerer;

mod effect_catch;
mod errors;

struct AwaitFinder {
    found: bool,
}

impl<'a> Visitor<'a> for AwaitFinder {
    fn visit_expr(&mut self, node: &'a Expr) {
        if self.found {
            return;
        }
        if matches!(node.kind, ExprKind::Await(_)) {
            self.found = true;
            return;
        }
        walk_expr(self, node);
    }
}

fn block_contains_await(block: &BlockStmt) -> bool {
    let mut finder = AwaitFinder { found: false };
    finder.visit_block(block);
    finder.found
}

fn expr_contains_await(expr: &Expr) -> bool {
    let mut finder = AwaitFinder { found: false };
    finder.visit_expr(expr);
    finder.found
}

/// Fixed inputs of one `catch` clause pass of [`TypeChecker::check_try_parts`].
#[derive(Clone, Copy)]
struct CatchPass<'a> {
    body: &'a BlockStmt,
    catches: &'a [CatchClause],
    /// `TryResultType` observed by `ctx.resume(...)` inside effect handlers.
    result_ty: TypeId,
    is_expression: bool,
    expected_tail: Option<TypeId>,
    /// Flow/initialization state captured before the protected body ran.
    before: &'a HashMap<SymbolId, bool>,
    entry: &'a HashMap<SymbolId, TypeId>,
}

impl<'a> TypeChecker<'a> {
    pub(super) fn check_try_statement(&mut self, try_stmt: &TryStmt) {
        self.check_try_parts(
            &try_stmt.body,
            &try_stmt.catches,
            try_stmt.finally.as_ref(),
            None,
            false,
        );
    }

    pub(crate) fn check_try_expression(
        &mut self,
        try_expr: &TryExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        self.check_try_parts(
            &try_expr.body,
            &try_expr.catches,
            try_expr.finally.as_ref(),
            expected,
            true,
        )
    }

    /// Shared checking for `TryStatement` and `TryExpression`.
    ///
    /// In expression position the `try` block and every `catch` block yield
    /// their tail expression (`MatchArmBody` convention); the result is the
    /// union of those tails with `never` branches excluded. `finally` never
    /// contributes a value. In statement position the result is `void`.
    fn check_try_parts(
        &mut self,
        body: &BlockStmt,
        catches: &[CatchClause],
        finally: Option<&BlockStmt>,
        expected_tail: Option<TypeId>,
        is_expression: bool,
    ) -> TypeId {
        let before = self.initialized_snapshot();
        let entry = self.narrowed_snapshot();
        let outer_writes = std::mem::take(&mut self.narrowing_mutations);

        // A `try` group is asynchronous when its body, any guard, or any
        // handler body contains `await`. The flag is precomputed because the
        // `resume` signature of an effect handler depends on it.
        let mut try_async = block_contains_await(body);
        for catch in catches {
            if catch.guard.as_ref().is_some_and(expr_contains_await)
                || block_contains_await(&catch.body)
            {
                try_async = true;
            }
        }
        self.try_await_stack.push(false);

        let mut result_types: Vec<TypeId> = Vec::new();
        if is_expression {
            result_types.push(self.check_try_branch_block(body, expected_tail));
        } else {
            self.check_block(body);
        }
        let body_await = self.try_await_stack.pop().unwrap_or(false);
        try_async |= body_await;

        let mut remaining_errors = Vec::new();
        self.collect_block_errors(body, &mut remaining_errors);
        remaining_errors.sort_unstable();
        remaining_errors.dedup();

        // Provisional `TryResultType` observed by `resume` inside handlers.
        // Handlers checked later may widen the final union further.
        let provisional =
            result_types
                .first()
                .copied()
                .or(expected_tail)
                .unwrap_or(if is_expression {
                    TypeId::UNKNOWN
                } else {
                    TypeId::VOID
                });

        // Snapshot the state before the first catch pass. When an effect
        // handler's `resume` result widens the union, the catch pass runs
        // again against the widened type; restoring this snapshot keeps the
        // discarded pass from duplicating diagnostics or flow state.
        let catch_pass_diagnostics = self.result.diagnostics.len();
        let catch_pass_initialized = self.initialized_snapshot();
        let catch_pass_narrowed = self.narrowed_snapshot();
        let catch_pass_mutations = self.narrowing_mutations.clone();

        // Uncaught synchronous errors carried by the `try` body. Catch
        // clauses run in source order, so each one sees the errors that the
        // preceding unguarded clauses have not already covered.
        let has_effect_catch = catches
            .iter()
            .any(|catch| matches!(catch.binding, Some(CatchBinding::Effect(_))));

        // An effect handler observes the enclosing `try` result as the
        // `CatchContext` result type, which is only provisional during the
        // first catch pass: later clauses may widen the union further. Once
        // every branch is known, re-check the clauses against the final union
        // so `ctx.resume(...)` reflects it, restarting from the pre-catch
        // snapshot each round so discarded rounds leave no duplicate
        // diagnostics or flow state behind.
        let mut uncaught_errors = remaining_errors.clone();
        let mut result_ty = provisional;
        let mut merged;
        let mut normal;
        let mut rounds = 0;
        loop {
            let pass = CatchPass {
                body,
                catches,
                result_ty,
                is_expression,
                expected_tail,
                before: &before,
                entry: &entry,
            };
            let (next_merged, next_normal) = self.check_catch_clauses(
                &pass,
                &mut uncaught_errors,
                &mut result_types,
                &mut try_async,
            );
            merged = next_merged;
            normal = next_normal;

            if !is_expression || !has_effect_catch || rounds >= 4 {
                break;
            }
            let final_ty = self.expression_result_type(&result_types);
            if final_ty == result_ty
                || matches!(final_ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            {
                break;
            }
            rounds += 1;
            self.result.diagnostics.truncate(catch_pass_diagnostics);
            self.restore_initialized(&catch_pass_initialized);
            self.narrowed_types = catch_pass_narrowed.clone();
            self.narrowing_mutations = catch_pass_mutations.clone();
            uncaught_errors = remaining_errors.clone();
            result_types.truncate(1);
            result_ty = final_ty;
        }
        self.restore_initialized(&merged);
        if let Some(finally) = finally {
            self.restore_initialized(&before);
            self.narrowed_types = entry;
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            let prior = std::mem::take(&mut self.narrowing_mutations);
            self.check_block(finally);
            normal.retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            normal = self.merge_guaranteed(&normal, &self.narrowed_snapshot());
            self.narrowing_mutations.extend(prior);
            let mut initialized = self.initialized_snapshot();
            for (symbol, value) in merged {
                if value {
                    initialized.insert(symbol, true);
                }
            }
            self.restore_initialized(&initialized);
        }
        self.narrowed_types = normal;
        self.narrowing_mutations.extend(outer_writes);

        if !is_expression {
            return TypeId::VOID;
        }
        self.expression_result_type(&result_types)
    }

    /// Union of the non-`never` branch values of an expression `try`.
    fn expression_result_type(&mut self, result_types: &[TypeId]) -> TypeId {
        let value_types: Vec<TypeId> = result_types
            .iter()
            .copied()
            .filter(|ty| *ty != TypeId::NEVER)
            .collect();
        if value_types.is_empty() {
            if result_types.is_empty() {
                TypeId::VOID
            } else {
                TypeId::NEVER
            }
        } else {
            self.arena_mut().union(&value_types)
        }
    }

    /// Checks every `catch` clause once against `pass.result_ty`, returning
    /// the merged initialized state and narrowed flow map of the clause
    /// alternatives.
    fn check_catch_clauses(
        &mut self,
        pass: &CatchPass<'_>,
        uncaught_errors: &mut Vec<TypeId>,
        result_types: &mut Vec<TypeId>,
        try_async: &mut bool,
    ) -> (HashMap<SymbolId, bool>, HashMap<SymbolId, TypeId>) {
        let mut merged = self.initialized_snapshot();
        let mut normal = self.narrowed_snapshot();
        for catch in pass.catches {
            self.restore_initialized(pass.before);
            self.narrowed_types = pass.entry.clone();
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            self.push_locals();
            self.try_await_stack.push(false);
            let uncaught_here = if uncaught_errors.is_empty() {
                TypeId::NEVER
            } else {
                self.arena_mut().union(uncaught_errors)
            };
            match &catch.binding {
                Some(CatchBinding::Pattern(pattern)) => {
                    let error_ty = if uncaught_errors.is_empty() {
                        self.catch_error_type()
                    } else {
                        uncaught_here
                    };
                    self.bind_pattern(pattern, error_ty);
                    if catch.guard.is_none() {
                        self.clear_errors_covered_by_pattern(pattern, uncaught_errors);
                    }
                }
                Some(CatchBinding::Effect(effect)) => {
                    let guarded = catch.guard.is_some();
                    self.check_effect_catch(
                        effect,
                        pass.body,
                        pass.result_ty,
                        uncaught_here,
                        *try_async,
                        guarded,
                    );
                    if !guarded {
                        uncaught_errors.clear();
                    }
                }
                None => {
                    if catch.guard.is_none() {
                        uncaught_errors.clear();
                    }
                }
            }
            if let Some(guard) = &catch.guard {
                let (yes, _) = self.check_condition(guard);
                self.apply_narrowed(&yes);
            }
            if pass.is_expression {
                result_types.push(self.check_try_branch_block(&catch.body, pass.expected_tail));
            } else {
                self.check_block(&catch.body);
            }
            *try_async |= self.try_await_stack.pop().unwrap_or(false);
            self.pop_locals();
            normal = self.merge_alternatives(&normal, &self.narrowed_snapshot());
            let catch_state = self.initialized_snapshot();
            self.merge_initialized(&merged, &catch_state);
            merged = self.initialized_snapshot();
        }
        (merged, normal)
    }

    /// Checks a `try` or `catch` block in expression position and returns its
    /// exact value contribution:
    /// - A trailing expression without semicolon yields its expression type.
    /// - A trailing nested `try`, block, or `if`/`else` yields the union of its
    ///   branch values.
    /// - Any diverging branch (`return`, `throw`, `break`, `continue`, or a
    ///   `never`-typed expression statement) yields `TypeId::NEVER`.
    /// - Any branch that falls through without a tail value (for example
    ///   `const _ = ctx.resume(true)` or `{}`) yields `TypeId::VOID`.
    fn check_try_branch_block(
        &mut self,
        block: &BlockStmt,
        expected_tail: Option<TypeId>,
    ) -> TypeId {
        self.push_locals();
        let Some((last, rest)) = block.statements.split_last() else {
            self.pop_locals();
            return TypeId::VOID;
        };
        let mut earlier_diverged = false;
        for statement in rest {
            self.check_statement(statement);
            if self.statement_diverges(statement) {
                earlier_diverged = true;
            }
        }
        let value = self.check_try_branch_statement(last, expected_tail);
        self.pop_locals();
        if earlier_diverged {
            TypeId::NEVER
        } else {
            value
        }
    }

    fn check_try_branch_statement(
        &mut self,
        statement: &Statement,
        expected_tail: Option<TypeId>,
    ) -> TypeId {
        match &statement.kind {
            StmtKind::Expr {
                expr,
                has_semicolon: false,
            } => self.check_expr(expr, expected_tail),
            StmtKind::Block(inner) => self.check_try_branch_block(inner, expected_tail),
            StmtKind::Try(inner) => self.check_try_parts(
                &inner.body,
                &inner.catches,
                inner.finally.as_ref(),
                expected_tail,
                true,
            ),
            StmtKind::If(if_stmt) => {
                let (yes, no) = self.check_condition(&if_stmt.condition);
                let before = self.initialized_snapshot();
                let entry = self.narrowed_snapshot();
                let outer_writes = std::mem::take(&mut self.narrowing_mutations);

                self.apply_narrowed(&yes);
                let then_ty = self.check_try_branch_statement(&if_stmt.then_branch, expected_tail);
                let then_terminates =
                    then_ty == TypeId::NEVER || self.statement_diverges(&if_stmt.then_branch);
                let then_narrowed = self.narrowed_snapshot();
                let then_init = self.initialized_snapshot();
                let then_writes = std::mem::take(&mut self.narrowing_mutations);

                let mut branch_types = vec![then_ty];
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.restore_initialized(&before);
                    self.narrowed_types = entry;
                    self.apply_narrowed(&no);
                    let else_ty = self.check_try_branch_statement(else_branch, expected_tail);
                    let else_terminates =
                        else_ty == TypeId::NEVER || self.statement_diverges(else_branch);
                    let else_narrowed = self.narrowed_snapshot();
                    let else_init = self.initialized_snapshot();
                    let else_writes = std::mem::take(&mut self.narrowing_mutations);
                    branch_types.push(else_ty);
                    self.narrowing_mutations = outer_writes;
                    self.narrowing_mutations.extend(then_writes);
                    self.narrowing_mutations.extend(else_writes);
                    match (then_terminates, else_terminates) {
                        (true, true) => {
                            self.restore_initialized(&before);
                            self.narrowed_types = then_narrowed;
                        }
                        (true, false) => {
                            self.restore_initialized(&else_init);
                            self.narrowed_types = else_narrowed;
                        }
                        (false, true) => {
                            self.restore_initialized(&then_init);
                            self.narrowed_types = then_narrowed;
                        }
                        (false, false) => {
                            self.merge_initialized(&then_init, &else_init);
                            self.narrowed_types =
                                self.merge_alternatives(&then_narrowed, &else_narrowed);
                        }
                    }
                } else {
                    branch_types.push(TypeId::VOID);
                    self.restore_initialized(&before);
                    self.narrowed_types = entry;
                    if then_terminates {
                        self.apply_narrowed(&no);
                    } else {
                        self.narrowed_types
                            .retain(|symbol, _| !then_writes.contains(symbol));
                    }
                    self.narrowing_mutations = outer_writes;
                    self.narrowing_mutations.extend(then_writes);
                }

                let non_never: Vec<TypeId> = branch_types
                    .iter()
                    .copied()
                    .filter(|ty| *ty != TypeId::NEVER)
                    .collect();
                if non_never.is_empty() {
                    TypeId::NEVER
                } else {
                    self.arena_mut().union(&non_never)
                }
            }
            _ => {
                self.check_statement(statement);
                if self.statement_diverges(statement) {
                    TypeId::NEVER
                } else {
                    TypeId::VOID
                }
            }
        }
    }

    fn statement_diverges(&self, statement: &Statement) -> bool {
        if crate::check::narrowing::terminates(statement) {
            return true;
        }
        matches!(
            &statement.kind,
            StmtKind::Expr { expr, .. }
                if self.result.expr_types.get(&(self.module, expr.id)) == Some(&TypeId::NEVER)
        )
    }

    fn lower_type_reference_here(&mut self, reference: &TypeReference) -> TypeId {
        let env = self.current_env_cloned();
        TypeLowerer::new(self.analysis, self.world).lower_type_reference(reference, &env)
    }
}
