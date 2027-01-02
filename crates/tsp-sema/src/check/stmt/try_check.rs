//! `try` statement and `try` expression checking, including dual-parameter
//! `catch (Eff.op(...), resume)` handlers.

use tsp_syntax::ast::{
    BlockStmt, CatchBinding, CatchClause, EffectCatchPattern, Expr, ExprKind, Pattern, PatternKind,
    Statement, StmtKind, TryExpr, TryStmt, TypeReference,
};
use tsp_syntax::visit::{walk_expr, Visitor};

use super::super::{EffectCatchInfo, LocalBinding, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, CallableType, Type, TypeId};
use crate::ty::lower::TypeLowerer;

/// Detects whether an AST fragment contains an `await` expression.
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

        // Uncaught synchronous errors carried by the `try` body. Catch
        // clauses run in source order, so each one sees the errors that the
        // preceding unguarded clauses have not already covered.
        let mut uncaught_errors = remaining_errors.clone();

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

        let mut merged = self.initialized_snapshot();
        let mut normal = self.narrowed_snapshot();
        for catch in catches {
            self.restore_initialized(&before);
            self.narrowed_types = entry.clone();
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            self.push_locals();
            self.try_await_stack.push(false);
            let uncaught_here = if uncaught_errors.is_empty() {
                TypeId::NEVER
            } else {
                self.arena_mut().union(&uncaught_errors)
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
                        self.clear_errors_covered_by_pattern(pattern, &mut uncaught_errors);
                    }
                }
                Some(CatchBinding::Effect(effect)) => {
                    let guarded = catch.guard.is_some();
                    self.check_effect_catch(
                        effect,
                        body,
                        provisional,
                        uncaught_here,
                        try_async,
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
            if is_expression {
                result_types.push(self.check_try_branch_block(&catch.body, expected_tail));
            } else {
                self.check_block(&catch.body);
            }
            try_async |= self.try_await_stack.pop().unwrap_or(false);
            self.pop_locals();
            normal = self.merge_alternatives(&normal, &self.narrowed_snapshot());
            let catch_state = self.initialized_snapshot();
            self.merge_initialized(&merged, &catch_state);
            merged = self.initialized_snapshot();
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

    /// Resolves and binds one `catch (Eff.op(args...), resume)` clause.
    fn check_effect_catch(
        &mut self,
        effect: &EffectCatchPattern,
        try_body: &BlockStmt,
        result_ty: TypeId,
        uncaught: TypeId,
        is_async: bool,
        guarded: bool,
    ) {
        let symbol = self
            .analysis
            .span_refs
            .get(&effect.effect_type.name.span)
            .copied();
        let Some(symbol) = symbol else {
            // Name resolution already reported the unknown type.
            return;
        };
        if !self.world.registry.is_effect(symbol) {
            self.error(
                "E3080",
                "`catch` effect handler target must be an `effect` declaration",
                effect.effect_type.span,
            );
            return;
        }
        let Some(info) = self.world.registry.effect(symbol).cloned() else {
            return;
        };
        // `State.get()` deliberately omits type arguments. Lowering the bare
        // reference normally diagnoses missing arguments, but this spelling is
        // the inference form for effect handlers; seed the parameters with
        // unknowns and resolve them from the `try` body below.
        let lowered = if effect.effect_type.type_args.is_empty() && !info.type_params.is_empty() {
            self.arena_mut()
                .nominal(symbol, vec![TypeId::UNKNOWN; info.type_params.len()])
        } else {
            self.lower_type_reference_here(&effect.effect_type)
        };
        // Instantiate the effect's type parameters. Explicit source arguments
        // win; otherwise infer from the `try` body's effect handles.
        let mut effect_ty = lowered;
        if let Type::Nominal { args, .. } = self.arena().get(lowered).clone() {
            let needs_inference = effect.effect_type.type_args.is_empty()
                && !info.type_params.is_empty()
                && args.contains(&TypeId::UNKNOWN);
            if needs_inference {
                let mut found: Vec<Vec<TypeId>> = Vec::new();
                self.collect_effect_handles(try_body, symbol, info.type_params.len(), &mut found);
                found.sort();
                found.dedup();
                let inferred: Vec<TypeId> = match found.len() {
                    1 => found.remove(0),
                    _ => {
                        self.error(
                            "E3082",
                            format!(
                                "cannot infer type arguments for effect `{}`; write them explicitly",
                                self.analysis.symbols.symbol(symbol).name
                            ),
                            effect.effect_type.span,
                        );
                        vec![TypeId::UNKNOWN; info.type_params.len()]
                    }
                };
                effect_ty = self.arena_mut().nominal(symbol, inferred);
            }
        }
        let args: Vec<TypeId> = match self.arena().get(effect_ty) {
            Type::Nominal { args, .. } => args.clone(),
            _ => Vec::new(),
        };
        let mut visited = std::collections::HashSet::new();
        let Some((owner_symbol, member)) =
            self.lookup_effect_operation(symbol, &args, &effect.operation.name, 0, &mut visited)
        else {
            self.error(
                "E3081",
                format!(
                    "effect `{}` has no operation named `{}`",
                    self.analysis.symbols.symbol(symbol).name,
                    effect.operation.name
                ),
                effect.operation.span,
            );
            return;
        };
        // Record the operation reference so editor tooling can resolve it,
        // including operations inherited from a parent effect.
        if let Some(operation_symbol) = self
            .analysis
            .symbols
            .lookup_member_in_namespace(owner_symbol, &effect.operation.name)
        {
            self.result
                .effect_catch_operations
                .insert(effect.operation.span, operation_symbol);
        };
        let sig_ty = member.ty;
        let callable = match self.arena().get(sig_ty).clone() {
            Type::Callable(callable) => callable,
            _ => CallableType {
                is_constructor: false,
                is_async: false,
                type_params: Vec::new(),
                params: Vec::new(),
                return_type: TypeId::UNKNOWN,
                throws: TypeId::NEVER,
                injects: Vec::new(),
                throws_params: Vec::new(),
                inject_params: Vec::new(),
                with_row_vars: Vec::new(),
            },
        };
        let op_return = callable.return_type;
        let op_params = callable.params.clone();

        for (index, pattern) in effect.args.iter().enumerate() {
            let ty = op_params
                .get(index)
                .map_or(TypeId::UNKNOWN, |param| param.ty);
            self.bind_pattern(pattern, ty);
        }
        if effect.args.len() > op_params.len() {
            self.error(
                "E3083",
                format!(
                    "effect operation `{}` takes {} argument(s), but the handler pattern binds {}",
                    effect.operation.name,
                    op_params.len(),
                    effect.args.len()
                ),
                effect.span,
            );
        }

        // `ctx` is one-shot and non-escaping. Its type is the compiler-managed
        // `std::CatchContext<ResumeValue, Result, ThrowError, ResumeError>`
        // interface, instantiated from the operation signature and the
        // enclosing `try` group.
        if is_async && !self.await_allowed() {
            self.error(
                "E3075",
                "an asynchronous `try`/`catch` effect handler is only allowed in an `async` context",
                effect.span,
            );
        }
        let resume_return = if is_async {
            match self.well_known().promise {
                Some(promise) => self.arena_mut().nominal(promise, vec![result_ty, uncaught]),
                None => result_ty,
            }
        } else {
            result_ty
        };
        let operation_throws = callable.throws;
        let resume_error = if is_async { TypeId::NEVER } else { uncaught };
        let resume_type = match self.well_known().catch_context {
            Some(catch_context) => self.arena_mut().nominal(
                catch_context,
                vec![op_return, resume_return, operation_throws, resume_error],
            ),
            None => self.arena_mut().intern(Type::Callable(CallableType {
                is_constructor: false,
                is_async,
                type_params: Vec::new(),
                params: vec![CallableParam {
                    name: "value".to_string(),
                    ty: op_return,
                    is_optional: false,
                    is_rest: false,
                }],
                return_type: resume_return,
                throws: resume_error,
                injects: Vec::new(),
                throws_params: Vec::new(),
                inject_params: Vec::new(),
                with_row_vars: Vec::new(),
            })),
        };
        let resume_symbol = self.analysis.span_refs.get(&effect.resume.span).copied();
        self.record_binding(resume_symbol, resume_type);
        self.bind_local(
            &effect.resume.name,
            LocalBinding {
                symbol: resume_symbol,
                ty: resume_type,
                mutable: false,
                initialized: true,
            },
        );
        self.result.effect_catches.insert(
            effect.span,
            EffectCatchInfo {
                effect_symbol: symbol,
                effect_type: effect_ty,
                operation: effect.operation.name.clone(),
                guarded,
                operation_return: op_return,
                operation_throws,
                resume_error,
                is_async,
                resume_type,
            },
        );
    }

    /// Looks up an operation on `effect` (or one of its `extends` ancestors),
    /// instantiating the signature through each generic inheritance edge.
    fn lookup_effect_operation(
        &mut self,
        effect: SymbolId,
        args: &[TypeId],
        operation: &str,
        depth: usize,
        visited: &mut std::collections::HashSet<(SymbolId, Vec<TypeId>)>,
    ) -> Option<(SymbolId, crate::ty::nominal::MemberSig)> {
        if depth > 32 || !visited.insert((effect, args.to_vec())) {
            return None;
        }
        let info = self.world.registry.effect(effect)?.clone();
        let subst = self.nominal_subst(effect, args);
        if let Some(member) = info.members.get(operation).cloned() {
            let mut member = member;
            member.ty = self.substitute_type(member.ty, &subst);
            return Some((effect, member));
        }
        let parents: Vec<TypeId> = info
            .extends
            .iter()
            .map(|parent| self.substitute_type(*parent, &subst))
            .collect();
        for parent in parents {
            if let Type::Nominal { symbol, args } = self.arena().get(parent).clone() {
                if let Some(found) =
                    self.lookup_effect_operation(symbol, &args, operation, depth + 1, visited)
                {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Collects explicit type-argument instantiations of effect handles that
    /// are declared inside the `try` body, used to infer `State.get()`-style
    /// handlers.
    fn collect_effect_handles(
        &mut self,
        block: &BlockStmt,
        symbol: SymbolId,
        arity: usize,
        out: &mut Vec<Vec<TypeId>>,
    ) {
        for statement in &block.statements {
            self.collect_effect_handles_in_statement(statement, symbol, arity, out);
        }
        // The try body normally references an `@Inject` handle declared in an
        // enclosing block. Inspect those references as well as declarations
        // nested in the body; the handle's recorded binding type supplies the
        // instantiation used for inference.
        struct References<'a> {
            analysis: &'a crate::NameAnalysis,
            world: &'a crate::ty::TypeWorld,
            result: &'a super::super::TypeCheckResult,
            module: crate::ModuleId,
            symbol: SymbolId,
            arity: usize,
            out: &'a mut Vec<Vec<TypeId>>,
        }
        impl<'a> Visitor<'a> for References<'_> {
            fn visit_expr(&mut self, expr: &'a Expr) {
                let ExprKind::Ident(_) = &expr.kind else {
                    tsp_syntax::visit::walk_expr(self, expr);
                    return;
                };
                let Some(bound) = self
                    .analysis
                    .value_refs
                    .get(&(self.module, expr.id))
                    .copied()
                else {
                    return;
                };
                let ty = self
                    .result
                    .binding_types
                    .get(&bound)
                    .or_else(|| self.world.value_types.get(&bound))
                    .copied();
                let Some(ty) = ty else {
                    return;
                };
                if let Type::Nominal { symbol, args } = self.world.arena.get(ty) {
                    if *symbol == self.symbol
                        && args.len() == self.arity
                        && !args.contains(&TypeId::UNKNOWN)
                    {
                        self.out.push(args.clone());
                    }
                }
            }
        }
        let mut references = References {
            analysis: self.analysis,
            world: self.world,
            result: &self.result,
            module: self.module,
            symbol,
            arity,
            out,
        };
        references.visit_block(block);
    }

    fn collect_effect_handles_in_statement(
        &mut self,
        statement: &Statement,
        symbol: SymbolId,
        arity: usize,
        out: &mut Vec<Vec<TypeId>>,
    ) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                if let Some(ty) = &variable.ty {
                    let lowered = self.lower_type(ty);
                    if let Type::Nominal { args, .. } = self.arena().get(lowered).clone() {
                        if self.world.registry.is_effect(symbol)
                            && matches!(self.arena().get(lowered), Type::Nominal { symbol: s, .. } if *s == symbol)
                            && args.len() == arity
                            && !args.contains(&TypeId::UNKNOWN)
                        {
                            out.push(args);
                        }
                    }
                }
            }
            StmtKind::Block(inner) => self.collect_effect_handles(inner, symbol, arity, out),
            StmtKind::If(item) => {
                self.collect_effect_handles_in_statement(&item.then_branch, symbol, arity, out);
                if let Some(branch) = &item.else_branch {
                    self.collect_effect_handles_in_statement(branch, symbol, arity, out);
                }
            }
            StmtKind::While(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::DoWhile(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::For(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::ForIn(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::ForOf(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::Try(item) => {
                self.collect_effect_handles(&item.body, symbol, arity, out);
                for catch in &item.catches {
                    self.collect_effect_handles(&catch.body, symbol, arity, out);
                }
                if let Some(finally) = &item.finally {
                    self.collect_effect_handles(finally, symbol, arity, out);
                }
            }
            _ => {}
        }
    }

    pub(super) fn check_throw_statement(&mut self, throw_stmt: &tsp_syntax::ast::ThrowStmt) {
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

    fn clear_errors_covered_by_pattern(&self, pattern: &Pattern, remaining: &mut Vec<TypeId>) {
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
