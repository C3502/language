//! `for...of` and `for...in` lowering into explicit iterator or index loops.
//!
//! Input: the active lowering state and surface AST statements.
//! Output: desugared Core IR statements for this responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, LoopFrame, Lowerer};

impl Lowerer<'_> {
    /// Lowers `for (const x of iter)` / `for await (const x of iter)`.
    pub(crate) fn lower_for_of(
        &mut self,
        ctx: &mut FnCtx,
        node: NodeId,
        for_of: &ForOfStmt,
    ) -> Vec<CoreStmt> {
        let unknown = TypeId::UNKNOWN;
        let span = for_of.iterable.span;
        let iterable = self.lower_expr(ctx, &for_of.iterable);

        let iter_local = ctx.new_local();
        let done_local = ctx.new_local();
        let mut out = vec![
            CoreStmt::Let {
                local: iter_local,
                name: "$iter".to_string(),
                mutable: false,
                ty: unknown,
                init: Some(CoreExpr {
                    kind: CoreExprKind::CallMethod {
                        object: Box::new(iterable),
                        method: "iterator".to_string(),
                        optional: false,
                        args: Vec::new(),
                    },
                    ty: unknown,
                    span,
                }),
            },
            CoreStmt::Let {
                local: done_local,
                name: "$done".to_string(),
                mutable: true,
                ty: self.bool_type(),
                init: Some(CoreExpr::boolean(false, self.bool_type(), span)),
            },
        ];

        let id = self.new_loop_id();
        ctx.loops.push(LoopFrame {
            id,
            label: for_of.label.as_ref().map(|label| label.name.clone()),
        });
        ctx.loop_nodes.insert(node, id);
        ctx.push_scope();

        let next_call = CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(iter_local),
                    ty: unknown,
                    span,
                }),
                method: "next".to_string(),
                optional: false,
                args: Vec::new(),
            },
            ty: unknown,
            span,
        };
        let next_expr = if for_of.is_await {
            CoreExpr {
                kind: CoreExprKind::Await(Box::new(next_call)),
                ty: unknown,
                span,
            }
        } else {
            next_call
        };

        let step_local = ctx.new_local();
        let mut body = vec![CoreStmt::Let {
            local: step_local,
            name: "$step".to_string(),
            mutable: false,
            ty: unknown,
            init: Some(next_expr),
        }];

        // `IteratorResult.Done` is variant 1; anything else yields a payload.
        let done_test = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Eq,
                left: Box::new(CoreExpr {
                    kind: CoreExprKind::EnumTag(Box::new(CoreExpr {
                        kind: CoreExprKind::Local(step_local),
                        ty: unknown,
                        span,
                    })),
                    ty: self.int_type(),
                    span,
                }),
                right: Box::new(CoreExpr::int(1, self.int_type(), span)),
            },
            ty: self.bool_type(),
            span,
        };
        body.push(CoreStmt::If {
            cond: done_test,
            then_branch: vec![
                CoreStmt::Assign {
                    target: CoreTarget::Local(done_local),
                    value: CoreExpr::boolean(true, self.bool_type(), span),
                },
                CoreStmt::Break(Some(id)),
            ],
            else_branch: Vec::new(),
        });

        let item = CoreExpr {
            kind: CoreExprKind::EnumField {
                value: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(step_local),
                    ty: unknown,
                    span,
                }),
                index: 0,
            },
            ty: unknown,
            span,
        };
        // `for await...of` awaits each yielded value, so a synchronous
        // iterable of Promises produces the resolved values rather than the
        // Promise objects themselves (matching ECMAScript async iteration).
        let item = if for_of.is_await {
            CoreExpr {
                kind: CoreExprKind::Await(Box::new(item)),
                ty: unknown,
                span,
            }
        } else {
            item
        };
        let mut per_iteration_dispose = None;
        match &*for_of.target {
            ForTarget::Variable(variable) => {
                let bound = self.lower_binding_pattern(
                    ctx,
                    &variable.pattern,
                    item,
                    variable.kind == VariableKind::Let,
                    &mut body,
                );
                if variable.kind == VariableKind::Using {
                    if let Some(bound) = bound {
                        per_iteration_dispose =
                            Some(self.dispose_stmt(bound, variable.is_await, variable.span));
                    }
                }
            }
            ForTarget::Expr(expr) => {
                self.lower_assign_to_expr(ctx, expr, item, &mut body);
            }
        }
        let iteration_body = self.lower_stmt(ctx, &for_of.body);
        if let Some(dispose) = per_iteration_dispose {
            body.push(CoreStmt::Try {
                body: iteration_body,
                catch_local: None,
                catch_body: Vec::new(),
                finally_body: vec![dispose],
                disposal: true,
                effect: None,
            });
        } else {
            body.extend(iteration_body);
        }

        ctx.pop_scope();
        ctx.loops.pop();

        let loop_stmt = CoreStmt::Loop {
            id,
            cond: None,
            body,
            step: Vec::new(),
        };
        let dispose_call = CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(iter_local),
                    ty: unknown,
                    span,
                }),
                method: "__tsp_dispose_if_present".to_string(),
                optional: false,
                args: Vec::new(),
            },
            ty: unknown,
            span,
        };
        // A `for await...of` loop must wait for the early-exit iterator
        // disposal to settle before control leaves the loop.
        let dispose_expr = if for_of.is_await {
            CoreExpr {
                kind: CoreExprKind::Await(Box::new(dispose_call)),
                ty: unknown,
                span,
            }
        } else {
            dispose_call
        };
        let dispose_if_incomplete = CoreStmt::If {
            cond: CoreExpr {
                kind: CoreExprKind::Unary {
                    op: CoreUnaryOp::BoolNot,
                    operand: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(done_local),
                        ty: self.bool_type(),
                        span,
                    }),
                },
                ty: self.bool_type(),
                span,
            },
            then_branch: vec![CoreStmt::Expr(dispose_expr)],
            else_branch: Vec::new(),
        };
        out.push(CoreStmt::Try {
            body: vec![loop_stmt],
            catch_local: None,
            catch_body: Vec::new(),
            finally_body: vec![dispose_if_incomplete],
            disposal: false,
            effect: None,
        });
        out
    }

    /// Lowers `for (const key in object)` into an index loop over the key
    /// names returned by the runtime's internal keys helper.
    pub(crate) fn lower_for_in(
        &mut self,
        ctx: &mut FnCtx,
        node: NodeId,
        for_in: &tsp_syntax::ast::ForInStmt,
    ) -> Vec<CoreStmt> {
        let unknown = TypeId::UNKNOWN;
        let span = for_in.iterable.span;
        let iterable = self.lower_expr(ctx, &for_in.iterable);
        let keys_local = ctx.new_local();
        let index_local = ctx.new_local();
        let mut out = vec![
            CoreStmt::Let {
                local: keys_local,
                name: "$keys".to_string(),
                mutable: false,
                ty: unknown,
                init: Some(CoreExpr {
                    kind: CoreExprKind::CallMethod {
                        object: Box::new(iterable),
                        method: "__tsp_for_in_keys".to_string(),
                        optional: false,
                        args: Vec::new(),
                    },
                    ty: unknown,
                    span,
                }),
            },
            CoreStmt::Let {
                local: index_local,
                name: "$index".to_string(),
                mutable: true,
                ty: self.int_type(),
                init: Some(CoreExpr::int(0, self.int_type(), span)),
            },
        ];

        let id = self.new_loop_id();
        ctx.loops.push(LoopFrame {
            id,
            label: for_in.label.as_ref().map(|label| label.name.clone()),
        });
        ctx.loop_nodes.insert(node, id);
        ctx.push_scope();

        let cond = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Lt,
                left: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(index_local),
                    ty: self.int_type(),
                    span,
                }),
                right: Box::new(CoreExpr {
                    kind: CoreExprKind::MemberGet {
                        object: Box::new(CoreExpr {
                            kind: CoreExprKind::Local(keys_local),
                            ty: unknown,
                            span,
                        }),
                        member: "length".to_string(),
                        optional: false,
                    },
                    ty: self.int_type(),
                    span,
                }),
            },
            ty: self.bool_type(),
            span,
        };

        let key = CoreExpr {
            kind: CoreExprKind::IndexGet {
                object: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(keys_local),
                    ty: unknown,
                    span,
                }),
                index: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(index_local),
                    ty: self.int_type(),
                    span,
                }),
                optional: false,
            },
            ty: unknown,
            span,
        };
        let mut body = Vec::new();
        let mut per_iteration_dispose = None;
        match &*for_in.target {
            ForTarget::Variable(variable) => {
                let bound = self.lower_binding_pattern(
                    ctx,
                    &variable.pattern,
                    key,
                    variable.kind == VariableKind::Let,
                    &mut body,
                );
                if variable.kind == VariableKind::Using {
                    if let Some(bound) = bound {
                        per_iteration_dispose =
                            Some(self.dispose_stmt(bound, variable.is_await, variable.span));
                    }
                }
            }
            ForTarget::Expr(expr) => {
                self.lower_assign_to_expr(ctx, expr, key, &mut body);
            }
        }
        let iteration_body = self.lower_stmt(ctx, &for_in.body);
        if let Some(dispose) = per_iteration_dispose {
            body.push(CoreStmt::Try {
                body: iteration_body,
                catch_local: None,
                catch_body: Vec::new(),
                finally_body: vec![dispose],
                disposal: true,
                effect: None,
            });
        } else {
            body.extend(iteration_body);
        }

        let step = vec![CoreStmt::Assign {
            target: CoreTarget::Local(index_local),
            value: CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::IntAdd,
                    left: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(index_local),
                        ty: self.int_type(),
                        span,
                    }),
                    right: Box::new(CoreExpr::int(1, self.int_type(), span)),
                },
                ty: self.int_type(),
                span,
            },
        }];

        ctx.pop_scope();
        ctx.loops.pop();

        out.push(CoreStmt::Loop {
            id,
            cond: Some(cond),
            body,
            step,
        });
        out
    }
}
