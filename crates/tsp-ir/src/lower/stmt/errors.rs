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
            }];
        }
        let catch_local = ctx.new_local();
        let error_value = CoreExpr {
            kind: CoreExprKind::Local(catch_local),
            ty: self.string_type(),
            span: try_stmt.span,
        };
        let catch_body =
            self.lower_catch_chain(ctx, &try_stmt.catches, error_value, &try_stmt.span);
        vec![CoreStmt::Try {
            body,
            catch_local: Some((catch_local, "$error".to_string())),
            catch_body,
            finally_body,
            disposal: false,
        }]
    }

    /// Builds a flat chain of guarded `If`s for all catch clauses.
    pub(crate) fn lower_catch_chain(
        &mut self,
        ctx: &mut FnCtx,
        catches: &[CatchClause],
        error_value: CoreExpr,
        span: &Span,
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
            let mut body = self.lower_block(ctx, &clause.body, TailMode::Discard);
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
