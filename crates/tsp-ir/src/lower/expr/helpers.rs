//! Small shared constructors used while lowering expressions.
//!
//! Input: typed operands and source spans.
//! Output: Core IR expressions for floats, conversions, concatenation, and
//! operator/type selection.

use crate::lower::prelude::*;

/// Builds a float constant expression from a host `f64`.
pub(crate) fn float_const(value: f64, ty: TypeId, span: &Span) -> CoreExpr {
    CoreExpr {
        kind: CoreExprKind::Const(CoreConst::float(value)),
        ty,
        span: *span,
    }
}

/// Coerces an expression to a string when a template interpolation is not
/// already a string.
pub(crate) fn to_string_expr(expr: CoreExpr, string_ty: TypeId, span: &Span) -> CoreExpr {
    let span = if expr.span.source == span.source {
        expr.span
    } else {
        *span
    };
    CoreExpr {
        kind: CoreExprKind::Binary {
            op: CoreBinaryOp::StringConcat,
            left: Box::new(CoreExpr {
                kind: CoreExprKind::Const(CoreConst::String(String::new())),
                ty: string_ty,
                span,
            }),
            right: Box::new(expr),
        },
        ty: string_ty,
        span,
    }
}

/// Concatenates two array-valued expressions.
pub(crate) fn concat_into(
    acc: Option<CoreExpr>,
    part: CoreExpr,
    ty: TypeId,
    span: &Span,
) -> CoreExpr {
    match acc {
        None => part,
        Some(left) => CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(left),
                method: "concat".to_string(),
                optional: false,
                args: vec![part],
            },
            ty,
            span: *span,
        },
    }
}

/// Builds the expression that reads back the current value of a target.
pub(crate) fn lvalue_read(target: &CoreTarget, ty: TypeId, span: &Span) -> CoreExpr {
    match target {
        CoreTarget::Local(local) => CoreExpr {
            kind: CoreExprKind::Local(*local),
            ty,
            span: *span,
        },
        CoreTarget::Global(global) => CoreExpr {
            kind: CoreExprKind::Global(*global),
            ty,
            span: *span,
        },
        CoreTarget::Member { object, member } => CoreExpr {
            kind: CoreExprKind::MemberGet {
                object: Box::new(object.clone()),
                member: member.clone(),
                optional: false,
            },
            ty,
            span: *span,
        },
        CoreTarget::Index { object, index } => CoreExpr {
            kind: CoreExprKind::IndexGet {
                object: Box::new(object.clone()),
                index: Box::new(index.clone()),
                optional: false,
            },
            ty,
            span: *span,
        },
    }
}

/// Maps a compound assignment operator to its underlying binary operator.
pub(crate) fn compound_binary_op(op: AssignOp) -> BinaryOp {
    match op {
        AssignOp::AddAssign => BinaryOp::Add,
        AssignOp::SubtractAssign => BinaryOp::Subtract,
        AssignOp::MultiplyAssign => BinaryOp::Multiply,
        AssignOp::DivideAssign => BinaryOp::Divide,
        AssignOp::RemainderAssign => BinaryOp::Remainder,
        AssignOp::ExponentAssign => BinaryOp::Exponent,
        AssignOp::ShiftLeftAssign => BinaryOp::ShiftLeft,
        AssignOp::ShiftRightAssign => BinaryOp::ShiftRight,
        AssignOp::ShiftRightUnsignedAssign => BinaryOp::ShiftRightUnsigned,
        AssignOp::BitwiseAndAssign => BinaryOp::BitwiseAnd,
        AssignOp::BitwiseOrAssign => BinaryOp::BitwiseOr,
        AssignOp::BitwiseXorAssign => BinaryOp::BitwiseXor,
        AssignOp::LogicalAndAssign => BinaryOp::LogicalAnd,
        AssignOp::LogicalOrAssign => BinaryOp::LogicalOr,
        AssignOp::NullishAssign => BinaryOp::NullishCoalescing,
        AssignOp::Assign => BinaryOp::Add,
    }
}

/// Builds `value == null || value == undefined`.
pub(crate) fn nullish_condition(value: &CoreExpr, bool_ty: TypeId, span: &Span) -> CoreExpr {
    let test = |constant: CoreConst, ty: TypeId| CoreExpr {
        kind: CoreExprKind::Binary {
            op: CoreBinaryOp::Eq,
            left: Box::new(value.clone()),
            right: Box::new(CoreExpr {
                kind: CoreExprKind::Const(constant),
                ty,
                span: *span,
            }),
        },
        ty: bool_ty,
        span: *span,
    };
    CoreExpr {
        kind: CoreExprKind::Binary {
            op: CoreBinaryOp::LogicalOr,
            left: Box::new(test(CoreConst::Null, TypeId::NULL)),
            right: Box::new(test(CoreConst::Undefined, TypeId::UNDEFINED)),
        },
        ty: bool_ty,
        span: *span,
    }
}

/// Prefers an inferred type, falling back to the analyzed type and finally a
/// default type when both are unknown.
pub(crate) fn effective_type(candidate: TypeId, fallback: TypeId, default: TypeId) -> TypeId {
    if candidate != TypeId::UNKNOWN && candidate != TypeId::ERROR {
        return candidate;
    }
    if fallback != TypeId::UNKNOWN && fallback != TypeId::ERROR {
        return fallback;
    }
    default
}
