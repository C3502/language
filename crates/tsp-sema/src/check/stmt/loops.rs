//! Condition, loop, `return`, and `try` statement checking.

use tsp_syntax::ast::{
    BlockStmt, Expr, ExprKind, ForInStmt, ForOfStmt, ForStmt, ForTarget, IfStmt, ReturnStmt,
    ReturnValue, Statement, StmtKind, ThrowStmt, TryStmt, VariableKind,
};

use super::super::TypeChecker;
use super::is_lvalue_shaped;
use crate::ty::arena::{Type, TypeId};

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Conditions and loops
    // ------------------------------------------------------------------

    /// Checks that a condition expression is `Boolean` and returns its path facts.
    pub(crate) fn check_condition(
        &mut self,
        condition: &Expr,
    ) -> (
        crate::check::narrowing::Facts,
        crate::check::narrowing::Facts,
    ) {
        self.check_boolean_path(condition, false)
    }

    fn check_boolean_path(
        &mut self,
        condition: &Expr,
        logical_operand: bool,
    ) -> (
        crate::check::narrowing::Facts,
        crate::check::narrowing::Facts,
    ) {
        use tsp_syntax::ast::{BinaryOp, UnaryOp};
        match &condition.kind {
            ExprKind::Paren(inner) => {
                let facts = self.check_boolean_path(inner, logical_operand);
                let boolean = self.boolean_type();
                self.record_expr(condition, boolean);
                return facts;
            }
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => {
                let (yes, no) = self.check_boolean_path(operand, logical_operand);
                let boolean = self.boolean_type();
                self.record_expr(condition, boolean);
                return (no, yes);
            }
            ExprKind::Binary {
                op: op @ (BinaryOp::LogicalAnd | BinaryOp::LogicalOr),
                left,
                right,
            } => {
                let facts = self.check_short_circuit(*op, left, right);
                let boolean = self.boolean_type();
                self.record_expr(condition, boolean);
                return facts;
            }
            _ => {}
        }
        let ty = self.synth_expr(condition);
        if matches!(ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER) {
            return Default::default();
        }
        let boolean = self.boolean_type();
        if !self.is_assignable(ty, boolean) {
            let found = self.display(ty);
            let (code, message) = if logical_operand {
                (
                    "E3025",
                    format!("logical operator requires `Boolean` operands, found `{found}`"),
                )
            } else {
                (
                    "E3060",
                    format!("condition must be `Boolean`, found `{found}`"),
                )
            };
            self.error(code, message, condition.span);
        }
        self.condition_facts(condition)
    }

    pub(crate) fn check_short_circuit(
        &mut self,
        op: tsp_syntax::ast::BinaryOp,
        left: &Expr,
        right: &Expr,
    ) -> (
        crate::check::narrowing::Facts,
        crate::check::narrowing::Facts,
    ) {
        use tsp_syntax::ast::BinaryOp;
        let (a_then, a_else) = self.check_boolean_path(left, true);
        let (mut path, skipped) = if op == BinaryOp::LogicalAnd {
            (a_then, a_else)
        } else {
            (a_else, a_then)
        };
        let before = self.narrowed_snapshot();
        let initialized = self.initialized_snapshot();
        let outer_writes = std::mem::take(&mut self.narrowing_mutations);
        self.apply_narrowed(&path);
        let (b_then, b_else) = self.check_boolean_path(right, true);
        let writes = std::mem::replace(&mut self.narrowing_mutations, outer_writes);
        self.restore_initialized(&initialized);
        self.restore_narrowed(&before);
        for symbol in writes {
            path.remove(&symbol);
            self.clear_narrowed(symbol);
        }
        let right_true = self.merge_guaranteed(&path, &b_then);
        let right_false = self.merge_guaranteed(&path, &b_else);
        if op == BinaryOp::LogicalAnd {
            (right_true, self.merge_alternatives(&skipped, &right_false))
        } else {
            (self.merge_alternatives(&skipped, &right_true), right_false)
        }
    }

    pub(super) fn check_if_statement(&mut self, if_stmt: &IfStmt) {
        use crate::check::narrowing::terminates;
        let (then_facts, else_facts) = self.check_condition(&if_stmt.condition);
        let before = self.initialized_snapshot();
        let narrow_before = self.narrowed_snapshot();
        self.apply_narrowed(&then_facts);
        self.check_scoped_statement(&if_stmt.then_branch);
        let then_state = self.initialized_snapshot();
        let then_narrow = self.narrowed_snapshot();
        self.restore_initialized(&before);
        self.restore_narrowed(&narrow_before);
        self.apply_narrowed(&else_facts);
        if let Some(branch) = &if_stmt.else_branch {
            self.check_scoped_statement(branch);
        }
        let else_terminates = if_stmt
            .else_branch
            .as_ref()
            .is_some_and(|branch| terminates(branch));
        match (terminates(&if_stmt.then_branch), else_terminates) {
            (false, true) => {
                self.restore_initialized(&then_state);
                self.restore_narrowed(&then_narrow);
            }
            (true, false) => {}
            _ => {
                self.merge_initialized(&then_state, &self.initialized_snapshot());
                self.narrowed_types =
                    self.merge_alternatives(&then_narrow, &self.narrowed_snapshot());
            }
        }
    }

    pub(super) fn check_pretest_loop(
        &mut self,
        body: &tsp_syntax::ast::Statement,
        label: Option<&tsp_syntax::ast::Ident>,
        condition: Option<&Expr>,
        update: Option<&Expr>,
    ) {
        let effects = self.invalidate_loop_entry(body, label, condition, update);
        let (yes, no) = condition
            .map(|expr| self.check_condition(expr))
            .unwrap_or_default();
        let before = self.initialized_snapshot();
        let head = self.narrowed_snapshot();
        self.apply_narrowed(&yes);
        self.check_scoped_statement(body);
        if let Some(update) = update {
            // Continue edges can bypass narrowing established inside the body.
            self.restore_narrowed(&head);
            self.apply_narrowed(&yes);
            for symbol in &effects.body_writes {
                self.clear_narrowed(*symbol);
            }
            self.synth_expr(update);
        }
        self.restore_initialized(&before);
        self.restore_narrowed(&head);
        if !effects.has_break {
            self.apply_narrowed(&no);
        }
    }

    pub(super) fn check_do_while_statement(&mut self, stmt: &tsp_syntax::ast::DoWhileStmt) {
        let effects = self.invalidate_loop_entry(
            &stmt.body,
            stmt.label.as_ref(),
            Some(&stmt.condition),
            None,
        );
        let before = self.initialized_snapshot();
        let head = self.narrowed_snapshot();
        self.check_scoped_statement(&stmt.body);
        self.restore_narrowed(&head);
        self.restore_initialized(&before);
        let (_, no) = self.check_condition(&stmt.condition);
        if !effects.has_break {
            self.apply_narrowed(&no);
        }
    }

    pub(super) fn check_for_statement(&mut self, for_stmt: &ForStmt) {
        self.push_locals();
        if let Some(init) = &for_stmt.init {
            self.check_for_target(init);
        }
        self.check_pretest_loop(
            &for_stmt.body,
            for_stmt.label.as_ref(),
            for_stmt.condition.as_deref(),
            for_stmt.update.as_deref(),
        );
        self.pop_locals();
    }

    pub(super) fn check_for_in_statement(&mut self, for_in: &ForInStmt) {
        self.synth_expr(&for_in.iterable);
        let key_ty = self.string_type();
        self.push_locals();
        self.bind_loop_target(&for_in.target, key_ty, for_in.span);
        self.invalidate_loop_entry(&for_in.body, for_in.label.as_ref(), None, None);
        let head = self.narrowed_snapshot();
        let before_body = self.initialized_snapshot();
        self.check_scoped_statement(&for_in.body);
        self.restore_narrowed(&head);
        self.restore_initialized(&before_body);
        self.pop_locals();
    }

    pub(super) fn check_for_of_statement(&mut self, for_of: &ForOfStmt) {
        if for_of.is_await {
            if self.in_trailing_closure {
                self.error(
                    "E3042",
                    "`for await` is not allowed directly inside a trailing closure",
                    for_of.span,
                );
            } else if !self.await_allowed() {
                self.error(
                    "E3075",
                    "`for await` is only allowed in an async function or at module top level",
                    for_of.span,
                );
            }
        }
        let iterable_ty = self.synth_expr(&for_of.iterable);
        let element_ty = self.for_of_element_type(iterable_ty, for_of.is_await, for_of.span);
        self.push_locals();
        self.bind_loop_target(&for_of.target, element_ty, for_of.span);
        self.invalidate_loop_entry(&for_of.body, for_of.label.as_ref(), None, None);
        let head = self.narrowed_snapshot();
        let before_body = self.initialized_snapshot();
        self.check_scoped_statement(&for_of.body);
        self.restore_narrowed(&head);
        self.restore_initialized(&before_body);
        self.pop_locals();
    }

    /// Computes the element type produced by a `for..of` iteration.
    pub(crate) fn for_of_element_type(
        &mut self,
        iterable_ty: TypeId,
        is_await: bool,
        span: tsp_diagnostics::Span,
    ) -> TypeId {
        if iterable_ty == TypeId::ERROR || iterable_ty == TypeId::UNKNOWN {
            return iterable_ty;
        }
        let base = if is_await && self.is_promise_type(iterable_ty) {
            self.unwrap_promise(iterable_ty)
        } else {
            iterable_ty
        };
        let element = if let Some(element) = self.array_element_of(base) {
            element
        } else if self.is_string_like(base) {
            self.string_type()
        } else if let Some((yielded, _)) = self.generator_parts(base) {
            yielded
        } else if let Type::Tuple { elements, .. } = self.arena().get(base).clone() {
            let mut members = Vec::new();
            for element in &elements {
                if element.is_rest {
                    members.push(
                        self.arena()
                            .array_element(element.ty)
                            .unwrap_or(TypeId::UNKNOWN),
                    );
                } else {
                    members.push(element.ty);
                }
            }
            if members.is_empty() {
                TypeId::UNDEFINED
            } else {
                self.arena_mut().union(&members)
            }
        } else if let Some(protocol) = self.protocols.iterable {
            if let Some(args) = self.find_protocol_implementation(base, protocol) {
                args.first().copied().unwrap_or(TypeId::UNKNOWN)
            } else {
                let display = self.display(base);
                self.error("E3061", format!("type `{display}` is not iterable"), span)
            }
        } else {
            let display = self.display(base);
            self.error("E3061", format!("type `{display}` is not iterable"), span)
        };
        if is_await {
            self.unwrap_promise(element)
        } else {
            element
        }
    }

    pub(super) fn check_for_target(&mut self, target: &ForTarget) {
        match target {
            ForTarget::Variable(declaration) => self.check_variable_declaration(declaration),
            ForTarget::Expr(expr) => {
                if is_lvalue_shaped(expr) {
                    let lvalue = self.check_lvalue(expr);
                    if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
                        let display = self.display(lvalue.ty);
                        self.error(
                            "E3046",
                            format!("cannot assign to immutable value of type `{display}`"),
                            expr.span,
                        );
                    }
                } else {
                    self.synth_expr(expr);
                }
            }
        }
    }

    /// Binds or assigns the target of a `for..in` / `for..of` loop.
    pub(super) fn bind_loop_target(
        &mut self,
        target: &ForTarget,
        element_ty: TypeId,
        _span: tsp_diagnostics::Span,
    ) {
        match target {
            ForTarget::Variable(declaration) => {
                let mutable = matches!(declaration.kind, VariableKind::Let);
                let element_ty =
                    if declaration.is_await && matches!(declaration.kind, VariableKind::Using) {
                        self.unwrap_promise(element_ty)
                    } else {
                        element_ty
                    };
                let declared = declaration.ty.as_ref().map(|ty| self.lower_type(ty));
                let ty = if let Some(declared) = declared {
                    self.check_loop_assignable(element_ty, declared, declaration.span);
                    declared
                } else if mutable {
                    self.widen_literal(element_ty)
                } else {
                    element_ty
                };
                self.bind_binding_pattern(&declaration.pattern, ty, mutable);
            }
            ForTarget::Expr(expr) => {
                let lvalue = self.check_lvalue(expr);
                if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
                    let display = self.display(lvalue.ty);
                    self.error(
                        "E3046",
                        format!("cannot assign to immutable value of type `{display}`"),
                        expr.span,
                    );
                }
                self.check_loop_assignable(element_ty, lvalue.ty, expr.span);
                self.invalidate_lvalue(expr);
            }
        }
    }

    pub(super) fn check_loop_assignable(
        &mut self,
        source: TypeId,
        target: TypeId,
        span: tsp_diagnostics::Span,
    ) {
        if matches!(source, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            || matches!(target, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
        {
            return;
        }
        if !self.is_assignable(source, target) {
            let found = self.display(source);
            let wanted = self.display(target);
            self.error(
                "E3055",
                format!("type mismatch: expected `{wanted}`, found `{found}`"),
                span,
            );
        }
    }

    pub(super) fn check_return_statement(&mut self, return_stmt: &ReturnStmt) {
        let Some(context) = self.returns.last().cloned() else {
            self.error(
                "E3062",
                "`return` is only allowed inside a function body",
                return_stmt.span,
            );
            if let Some(ReturnValue::Expr(expr)) = &return_stmt.value {
                self.synth_expr(expr);
            }
            return;
        };
        if context.is_constructor {
            if let Some(ReturnValue::Expr(expr)) = &return_stmt.value {
                self.synth_expr(expr);
            }
            if return_stmt.value.is_some() {
                self.error(
                    "E3062",
                    "a constructor cannot return a value",
                    return_stmt.span,
                );
            }
            return;
        }
        match &return_stmt.value {
            None => {
                if !self.accepts_no_return(context.body_return) {
                    let wanted = self.display(context.body_return);
                    self.error(
                        "E3063",
                        format!("function must return a value of type `{wanted}`"),
                        return_stmt.span,
                    );
                }
            }
            Some(ReturnValue::Expr(expr)) => {
                if context.body_return == TypeId::UNKNOWN {
                    let ty = self.synth_expr(expr);
                    let widened = self.widen_literal(ty);
                    if let Some(active) = self.returns.last_mut() {
                        active.inferred_returns.push(widened);
                    }
                } else if context.is_async {
                    self.check_async_return_expr(expr, context.body_return);
                } else {
                    self.check_expr(expr, Some(context.body_return));
                }
            }
            Some(ReturnValue::Type(ty)) => {
                let lowered = self.lower_type(ty);
                if !matches!(lowered, TypeId::ERROR | TypeId::UNKNOWN)
                    && !matches!(context.body_return, TypeId::ERROR | TypeId::UNKNOWN)
                    && !self.is_assignable(lowered, context.body_return)
                {
                    let found = self.display(lowered);
                    let wanted = self.display(context.body_return);
                    self.error(
                        "E3055",
                        format!("type mismatch: expected `{wanted}`, found `{found}`"),
                        return_stmt.span,
                    );
                }
            }
        }
    }

    pub(super) fn check_try_statement(&mut self, try_stmt: &TryStmt) {
        let mut remaining_errors = Vec::new();
        let before = self.initialized_snapshot();
        let entry = self.narrowed_snapshot();
        let outer_writes = std::mem::take(&mut self.narrowing_mutations);
        self.check_block(&try_stmt.body);
        self.collect_block_errors(&try_stmt.body, &mut remaining_errors);
        remaining_errors.sort_unstable();
        remaining_errors.dedup();
        let mut merged = self.initialized_snapshot();
        let mut normal = self.narrowed_snapshot();
        for catch in &try_stmt.catches {
            self.restore_initialized(&before);
            self.narrowed_types = entry.clone();
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            self.push_locals();
            if let Some(pattern) = &catch.pattern {
                let error_ty = if remaining_errors.is_empty() {
                    self.catch_error_type()
                } else {
                    self.arena_mut().union(&remaining_errors)
                };
                self.bind_pattern(pattern, error_ty);
            }
            if let Some(guard) = &catch.guard {
                let (yes, _) = self.check_condition(guard);
                self.apply_narrowed(&yes);
            }
            self.check_block(&catch.body);
            self.pop_locals();
            normal = self.merge_alternatives(&normal, &self.narrowed_snapshot());
            let catch_state = self.initialized_snapshot();
            self.merge_initialized(&merged, &catch_state);
            merged = self.initialized_snapshot();
        }
        self.restore_initialized(&merged);
        if let Some(finally) = &try_stmt.finally {
            self.restore_initialized(&before);
            self.narrowed_types = entry;
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            let prior = std::mem::take(&mut self.narrowing_mutations);
            self.check_block(finally);
            normal.retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
            normal = self.merge_guaranteed(&normal, &self.narrowed_snapshot());
            self.narrowing_mutations.extend(prior);
            // Any variable initialized on all normal try/catch exits is still
            // initialized after finally, even if it was uninitialized on entry.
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
    }

    pub(super) fn check_throw_statement(&mut self, throw_stmt: &ThrowStmt) {
        let expected = self.catch_error_type();
        let _ = self.check_expr(&throw_stmt.value, Some(expected));
    }

    fn collect_block_errors(&self, block: &BlockStmt, out: &mut Vec<TypeId>) {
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
                if let Some(ReturnValue::Expr(expr)) = &value.value {
                    self.collect_expr_errors(expr, out);
                }
            }
            StmtKind::Try(try_stmt) => {
                self.collect_block_errors(&try_stmt.body, out);
                for catch in &try_stmt.catches {
                    self.collect_block_errors(&catch.body, out);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.collect_block_errors(finally, out);
                }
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
            _ => {}
        }
    }

    pub(super) fn catch_error_type(&mut self) -> TypeId {
        match self.well_known().error {
            Some(symbol) => self.arena_mut().nominal(symbol, Vec::new()),
            None => TypeId::UNKNOWN,
        }
    }
}
