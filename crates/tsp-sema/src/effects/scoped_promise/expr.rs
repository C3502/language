//! Expression and call walking for scoped promises.

use std::collections::HashSet;

use tsp_syntax::ast::Argument;
use tsp_syntax::ast::{
    ArrowBody, BlockStmt, Expr, ExprKind, MatchArmBody, TemplatePart, YieldValue,
};

use super::super::walk_support::is_container_mutator;
use super::{ScopedPromisePass, Taint, TokenRef};
use crate::module_graph::ModuleId;

impl<'a, 'b> ScopedPromisePass<'a, 'b> {
    // ---------------------------------------------------------------------
    // Assignment and container stores
    // ---------------------------------------------------------------------

    pub(super) fn handle_assignment(
        &mut self,
        left: &Expr,
        taint: &Taint,
        module: ModuleId,
        span: tsp_diagnostics::Span,
    ) {
        match &Self::peel(left).kind {
            ExprKind::Ident(_) => {
                let Some(symbol) = self.symbol_of(module, left) else {
                    self.report_escape(span, taint, "await this promise before storing it");
                    return;
                };
                let target = self.binding_block.get(&symbol).copied();
                if self.is_local_target(target, taint) {
                    self.register_binding_taint(symbol, taint.clone());
                } else {
                    self.report_escape(
                        span,
                        taint,
                        "this outer binding outlives the scoped block; await the promise first",
                    );
                }
            }
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                self.handle_container_store(object, taint, span, module);
            }
            _ => {}
        }
    }

    pub(super) fn handle_container_store(
        &mut self,
        container: &Expr,
        taint: &Taint,
        span: tsp_diagnostics::Span,
        module: ModuleId,
    ) {
        match self.root_symbol(container, module) {
            Some(symbol)
                if self.is_local_target(self.binding_block.get(&symbol).copied(), taint) =>
            {
                // Remember which static index the element was stored at (if
                // known) so a later `await container[i]` only consumes that
                // element's token.
                let slot = match &Self::peel(container).kind {
                    ExprKind::Index { index, .. } => Self::literal_index(index),
                    _ => None,
                };
                for token in &taint.tokens {
                    self.token_slots.insert(token.id, slot);
                }
                let merged = match self.binding_taint.get(&symbol).cloned() {
                    Some(existing) => Self::merge(Some(existing), Some(taint.clone())),
                    None => Some(taint.clone()),
                };
                if let Some(merged) = merged {
                    self.register_binding_taint(symbol, merged);
                }
            }
            _ => {
                self.report_escape(
                    span,
                    taint,
                    "this outer container outlives the scoped block; await the promise first",
                );
            }
        }
    }

    // ---------------------------------------------------------------------
    // Expressions
    // ---------------------------------------------------------------------

    pub(super) fn walk_expr(
        &mut self,
        expr: &Expr,
        module: ModuleId,
        env: &super::LexicalEnv,
    ) -> Option<Taint> {
        match &expr.kind {
            ExprKind::Literal(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::Quote(_) => None,
            ExprKind::Ident(_) => {
                let symbol = self.symbol_of(module, expr)?;
                let taint = self.binding_taint.get(&symbol)?.clone();
                self.live_taint(&taint)
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.walk_expr(inner, module, env)
            }
            ExprKind::Array(elements) => {
                let mut acc: Option<Taint> = None;
                for element in elements.iter().flatten() {
                    let taint = self.walk_expr(&element.expr, module, env);
                    acc = Self::merge(acc, taint);
                }
                acc
            }
            ExprKind::Unary { operand, .. } => self.walk_expr(operand, module, env),
            ExprKind::Update { operand, .. } => {
                let _ = self.walk_expr(operand, module, env);
                None
            }
            ExprKind::Binary { op, left, right } => {
                let left_taint = self.walk_expr(left, module, env);
                let right_taint = self.walk_expr(right, module, env);
                match op {
                    tsp_syntax::ast::BinaryOp::LogicalAnd
                    | tsp_syntax::ast::BinaryOp::LogicalOr
                    | tsp_syntax::ast::BinaryOp::NullishCoalescing => {
                        // Short-circuit operators only evaluate the right
                        // operand on some paths, so its tokens are conditional.
                        let left_tokens: HashSet<u32> = left_taint
                            .as_ref()
                            .map(|taint| taint.tokens.iter().map(|token| token.id).collect())
                            .unwrap_or_default();
                        let mut merged = Self::merge(left_taint.clone(), right_taint.clone());
                        if let Some(merged) = &mut merged {
                            for token in &mut merged.tokens {
                                if !left_tokens.contains(&token.id) {
                                    token.definite = false;
                                }
                            }
                        }
                        merged
                    }
                    _ => None,
                }
            }
            ExprKind::Assign { left, right, .. } => {
                let taint = self.walk_expr(right, module, env);
                let _ = self.walk_expr(left, module, env);
                if let Some(live) = taint.clone().and_then(|taint| self.live_taint(&taint)) {
                    self.handle_assignment(left, &live, module, left.span);
                }
                taint
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                let _ = self.walk_expr(condition, module, env);
                let pending_before = self.pending.clone();
                let then_taint = self.walk_expr(then_branch, module, env);
                let pending_then = std::mem::replace(&mut self.pending, pending_before.clone());
                let else_taint = self.walk_expr(else_branch, module, env);
                let pending_else = std::mem::take(&mut self.pending);
                self.pending = pending_then;
                self.pending.extend(pending_else);
                Self::merge_alternatives(&pending_before, &[then_taint, else_taint])
            }
            ExprKind::InstanceOf { expr: inner, .. } => {
                let _ = self.walk_expr(inner, module, env);
                None
            }
            ExprKind::Await(inner) => {
                if let Some(taint) = self.walk_expr(inner, module, env) {
                    self.consume(&taint);
                }
                None
            }
            ExprKind::Yield { value, .. } => {
                if let Some(YieldValue::Expr(value)) = value {
                    let _ = self.walk_expr(value, module, env);
                }
                None
            }
            ExprKind::Member { object, .. } => self.walk_expr(object, module, env),
            ExprKind::Index { object, index, .. } => {
                let object_taint = self.walk_expr(object, module, env);
                let index_taint = self.walk_expr(index, module, env);
                // Only the selected element of a container is consumed when
                // awaiting `container[i]`; other elements stay pending.
                let literal = Self::literal_index(index);
                let object_taint = object_taint.and_then(|taint| self.filter_index(taint, literal));
                Self::merge(object_taint, index_taint)
            }
            ExprKind::Template(template) => {
                for part in &template.parts {
                    if let TemplatePart::Interpolation(part) = part {
                        let _ = self.walk_expr(&part.expr, module, env);
                    }
                }
                None
            }
            ExprKind::ArrowFunction(arrow) => {
                let returned = match &arrow.body {
                    ArrowBody::Block(block) => {
                        let depth = self.current_depth() + 1;
                        self.walk_block(block, module, env, depth, true)
                    }
                    ArrowBody::Expr(body) => self
                        .walk_expr(body, module, env)
                        .and_then(|taint| self.live_taint(&taint)),
                };
                if let Some(taint) = returned {
                    self.closure_expr_taints.insert(expr.id, taint);
                }
                None
            }
            ExprKind::GeneratorFunction(generator) => {
                let depth = self.current_depth() + 1;
                let _ = self.walk_block(&generator.body, module, env, depth, true);
                None
            }
            ExprKind::Match(matched) => {
                let _ = self.walk_expr(&matched.scrutinee, module, env);
                let pending_before = self.pending.clone();
                let mut taints: Vec<Option<Taint>> = Vec::with_capacity(matched.arms.len());
                let mut joined: HashSet<u32> = HashSet::new();
                for arm in &matched.arms {
                    self.pending = pending_before.clone();
                    let taint = match &arm.body {
                        MatchArmBody::Expr(expr) => self.walk_expr(expr, module, env),
                        MatchArmBody::Block(block) => {
                            let depth = self.current_depth() + 1;
                            let _ = self.walk_block(block, module, env, depth, false);
                            None
                        }
                    };
                    taints.push(taint);
                    joined.extend(std::mem::take(&mut self.pending));
                }
                self.pending = if matched.arms.is_empty() {
                    pending_before.clone()
                } else {
                    joined
                };
                Self::merge_alternatives(&pending_before, &taints)
            }
            ExprKind::Try(try_expr) => {
                let depth = self.current_depth() + 1;
                let mut acc = self.walk_block(&try_expr.body, module, env, depth, false);
                for catch in &try_expr.catches {
                    if let Some(guard) = &catch.guard {
                        let _ = self.walk_expr(guard, module, env);
                    }
                    let depth = self.current_depth() + 1;
                    let taint = self.walk_block(&catch.body, module, env, depth, false);
                    acc = Self::merge(acc, taint);
                }
                if let Some(finally) = &try_expr.finally {
                    let depth = self.current_depth() + 1;
                    let _ = self.walk_block(finally, module, env, depth, false);
                }
                acc
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => self.walk_call(expr, callee, args, trailing_closure.as_ref(), module, env),
        }
    }

    fn walk_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
        module: ModuleId,
        env: &super::LexicalEnv,
    ) -> Option<Taint> {
        let callee_taint = self.walk_expr(callee, module, env);
        let mut arg_taint: Option<Taint> = None;
        for argument in args {
            let taint = self.walk_expr(&argument.expr, module, env);
            arg_taint = Self::merge(arg_taint, taint);
            arg_taint = Self::merge(
                arg_taint,
                self.invoked_closure_taint_of_expr(&argument.expr, module),
            );
        }
        if let Some(body) = trailing_closure {
            let depth = self.current_depth() + 1;
            let _ = self.walk_block(body, module, env, depth, true);
        }

        // Storing a scoped promise into a container through a mutating method
        // (`outer.push(p)`) escapes unless the container lives in the same
        // (or a nested) block as the scoped resource.
        if let ExprKind::Member {
            object, property, ..
        } = &callee.kind
        {
            if is_container_mutator(&property.name) {
                if let Some(live) = arg_taint.clone().and_then(|taint| self.live_taint(&taint)) {
                    self.handle_container_store(object, &live, expr.span, module);
                }
            }
        }

        if !self.type_contains_promise(self.expr_type(module, expr.id), 0) {
            return None;
        }

        let mut best: Option<Taint> = None;
        if let Some(symbol) = self.direct_using_binding(callee, module) {
            if let Some(binding) = self.using_bindings.get(&symbol) {
                best = Self::merge(best, Some(self.using_taint_for(binding)));
            }
        }
        best = Self::merge(best, self.capability_taint(module, expr, callee, env));
        best = Self::merge(best, self.invoked_closure_taint_of_expr(callee, module));
        if let Some(taint) = callee_taint.and_then(|taint| self.live_taint(&taint)) {
            best = Self::merge(best, Some(taint));
        }
        if let Some(taint) = arg_taint.and_then(|taint| self.live_taint(&taint)) {
            best = Self::merge(best, Some(taint));
        }
        let mut result = best?;
        let fresh = self.fresh_token();
        result.tokens.push(TokenRef::definite(fresh));
        Some(result)
    }
}
