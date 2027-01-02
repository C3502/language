//! `try`/`catch`/`finally` lowering into a single guarded core `Try`.
//!
//! Input: the active lowering state and surface AST statements.
//! Output: desugared Core IR statements for this responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer, TailMode};

impl Lowerer<'_> {
    /// Lowers `try`/`catch`/`finally`, collapsing multiple catch clauses into
    /// one core `Try` whose catch body is a guard chain.
    pub(crate) fn lower_try(&mut self, ctx: &mut FnCtx, try_stmt: &TryStmt) -> Vec<CoreStmt> {
        if try_stmt.catches.iter().any(|clause| {
            matches!(
                clause.binding,
                Some(tsp_syntax::ast::CatchBinding::Effect(_))
            )
        }) {
            return self.lower_effect_try(
                ctx,
                &try_stmt.body,
                &try_stmt.catches,
                try_stmt.finally.as_ref(),
                &try_stmt.span,
                None,
            );
        }
        ctx.push_scope();
        let body = self.lower_block(ctx, &try_stmt.body, TailMode::Discard);
        ctx.pop_scope();
        let finally_body = match &try_stmt.finally {
            Some(block) => {
                ctx.push_scope();
                let stmts = self.lower_block(ctx, block, TailMode::Discard);
                ctx.pop_scope();
                stmts
            }
            None => Vec::new(),
        };
        if try_stmt.catches.is_empty() {
            return vec![CoreStmt::Try {
                body,
                catch_local: None,
                catch_body: Vec::new(),
                finally_body,
                disposal: false,
                effect: None,
            }];
        }
        let catch_local = ctx.new_local();
        let error_value = CoreExpr {
            kind: CoreExprKind::Local(catch_local),
            ty: self.string_type(),
            span: try_stmt.span,
        };
        let catch_body =
            self.lower_catch_chain(ctx, &try_stmt.catches, error_value, &try_stmt.span, None);
        vec![CoreStmt::Try {
            body,
            catch_local: Some((catch_local, "$error".to_string())),
            catch_body,
            finally_body,
            disposal: false,
            effect: None,
        }]
    }

    /// Lowers a `try` containing control-flow effect handlers. The protected
    /// body becomes a synthetic effectful stepper so it can be suspended at an
    /// operation and re-entered by `resume`; handler clauses stay in the
    /// enclosing function and are dispatched by the shared deep-handler
    /// driver. `value_target` is `Some` for `TryExpression`.
    pub(crate) fn lower_effect_try(
        &mut self,
        ctx: &mut FnCtx,
        body_block: &BlockStmt,
        catches: &[CatchClause],
        finally: Option<&BlockStmt>,
        span: &Span,
        value_target: Option<LocalId>,
    ) -> Vec<CoreStmt> {
        if let Some(func) = ctx.func {
            self.program.functions[func.0 as usize].effectful = true;
        }
        let result = value_target.unwrap_or_else(|| ctx.new_local());
        let body_ty = TypeId::UNKNOWN;
        let body_expr = self.lower_effect_body(ctx, body_block, body_ty, span);
        let is_async = match &body_expr.kind {
            CoreExprKind::MakeClosure { func, .. } => self
                .program
                .function(*func)
                .map(|function| function.is_async)
                .unwrap_or(false),
            _ => crate::ir::expr_contains_await(&body_expr),
        };
        let error_local = if catches.iter().any(|clause| {
            !matches!(
                clause.binding,
                Some(tsp_syntax::ast::CatchBinding::Effect(_))
            )
        }) {
            Some(ctx.new_local())
        } else {
            None
        };
        let error_value = CoreExpr {
            kind: CoreExprKind::Local(error_local.unwrap_or_else(|| ctx.new_local())),
            ty: self.string_type(),
            span: *span,
        };
        let mut clauses = Vec::new();
        for clause in catches {
            match &clause.binding {
                Some(tsp_syntax::ast::CatchBinding::Effect(effect)) => {
                    let info = self
                        .model
                        .checked()
                        .effect_catches
                        .get(&effect.span)
                        .cloned();
                    let effect_id = info
                        .as_ref()
                        .map(|info| info.effect_type)
                        .unwrap_or(TypeId::UNKNOWN);
                    let operation = info
                        .as_ref()
                        .map(|info| info.operation.clone())
                        .unwrap_or_else(|| effect.operation.name.clone());
                    let mut arg_locals = Vec::new();
                    let mut bindings = Vec::new();
                    let mut test = CoreExpr::boolean(true, self.bool_type(), *span);
                    for pattern in &effect.args {
                        let local = ctx.new_local();
                        arg_locals.push(local);
                        let value = CoreExpr {
                            kind: CoreExprKind::Local(local),
                            ty: TypeId::UNKNOWN,
                            span: pattern.span,
                        };
                        let pattern_test =
                            self.lower_pattern_test(ctx, pattern, &value, &mut bindings, true);
                        test = self.and_expr(test, pattern_test, *span);
                    }
                    if let Some(guard) = &clause.guard {
                        let guard = self.lower_expr(ctx, guard);
                        test = self.and_expr(test, guard, *span);
                    }
                    ctx.push_scope();
                    let resume_symbol = self.symbol_at_span(ctx.module, effect.resume.span);
                    let old_resume = resume_symbol.and_then(|symbol| {
                        ctx.bind_name(effect.resume.name.clone(), symbol);
                        ctx.effect_resumes.insert(symbol, true)
                    });
                    ctx.effect_body_depth += 1;
                    let body = self.lower_block(ctx, &clause.body, TailMode::Assign(result));
                    ctx.effect_body_depth -= 1;
                    if let Some(symbol) = resume_symbol {
                        if let Some(previous) = old_resume {
                            ctx.effect_resumes.insert(symbol, previous);
                        } else {
                            ctx.effect_resumes.remove(&symbol);
                        }
                    }
                    ctx.pop_scope();
                    clauses.push(crate::ir::EffectCatchClause::Effect {
                        effect_id,
                        operation,
                        arg_locals,
                        bindings,
                        test,
                        body,
                    });
                }
                binding => {
                    ctx.push_scope();
                    let mut bindings = Vec::new();
                    let pattern_test = match binding {
                        Some(tsp_syntax::ast::CatchBinding::Pattern(pattern)) => {
                            self.lower_pattern_test(ctx, pattern, &error_value, &mut bindings, true)
                        }
                        _ => CoreExpr::boolean(true, self.bool_type(), *span),
                    };
                    let guard = clause
                        .guard
                        .as_ref()
                        .map(|guard| self.lower_expr(ctx, guard));
                    let test = match guard {
                        Some(guard) => self.and_expr(pattern_test, guard, *span),
                        None => pattern_test,
                    };
                    ctx.effect_body_depth += 1;
                    let body = self.lower_block(ctx, &clause.body, TailMode::Assign(result));
                    ctx.effect_body_depth -= 1;
                    ctx.pop_scope();
                    clauses.push(crate::ir::EffectCatchClause::Error {
                        bindings,
                        test,
                        body,
                    });
                }
            }
        }
        let handler_async = clauses.iter().any(|clause| {
            let body = match clause {
                crate::ir::EffectCatchClause::Effect { body, .. }
                | crate::ir::EffectCatchClause::Error { body, .. } => body,
            };
            crate::ir::stmts_contain_await(body)
        });
        let mut out = vec![CoreStmt::Try {
            body: Vec::new(),
            catch_local: None,
            catch_body: Vec::new(),
            finally_body: Vec::new(),
            disposal: false,
            effect: Some(Box::new(crate::ir::EffectTry {
                body: body_expr,
                clauses,
                result,
                error_local,
                is_async: is_async || handler_async,
            })),
        }];
        if let Some(block) = finally {
            let saved_resumes = std::mem::take(&mut ctx.effect_resumes);
            ctx.push_scope();
            let finally_body = self.lower_block(ctx, block, TailMode::Discard);
            ctx.pop_scope();
            ctx.effect_resumes = saved_resumes;
            out = vec![CoreStmt::Try {
                body: out,
                catch_local: None,
                catch_body: Vec::new(),
                finally_body,
                disposal: false,
                effect: None,
            }];
        }
        out
    }

    fn and_expr(&self, left: CoreExpr, right: CoreExpr, span: Span) -> CoreExpr {
        CoreExpr {
            kind: CoreExprKind::Binary {
                op: crate::ir::CoreBinaryOp::LogicalAnd,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty: self.bool_type(),
            span,
        }
    }

    /// Builds and lowers the synthetic function whose execution is the body of
    /// an effect-handled `try`. It captures the enclosing lexical locals in the
    /// same way as an inline closure; mutable captures are boxed by the C
    /// backend, so writes from resumed code remain visible in the outer frame.
    fn lower_effect_body(
        &mut self,
        ctx: &mut FnCtx,
        block: &BlockStmt,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let func_id = self.alloc_closure_function(ctx.module, "$effect_body", span);
        self.set_span_capabilities(func_id, *span);
        let outer = ctx.snapshot_outer();
        let mut clo = FnCtx::new(ctx.module, ctx.class);
        clo.is_static = ctx.is_static;
        clo.func = Some(func_id);
        clo.outer = Some(outer);
        clo.effect_body_depth = ctx.effect_body_depth + 1;
        // Loops that enclose the original `try` live in the outer function.
        // Inherit their ids so a `break`/`continue` inside the synthetic body
        // still resolves to the real target loop; the backends recognise that
        // the target is not local to the stepper and report it as a non-local
        // effect control completion.
        clo.loop_nodes = ctx.loop_nodes.clone();
        let body = self.lower_block(&mut clo, block, TailMode::Return);
        let captures = clo.capture_outer.clone();
        let core = &mut self.program.functions[func_id.0 as usize];
        core.is_async = crate::ir::stmts_contain_await(&body);
        core.captures = clo.captures;
        core.body = body;
        core.return_type = ty;
        core.effectful = true;
        CoreExpr {
            kind: CoreExprKind::MakeClosure {
                func: func_id,
                captures,
            },
            ty: TypeId::UNKNOWN,
            span: *span,
        }
    }

    /// Lowers a surface `TryExpression` into a block expression. Both the
    /// protected block and each catch block deliver their trailing value into
    /// a shared result slot; `finally` contributes cleanup only.
    pub(crate) fn lower_try_expr(
        &mut self,
        ctx: &mut FnCtx,
        try_expr: &tsp_syntax::ast::TryExpr,
        ty: TypeId,
    ) -> CoreExpr {
        let result = ctx.new_local();
        let stmts = if try_expr.catches.iter().any(|clause| {
            matches!(
                clause.binding,
                Some(tsp_syntax::ast::CatchBinding::Effect(_))
            )
        }) {
            self.lower_effect_try(
                ctx,
                &try_expr.body,
                &try_expr.catches,
                try_expr.finally.as_ref(),
                &try_expr.span,
                Some(result),
            )
        } else {
            ctx.push_scope();
            let body = self.lower_block(ctx, &try_expr.body, TailMode::Assign(result));
            ctx.pop_scope();
            let catch_local = ctx.new_local();
            let error_value = CoreExpr {
                kind: CoreExprKind::Local(catch_local),
                ty: self.string_type(),
                span: try_expr.span,
            };
            // Reuse the ordinary catch-chain lowering by rewriting tail
            // assignment into a second pass is unnecessary for value-only
            // patterns; the chain body receives an explicit result assignment
            // inserted by lower_catch_chain_tail below.
            let catch_body = self.lower_catch_chain(
                ctx,
                &try_expr.catches,
                error_value,
                &try_expr.span,
                Some(result),
            );
            let mut out = vec![
                CoreStmt::Let {
                    local: result,
                    name: "$try_result".to_string(),
                    mutable: true,
                    ty,
                    init: None,
                },
                CoreStmt::Try {
                    body,
                    catch_local: if try_expr.catches.is_empty() {
                        None
                    } else {
                        Some((catch_local, "$error".to_string()))
                    },
                    catch_body,
                    finally_body: Vec::new(),
                    disposal: false,
                    effect: None,
                },
            ];
            if let Some(block) = &try_expr.finally {
                ctx.push_scope();
                let finally_body = self.lower_block(ctx, block, TailMode::Discard);
                ctx.pop_scope();
                out = vec![CoreStmt::Try {
                    body: out,
                    catch_local: None,
                    catch_body: Vec::new(),
                    finally_body,
                    disposal: false,
                    effect: None,
                }];
            }
            out
        };
        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(result),
                    ty,
                    span: try_expr.span,
                }),
            },
            ty,
            span: try_expr.span,
        }
    }

    /// Builds a flat chain of guarded `If`s for all catch clauses.
    pub(crate) fn lower_catch_chain(
        &mut self,
        ctx: &mut FnCtx,
        catches: &[CatchClause],
        error_value: CoreExpr,
        span: &Span,
        result: Option<LocalId>,
    ) -> Vec<CoreStmt> {
        let matched = ctx.new_local();
        let mut out = vec![CoreStmt::Let {
            local: matched,
            name: "$caught".to_string(),
            mutable: false,
            ty: self.bool_type(),
            init: Some(CoreExpr::boolean(false, self.bool_type(), *span)),
        }];

        for clause in catches {
            if let Some(tsp_syntax::ast::CatchBinding::Effect(effect)) = &clause.binding {
                // Control-flow effect handlers need the Phase 4 effect state
                // machine; lowering them as ordinary catch clauses would be
                // wrong, so report a clear unsupported diagnostic.
                self.program.diagnostics.push(
                    tsp_diagnostics::Diagnostic::error(
                        "control-flow `effect` handlers are not supported by this backend yet (Phase 4)",
                    )
                    .with_code("E5005")
                    .with_primary(effect.span, "unsupported effect handler"),
                );
                ctx.push_scope();
                ctx.pop_scope();
                continue;
            }
            ctx.push_scope();
            let mut bindings = Vec::new();
            let test = match clause.pattern() {
                Some(pattern) => {
                    self.lower_pattern_test(ctx, pattern, &error_value, &mut bindings, true)
                }
                None => CoreExpr::boolean(true, self.bool_type(), *span),
            };
            let guard = clause
                .guard
                .as_ref()
                .map(|guard| self.lower_expr(ctx, guard));
            let mut body = self.lower_block(
                ctx,
                &clause.body,
                result.map_or(TailMode::Discard, TailMode::Assign),
            );
            ctx.pop_scope();

            let not_matched = CoreExpr {
                kind: CoreExprKind::Unary {
                    op: crate::ir::CoreUnaryOp::BoolNot,
                    operand: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(matched),
                        ty: self.bool_type(),
                        span: *span,
                    }),
                },
                ty: self.bool_type(),
                span: *span,
            };
            let condition = CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(not_matched),
                    right: Box::new(test),
                },
                ty: self.bool_type(),
                span: *span,
            };
            let mut then_branch = bindings;
            let mark = CoreStmt::Assign {
                target: CoreTarget::Local(matched),
                value: CoreExpr::boolean(true, self.bool_type(), *span),
            };
            match guard {
                Some(guard) => {
                    body.push(mark);
                    then_branch.push(CoreStmt::If {
                        cond: guard,
                        then_branch: body,
                        else_branch: Vec::new(),
                    });
                }
                None => {
                    then_branch.extend(body);
                    then_branch.push(mark);
                }
            }
            out.push(CoreStmt::If {
                cond: condition,
                then_branch,
                else_branch: Vec::new(),
            });
        }

        let fallthrough = CoreStmt::If {
            cond: CoreExpr {
                kind: CoreExprKind::Unary {
                    op: crate::ir::CoreUnaryOp::BoolNot,
                    operand: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(matched),
                        ty: self.bool_type(),
                        span: *span,
                    }),
                },
                ty: self.bool_type(),
                span: *span,
            },
            then_branch: vec![CoreStmt::Throw(error_value)],
            else_branch: Vec::new(),
        };
        out.push(fallthrough);
        out
    }
}
