//! Assignment, update-target, and yield lowering.
//!
//! Input: the active lowering state and surface AST nodes.
//! Output: typed Core IR expressions or statements for this responsibility.

use super::helpers::*;
use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};

/// One assignment expression together with its lowering context.
pub(super) struct AssignmentSite<'a> {
    pub(super) ctx: &'a mut FnCtx,
    pub(super) expr: &'a Expr,
    pub(super) op: AssignOp,
    pub(super) left: &'a Expr,
    pub(super) right: &'a Expr,
    pub(super) ty: TypeId,
    pub(super) span: &'a Span,
}

impl Lowerer<'_> {
    /// Lowers `left op= right`, reading and writing the left-hand location
    /// exactly once.
    pub(super) fn lower_assignment(&mut self, site: AssignmentSite<'_>) -> CoreExpr {
        let AssignmentSite {
            ctx,
            expr,
            op,
            left,
            right,
            ty,
            span,
        } = site;
        let mut stmts = Vec::new();
        if op == AssignOp::Assign && is_array_assignment_target(left) {
            let right_value = self.lower_expr(ctx, right);
            let rhs_local = ctx.new_local();
            stmts.push(CoreStmt::Let {
                local: rhs_local,
                name: "$assigned".to_string(),
                mutable: false,
                ty: right_value.ty,
                init: Some(right_value.clone()),
            });
            let rhs = CoreExpr {
                kind: CoreExprKind::Local(rhs_local),
                ty: right_value.ty,
                span: *span,
            };
            self.lower_array_assignment(ctx, left, rhs.clone(), &mut stmts);
            return CoreExpr {
                kind: CoreExprKind::BlockExpr {
                    stmts,
                    tail: Box::new(rhs),
                },
                ty,
                span: *span,
            };
        }
        let Some(target) = self.lower_lvalue(ctx, left, true, &mut stmts) else {
            return CoreExpr::undefined(ty, *span);
        };
        if op == AssignOp::Assign {
            let right_value = self.lower_expr(ctx, right);
            let value_local = ctx.new_local();
            stmts.push(CoreStmt::Let {
                local: value_local,
                name: "$assigned".to_string(),
                mutable: false,
                ty,
                init: Some(right_value),
            });
            let value = CoreExpr {
                kind: CoreExprKind::Local(value_local),
                ty,
                span: *span,
            };
            stmts.push(CoreStmt::Assign {
                target: target.clone(),
                value: value.clone(),
            });
            return CoreExpr {
                kind: CoreExprKind::BlockExpr {
                    stmts,
                    tail: Box::new(value),
                },
                ty,
                span: *span,
            };
        }
        let old_value = lvalue_read(&target, ty, span);
        let bool_ty = self.bool_type();
        if matches!(
            op,
            AssignOp::LogicalAndAssign | AssignOp::LogicalOrAssign | AssignOp::NullishAssign
        ) {
            let result_local = ctx.new_local();
            let result = CoreExpr {
                kind: CoreExprKind::Local(result_local),
                ty,
                span: *span,
            };
            stmts.push(CoreStmt::Let {
                local: result_local,
                name: "$assigned".to_string(),
                mutable: true,
                ty,
                init: Some(old_value),
            });
            let condition = match op {
                AssignOp::LogicalAndAssign => result.clone(),
                AssignOp::LogicalOrAssign => CoreExpr {
                    kind: CoreExprKind::Unary {
                        op: CoreUnaryOp::BoolNot,
                        operand: Box::new(result.clone()),
                    },
                    ty: bool_ty,
                    span: *span,
                },
                _ => nullish_condition(&result, bool_ty, span),
            };
            let right_value = self.lower_expr(ctx, right);
            stmts.push(CoreStmt::If {
                cond: condition,
                then_branch: vec![
                    CoreStmt::Assign {
                        target: CoreTarget::Local(result_local),
                        value: right_value,
                    },
                    CoreStmt::Assign {
                        target: target.clone(),
                        value: result.clone(),
                    },
                ],
                else_branch: Vec::new(),
            });
            return CoreExpr {
                kind: CoreExprKind::BlockExpr {
                    stmts,
                    tail: Box::new(result),
                },
                ty,
                span: *span,
            };
        }
        let right_value = self.lower_expr(ctx, right);
        let combined = match self.operator_protocol_method(ctx.module, expr) {
            Some(method) => CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(old_value),
                    method,
                    optional: false,
                    args: vec![right_value],
                },
                ty,
                span: *span,
            },
            None => {
                let left_ty = effective_type(ty, self.expr_type(ctx.module, left), self.int_type());
                let right_ty = effective_type(
                    right_value.ty,
                    self.expr_type(ctx.module, right),
                    self.int_type(),
                );
                CoreExpr {
                    kind: CoreExprKind::Binary {
                        op: self.binary_op(compound_binary_op(op), left_ty, right_ty),
                        left: Box::new(old_value),
                        right: Box::new(right_value),
                    },
                    ty,
                    span: *span,
                }
            }
        };
        let updated = ctx.new_local();
        stmts.push(CoreStmt::Let {
            local: updated,
            name: "$assigned".to_string(),
            mutable: false,
            ty,
            init: Some(combined),
        });
        stmts.push(CoreStmt::Assign {
            target: target.clone(),
            value: CoreExpr {
                kind: CoreExprKind::Local(updated),
                ty,
                span: *span,
            },
        });
        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(updated),
                    ty,
                    span: *span,
                }),
            },
            ty,
            span: *span,
        }
    }

    fn lower_array_assignment(
        &mut self,
        ctx: &mut FnCtx,
        target: &Expr,
        value: CoreExpr,
        out: &mut Vec<CoreStmt>,
    ) {
        let ExprKind::Paren(inner) = &target.kind else {
            let ExprKind::Array(elements) = &target.kind else {
                self.lower_assign_to_expr(ctx, target, value, out);
                return;
            };
            for (index, element) in elements.iter().enumerate() {
                let Some(element) = element else {
                    continue;
                };
                let projected = if element.is_spread {
                    CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(value.clone()),
                            method: "slice".to_string(),
                            optional: false,
                            args: vec![CoreExpr::int(
                                index as i64,
                                self.int_type(),
                                element.expr.span,
                            )],
                        },
                        ty: TypeId::UNKNOWN,
                        span: element.expr.span,
                    }
                } else {
                    CoreExpr {
                        kind: CoreExprKind::IndexGet {
                            object: Box::new(value.clone()),
                            index: Box::new(CoreExpr::int(
                                index as i64,
                                self.int_type(),
                                element.expr.span,
                            )),
                            optional: false,
                        },
                        ty: TypeId::UNKNOWN,
                        span: element.expr.span,
                    }
                };
                if matches!(element.expr.kind, ExprKind::Array(_) | ExprKind::Paren(_))
                    && is_array_assignment_target(&element.expr)
                {
                    self.lower_array_assignment(ctx, &element.expr, projected, out);
                } else {
                    self.lower_assign_to_expr(ctx, &element.expr, projected, out);
                }
            }
            return;
        };
        self.lower_array_assignment(ctx, inner, value, out);
    }

    /// Lowers `yield` / `yield*`. Inside a `match` arm the same syntax
    /// delivers the match result; elsewhere it suspends a generator.
    pub(crate) fn lower_yield(
        &mut self,
        ctx: &mut FnCtx,
        delegate: bool,
        value: &Option<YieldValue>,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let lowered = match value {
            Some(YieldValue::Expr(inner)) => Some(self.lower_expr(ctx, inner)),
            _ => None,
        };
        if let Some(result_local) = ctx.match_result {
            let value = lowered.unwrap_or_else(|| CoreExpr::undefined(TypeId::UNDEFINED, *span));
            return CoreExpr {
                kind: CoreExprKind::BlockExpr {
                    stmts: vec![CoreStmt::Assign {
                        target: CoreTarget::Local(result_local),
                        value,
                    }],
                    tail: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(result_local),
                        ty,
                        span: *span,
                    }),
                },
                ty,
                span: *span,
            };
        }
        CoreExpr {
            kind: CoreExprKind::Yield {
                delegate,
                value: lowered.map(Box::new),
            },
            ty,
            span: *span,
        }
    }

    // ------------------------------------------------------------------
    // Assignment targets
    // ------------------------------------------------------------------

    /// Lowers an assignment target, hoisting member receivers and indices into
    /// temporaries when `hoist` is set so they are evaluated exactly once.
    pub(crate) fn lower_lvalue(
        &mut self,
        ctx: &mut FnCtx,
        expr: &Expr,
        hoist: bool,
        stmts: &mut Vec<CoreStmt>,
    ) -> Option<CoreTarget> {
        match &expr.kind {
            ExprKind::Paren(inner) => self.lower_lvalue(ctx, inner, hoist, stmts),
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_value_symbol(ctx, expr.id, &ident.name)?;
                if let Some(local) = ctx.local_for_symbol(symbol) {
                    return Some(CoreTarget::Local(local));
                }
                if let Some(outer) = ctx.outer_local_for_symbol(symbol) {
                    let local =
                        self.capture_outer(ctx, symbol, &ident.name, outer, TypeId::UNKNOWN);
                    return Some(CoreTarget::Local(local));
                }
                self.global_ids
                    .get(&symbol)
                    .copied()
                    .map(CoreTarget::Global)
            }
            ExprKind::Member {
                object, property, ..
            } => {
                if let Some(global) = self
                    .namespace_member(ctx, object, property)
                    .and_then(|symbol| self.global_ids.get(&symbol).copied())
                {
                    if self.enum_symbol_of_namespace(ctx, object).is_none() {
                        stmts.push(CoreStmt::Expr(self.lower_expr(ctx, object)));
                    }
                    return Some(CoreTarget::Global(global));
                }
                let object_expr = self.lower_expr(ctx, object);
                let object_expr = self.maybe_hoist(ctx, object_expr, hoist, stmts);
                Some(CoreTarget::Member {
                    object: object_expr,
                    member: property.name.clone(),
                })
            }
            ExprKind::Index { object, index, .. } => {
                let object_expr = self.lower_expr(ctx, object);
                let index_expr = self.lower_expr(ctx, index);
                let object_expr = self.maybe_hoist(ctx, object_expr, hoist, stmts);
                let index_expr = self.maybe_hoist(ctx, index_expr, hoist, stmts);
                Some(CoreTarget::Index {
                    object: object_expr,
                    index: index_expr,
                })
            }
            _ => None,
        }
    }

    /// Assigns an already-lowered value to an lvalue expression.
    pub(crate) fn lower_assign_to_expr(
        &mut self,
        ctx: &mut FnCtx,
        target: &Expr,
        value: CoreExpr,
        out: &mut Vec<CoreStmt>,
    ) {
        if let Some(target) = self.lower_lvalue(ctx, target, false, out) {
            out.push(CoreStmt::Assign { target, value });
        } else {
            out.push(CoreStmt::Expr(value));
        }
    }
}

fn is_array_assignment_target(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Array(_) => true,
        ExprKind::Paren(inner) => is_array_assignment_target(inner),
        _ => false,
    }
}
