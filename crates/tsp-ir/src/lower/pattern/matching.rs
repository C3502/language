//! Match expression and arm lowering into a result-slot decision tree.
//!
//! Input: the active lowering state, a match scrutinee, and surface patterns.
//! Output: Core IR expressions and statements for this pattern responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer, TailMode};

/// One match arm and the result-slot context it lowers into.
struct MatchArmSite<'a> {
    ctx: &'a mut FnCtx,
    arm: &'a MatchArm,
    scrutinee: &'a CoreExpr,
    result: crate::ir::LocalId,
    matched: crate::ir::LocalId,
    ty: TypeId,
    stmts: &'a mut Vec<CoreStmt>,
}

impl Lowerer<'_> {
    /// Lowers `match` into a scrutinee local, an ordered decision tree, and a
    /// final result slot. Each arm's block body delivers through the result
    /// slot (trailing expression or `yield`); a non-exhaustive fallthrough traps.
    pub(crate) fn lower_match(
        &mut self,
        ctx: &mut FnCtx,
        match_expr: &MatchExpr,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let bool_ty = self.bool_type();
        let scrutinee_value = self.lower_expr(ctx, &match_expr.scrutinee);
        let scrutinee_ty = self
            .model
            .type_of_expr(ctx.module, match_expr.scrutinee.id)
            .unwrap_or(scrutinee_value.ty);
        let scrutinee = ctx.new_local();
        let result = ctx.new_local();
        let matched = ctx.new_local();
        let mut stmts = vec![
            CoreStmt::Let {
                local: scrutinee,
                name: "$match".to_string(),
                mutable: false,
                ty: scrutinee_ty,
                init: Some(scrutinee_value),
            },
            CoreStmt::Let {
                local: result,
                name: "$result".to_string(),
                mutable: true,
                ty,
                init: Some(CoreExpr::undefined(ty, *span)),
            },
            CoreStmt::Let {
                local: matched,
                name: "$matched".to_string(),
                mutable: true,
                ty: bool_ty,
                init: Some(CoreExpr::boolean(false, bool_ty, *span)),
            },
        ];
        let scrutinee_expr = CoreExpr {
            kind: CoreExprKind::Local(scrutinee),
            ty: scrutinee_ty,
            span: match_expr.span,
        };
        for arm in &match_expr.arms {
            self.lower_match_arm(MatchArmSite {
                ctx,
                arm,
                scrutinee: &scrutinee_expr,
                result,
                matched,
                ty,
                stmts: &mut stmts,
            });
        }
        let not_matched = CoreExpr {
            kind: CoreExprKind::Unary {
                op: crate::ir::CoreUnaryOp::BoolNot,
                operand: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(matched),
                    ty: bool_ty,
                    span: *span,
                }),
            },
            ty: bool_ty,
            span: *span,
        };
        stmts.push(CoreStmt::If {
            cond: not_matched,
            then_branch: vec![CoreStmt::Trap {
                message: "non-exhaustive match".to_string(),
                span: *span,
            }],
            else_branch: Vec::new(),
        });
        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(result),
                    ty,
                    span: *span,
                }),
            },
            ty,
            span: *span,
        }
    }

    /// Appends one match arm's guarded, `!matched`-gated decision subtree.
    fn lower_match_arm(&mut self, site: MatchArmSite<'_>) {
        let MatchArmSite {
            ctx,
            arm,
            scrutinee,
            result,
            matched,
            ty,
            stmts,
        } = site;
        let bool_ty = self.bool_type();
        let span = arm.span;
        ctx.push_scope();
        let mut bindings = Vec::new();
        let test = self.lower_pattern_inner(ctx, &arm.pattern, scrutinee, &mut bindings);
        let not_matched = CoreExpr {
            kind: CoreExprKind::Unary {
                op: crate::ir::CoreUnaryOp::BoolNot,
                operand: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(matched),
                    ty: bool_ty,
                    span,
                }),
            },
            ty: bool_ty,
            span,
        };
        let condition = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::LogicalAnd,
                left: Box::new(not_matched),
                right: Box::new(test),
            },
            ty: bool_ty,
            span,
        };
        let guard = arm.guard.as_ref().map(|guard| self.lower_expr(ctx, guard));
        let previous_match_result = ctx.match_result.replace(result);
        let mut body = match &arm.body {
            MatchArmBody::Block(block) => self.lower_block(ctx, block, TailMode::Assign(result)),
            MatchArmBody::Expr(expr) => {
                let value = self.lower_expr(ctx, expr);
                vec![CoreStmt::Assign {
                    target: CoreTarget::Local(result),
                    value,
                }]
            }
        };
        ctx.match_result = previous_match_result;
        ctx.pop_scope();
        let mut then_branch = bindings;
        let mark_matched = CoreStmt::Assign {
            target: CoreTarget::Local(matched),
            value: CoreExpr::boolean(true, bool_ty, span),
        };
        match guard {
            Some(guard) => {
                body.push(mark_matched);
                then_branch.push(CoreStmt::If {
                    cond: guard,
                    then_branch: body,
                    else_branch: Vec::new(),
                });
            }
            None => {
                then_branch.extend(body);
                then_branch.push(mark_matched);
            }
        }
        let _ = ty;
        stmts.push(CoreStmt::If {
            cond: condition,
            then_branch,
            else_branch: Vec::new(),
        });
    }
}
