//! Unary, update, binary, and protocol operator lowering.
//!
//! Input: the active lowering state and surface AST nodes.
//! Output: typed Core IR expressions or statements for this responsibility.

use super::helpers::*;
use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};

/// One update expression together with its lowering context.
pub(super) struct UpdateSite<'a> {
    pub(super) ctx: &'a mut FnCtx,
    pub(super) expr: &'a Expr,
    pub(super) op: UpdateOp,
    pub(super) prefix: bool,
    pub(super) operand: &'a Expr,
    pub(super) ty: TypeId,
    pub(super) span: &'a Span,
}

/// One binary expression together with its lowering context.
pub(super) struct BinarySite<'a> {
    pub(super) ctx: &'a mut FnCtx,
    pub(super) expr: &'a Expr,
    pub(super) op: BinaryOp,
    pub(super) left: &'a Expr,
    pub(super) right: &'a Expr,
    pub(super) ty: TypeId,
    pub(super) span: &'a Span,
}

/// One protocol-dispatched binary operation with already-lowered operands.
struct ProtocolBinarySite<'a> {
    ctx: &'a mut FnCtx,
    op: BinaryOp,
    method: String,
    left: CoreExpr,
    right: CoreExpr,
    ty: TypeId,
    span: &'a Span,
}

impl Lowerer<'_> {
    // ------------------------------------------------------------------
    // Unary, update, binary, and assignment operators
    // ------------------------------------------------------------------

    pub(crate) fn operator_protocol_method(&self, module: ModuleId, expr: &Expr) -> Option<String> {
        match self.model.resolved_call(module, expr.id) {
            Some(ResolvedCall::OperatorProtocol { method, .. }) => Some(method.clone()),
            _ => None,
        }
    }

    pub(crate) fn lower_unary(
        &mut self,
        ctx: &mut FnCtx,
        expr: &Expr,
        op: UnaryOp,
        operand: &Expr,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        // Treat `-<integer literal>` as one unit so `i64::MIN` is representable.
        if op == UnaryOp::Minus && self.operator_protocol_method(ctx.module, expr).is_none() {
            if let ExprKind::Literal(literal) = &operand.kind {
                if let LiteralKind::Int(raw) = &literal.kind {
                    if let Some(value) = crate::lower::support::parse_signed_int_literal(raw, true)
                    {
                        return CoreExpr {
                            kind: CoreExprKind::Const(CoreConst::Int(value)),
                            ty,
                            span: *span,
                        };
                    }
                }
            }
        }
        let value = self.lower_expr(ctx, operand);
        if let Some(method) = self.operator_protocol_method(ctx.module, expr) {
            return CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(value),
                    method,
                    optional: false,
                    args: Vec::new(),
                },
                ty,
                span: *span,
            };
        }
        let operand_ty = effective_type(
            value.ty,
            self.expr_type(ctx.module, operand),
            self.int_type(),
        );
        let kind = match op {
            UnaryOp::Plus => return value,
            UnaryOp::Minus => {
                if self.is_float_type(operand_ty) {
                    CoreExprKind::Unary {
                        op: CoreUnaryOp::FloatNeg,
                        operand: Box::new(value),
                    }
                } else {
                    CoreExprKind::Unary {
                        op: CoreUnaryOp::IntNeg,
                        operand: Box::new(value),
                    }
                }
            }
            UnaryOp::Not => CoreExprKind::Unary {
                op: CoreUnaryOp::BoolNot,
                operand: Box::new(value),
            },
            UnaryOp::BitwiseNot => CoreExprKind::Unary {
                op: CoreUnaryOp::IntBitNot,
                operand: Box::new(value),
            },
        };
        CoreExpr {
            kind,
            ty,
            span: *span,
        }
    }

    /// Lowers `x++`/`--x` into read-modify-write over the left-hand location.
    pub(super) fn lower_update(&mut self, site: UpdateSite<'_>) -> CoreExpr {
        let UpdateSite {
            ctx,
            expr,
            op,
            prefix,
            operand,
            ty,
            span,
        } = site;
        let mut stmts = Vec::new();
        let Some(target) = self.lower_lvalue(ctx, operand, true, &mut stmts) else {
            return CoreExpr::undefined(ty, *span);
        };
        let old_local = ctx.new_local();
        stmts.push(CoreStmt::Let {
            local: old_local,
            name: "$old".to_string(),
            mutable: false,
            ty,
            init: Some(lvalue_read(&target, ty, span)),
        });
        let old_value = CoreExpr {
            kind: CoreExprKind::Local(old_local),
            ty,
            span: *span,
        };
        let is_float = self.is_float_type(ty);
        let one = if is_float {
            float_const(1.0, self.float_type(), span)
        } else {
            CoreExpr::int(1, self.int_type(), *span)
        };
        let updated = match self.operator_protocol_method(ctx.module, expr) {
            Some(method) => CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(old_value.clone()),
                    method,
                    optional: false,
                    args: vec![one],
                },
                ty,
                span: *span,
            },
            None => {
                let core_op = match (op, is_float) {
                    (UpdateOp::Increment, false) => CoreBinaryOp::IntAdd,
                    (UpdateOp::Increment, true) => CoreBinaryOp::FloatAdd,
                    (UpdateOp::Decrement, false) => CoreBinaryOp::IntSub,
                    (UpdateOp::Decrement, true) => CoreBinaryOp::FloatSub,
                };
                CoreExpr {
                    kind: CoreExprKind::Binary {
                        op: core_op,
                        left: Box::new(old_value.clone()),
                        right: Box::new(one),
                    },
                    ty,
                    span: *span,
                }
            }
        };
        let new_local = ctx.new_local();
        stmts.push(CoreStmt::Let {
            local: new_local,
            name: "$updated".to_string(),
            mutable: false,
            ty,
            init: Some(updated),
        });
        let new_value = CoreExpr {
            kind: CoreExprKind::Local(new_local),
            ty,
            span: *span,
        };
        stmts.push(CoreStmt::Assign {
            target,
            value: new_value.clone(),
        });
        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(if prefix { new_value } else { old_value }),
            },
            ty,
            span: *span,
        }
    }

    pub(super) fn lower_binary(&mut self, site: BinarySite<'_>) -> CoreExpr {
        let BinarySite {
            ctx,
            expr,
            op,
            left,
            right,
            ty,
            span,
        } = site;
        let left_value = self.lower_expr(ctx, left);
        let right_value = self.lower_expr(ctx, right);
        if let Some(method) = self.operator_protocol_method(ctx.module, expr) {
            return self.lower_protocol_binary(ProtocolBinarySite {
                ctx,
                op,
                method,
                left: left_value,
                right: right_value,
                ty,
                span,
            });
        }
        let left_ty = effective_type(
            left_value.ty,
            self.expr_type(ctx.module, left),
            self.int_type(),
        );
        let right_ty = effective_type(
            right_value.ty,
            self.expr_type(ctx.module, right),
            self.int_type(),
        );
        let core_op = self.binary_op(op, left_ty, right_ty);
        CoreExpr {
            kind: CoreExprKind::Binary {
                op: core_op,
                left: Box::new(left_value),
                right: Box::new(right_value),
            },
            ty,
            span: *span,
        }
    }

    /// Lowers a binary operator dispatched to a fixed `std/operator` protocol.
    fn lower_protocol_binary(&mut self, site: ProtocolBinarySite<'_>) -> CoreExpr {
        let ProtocolBinarySite {
            ctx,
            op,
            method,
            left,
            right,
            ty,
            span,
        } = site;
        let bool_ty = self.bool_type();
        if method == "equals" {
            let call = CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(left),
                    method,
                    optional: false,
                    args: vec![right],
                },
                ty: bool_ty,
                span: *span,
            };
            return match op {
                BinaryOp::NotEqual | BinaryOp::StrictNotEqual => CoreExpr {
                    kind: CoreExprKind::Unary {
                        op: CoreUnaryOp::BoolNot,
                        operand: Box::new(call),
                    },
                    ty: bool_ty,
                    span: *span,
                },
                _ => call,
            };
        }
        let comparison = matches!(
            op,
            BinaryOp::LessThan
                | BinaryOp::LessThanOrEqual
                | BinaryOp::GreaterThan
                | BinaryOp::GreaterThanOrEqual
        );
        if method == "compareTo" && comparison {
            let order = ctx.new_local();
            let call = CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(left),
                    method,
                    optional: false,
                    args: vec![right],
                },
                ty: TypeId::UNKNOWN,
                span: *span,
            };
            let tag = CoreExpr {
                kind: CoreExprKind::EnumTag(Box::new(CoreExpr {
                    kind: CoreExprKind::Local(order),
                    ty: TypeId::UNKNOWN,
                    span: *span,
                })),
                ty: self.int_type(),
                span: *span,
            };
            let test = self.ordering_test(op, tag, span);
            return CoreExpr {
                kind: CoreExprKind::BlockExpr {
                    stmts: vec![CoreStmt::Let {
                        local: order,
                        name: "$ordering".to_string(),
                        mutable: false,
                        ty: TypeId::UNKNOWN,
                        init: Some(call),
                    }],
                    tail: Box::new(test),
                },
                ty: bool_ty,
                span: *span,
            };
        }
        CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(left),
                method,
                optional: false,
                args: vec![right],
            },
            ty,
            span: *span,
        }
    }

    /// Builds a boolean test over an `Ordering` tag
    /// (`Less = 0`, `Equal = 1`, `Greater = 2`, `Unordered = 3`).
    pub(crate) fn ordering_test(&self, op: BinaryOp, tag: CoreExpr, span: &Span) -> CoreExpr {
        let int_ty = self.int_type();
        let bool_ty = self.bool_type();
        let compare = |op: CoreBinaryOp, value: i64| CoreExpr {
            kind: CoreExprKind::Binary {
                op,
                left: Box::new(tag.clone()),
                right: Box::new(CoreExpr::int(value, int_ty, *span)),
            },
            ty: bool_ty,
            span: *span,
        };
        match op {
            BinaryOp::LessThan => compare(CoreBinaryOp::Eq, 0),
            BinaryOp::LessThanOrEqual => compare(CoreBinaryOp::Le, 1),
            BinaryOp::GreaterThan => compare(CoreBinaryOp::Eq, 2),
            _ => CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(compare(CoreBinaryOp::Ge, 1)),
                    right: Box::new(compare(CoreBinaryOp::Le, 2)),
                },
                ty: bool_ty,
                span: *span,
            },
        }
    }

    pub(crate) fn binary_op(
        &self,
        op: BinaryOp,
        left_ty: TypeId,
        right_ty: TypeId,
    ) -> CoreBinaryOp {
        let float = self.is_float_type(left_ty) || self.is_float_type(right_ty);
        let string = self.is_string_type(left_ty) || self.is_string_type(right_ty);
        match op {
            BinaryOp::LogicalAnd => CoreBinaryOp::LogicalAnd,
            BinaryOp::LogicalOr => CoreBinaryOp::LogicalOr,
            BinaryOp::NullishCoalescing => CoreBinaryOp::NullishCoalesce,
            BinaryOp::Equal | BinaryOp::StrictEqual => CoreBinaryOp::Eq,
            BinaryOp::NotEqual | BinaryOp::StrictNotEqual => CoreBinaryOp::Ne,
            BinaryOp::LessThan => CoreBinaryOp::Lt,
            BinaryOp::LessThanOrEqual => CoreBinaryOp::Le,
            BinaryOp::GreaterThan => CoreBinaryOp::Gt,
            BinaryOp::GreaterThanOrEqual => CoreBinaryOp::Ge,
            BinaryOp::Add if string => CoreBinaryOp::StringConcat,
            BinaryOp::Add if float => CoreBinaryOp::FloatAdd,
            BinaryOp::Add => CoreBinaryOp::IntAdd,
            BinaryOp::Subtract if float => CoreBinaryOp::FloatSub,
            BinaryOp::Subtract => CoreBinaryOp::IntSub,
            BinaryOp::Multiply if float => CoreBinaryOp::FloatMul,
            BinaryOp::Multiply => CoreBinaryOp::IntMul,
            BinaryOp::Divide if float => CoreBinaryOp::FloatDiv,
            BinaryOp::Divide => CoreBinaryOp::IntDiv,
            BinaryOp::Remainder if float => CoreBinaryOp::FloatRem,
            BinaryOp::Remainder => CoreBinaryOp::IntRem,
            BinaryOp::Exponent if float => CoreBinaryOp::FloatPow,
            BinaryOp::Exponent => CoreBinaryOp::IntPow,
            BinaryOp::BitwiseAnd => CoreBinaryOp::IntBitAnd,
            BinaryOp::BitwiseOr => CoreBinaryOp::IntBitOr,
            BinaryOp::BitwiseXor => CoreBinaryOp::IntBitXor,
            BinaryOp::ShiftLeft => CoreBinaryOp::IntShl,
            BinaryOp::ShiftRight => CoreBinaryOp::IntShr,
            BinaryOp::ShiftRightUnsigned => CoreBinaryOp::IntUshr,
        }
    }
}
