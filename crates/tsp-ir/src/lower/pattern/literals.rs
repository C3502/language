//! Literal, float, and array pattern lowering.
//!
//! Input: the active lowering state, a match scrutinee, and surface patterns.
//! Output: Core IR expressions and statements for this pattern responsibility.

use crate::lower::prelude::*;
use crate::lower::support::*;
use crate::lower::{FnCtx, Lowerer};

impl Lowerer<'_> {
    /// Converts a literal pattern to a core constant and its exact type.
    pub(crate) fn literal_pattern_value(&mut self, literal: &Literal) -> (CoreConst, TypeId) {
        match &literal.kind {
            LiteralKind::Int(raw) => {
                let value = match parse_int_literal(raw) {
                    Some(value) => value,
                    None => {
                        self.invalid_numeric_literal(raw, "integer", literal.span);
                        0
                    }
                };
                (CoreConst::Int(value), self.int_type())
            }
            LiteralKind::Float(raw) => {
                let value = match parse_float_literal(raw) {
                    Some(value) => value,
                    None => {
                        self.invalid_numeric_literal(raw, "float", literal.span);
                        0.0
                    }
                };
                (CoreConst::float(value), self.float_type())
            }
            LiteralKind::String(raw) => (
                CoreConst::String(decode_string_literal(raw)),
                self.string_type(),
            ),
            LiteralKind::Boolean(value) => (CoreConst::Bool(*value), self.bool_type()),
            LiteralKind::RegExp { pattern, flags } => (
                CoreConst::RegExp {
                    pattern: pattern.clone(),
                    flags: flags.clone(),
                },
                self.string_type(),
            ),
            LiteralKind::Null => (CoreConst::Null, TypeId::NULL),
            LiteralKind::Undefined => (CoreConst::Undefined, TypeId::UNDEFINED),
        }
    }

    /// Lowers `NaN`, `Infinity`, and `-Infinity` patterns with SameValueZero
    /// semantics: `NaN` matches itself and no numeric conversion is applied.
    pub(crate) fn lower_float_pattern(
        &self,
        constant: &FloatConstant,
        value: &CoreExpr,
        span: Span,
    ) -> CoreExpr {
        let bool_ty = self.bool_type();
        if matches!(constant, FloatConstant::NaN) {
            return CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::Ne,
                    left: Box::new(value.clone()),
                    right: Box::new(value.clone()),
                },
                ty: bool_ty,
                span,
            };
        }
        let float = match constant {
            FloatConstant::Infinity => f64::INFINITY,
            FloatConstant::NegInfinity => f64::NEG_INFINITY,
            // `NaN` patterns returned above; fall back to `NaN` so equality is
            // never true for a non-`NaN` value if this arm is ever reached.
            FloatConstant::NaN => f64::NAN,
        };
        CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Eq,
                left: Box::new(value.clone()),
                right: Box::new(CoreExpr {
                    kind: CoreExprKind::Const(CoreConst::float(float)),
                    ty: self.float_type(),
                    span,
                }),
            },
            ty: bool_ty,
            span,
        }
    }

    /// Lowers an array pattern: exact length unless a rest pattern is present,
    /// then each nested element and the `slice`-bound rest.
    pub(crate) fn lower_array_pattern(
        &mut self,
        ctx: &mut FnCtx,
        elements: &[Option<Pattern>],
        rest: Option<&Pattern>,
        value: &CoreExpr,
        bindings: &mut Vec<CoreStmt>,
        span: Span,
    ) -> CoreExpr {
        let bool_ty = self.bool_type();
        let int_ty = self.int_type();
        let length = CoreExpr {
            kind: CoreExprKind::MemberGet {
                object: Box::new(value.clone()),
                member: "length".to_string(),
                optional: false,
            },
            ty: int_ty,
            span,
        };
        let expected = elements.len() as i64;
        let mut test = CoreExpr {
            kind: CoreExprKind::Binary {
                op: if rest.is_some() {
                    CoreBinaryOp::Ge
                } else {
                    CoreBinaryOp::Eq
                },
                left: Box::new(length),
                right: Box::new(CoreExpr::int(expected, int_ty, span)),
            },
            ty: bool_ty,
            span,
        };
        for (index, element) in elements.iter().enumerate() {
            let Some(element) = element else {
                continue;
            };
            let element_value = CoreExpr {
                kind: CoreExprKind::IndexGet {
                    object: Box::new(value.clone()),
                    index: Box::new(CoreExpr::int(index as i64, int_ty, span)),
                    optional: false,
                },
                ty: TypeId::UNKNOWN,
                span: element.span,
            };
            let element_test = self.lower_pattern_inner(ctx, element, &element_value, bindings);
            test = CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(test),
                    right: Box::new(element_test),
                },
                ty: bool_ty,
                span,
            };
        }
        if let Some(rest) = rest {
            let rest_value = CoreExpr {
                kind: CoreExprKind::CallMethod {
                    object: Box::new(value.clone()),
                    method: "slice".to_string(),
                    optional: false,
                    args: vec![CoreExpr::int(expected, int_ty, span)],
                },
                ty: TypeId::UNKNOWN,
                span: rest.span,
            };
            let rest_test = self.lower_pattern_inner(ctx, rest, &rest_value, bindings);
            test = CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(test),
                    right: Box::new(rest_test),
                },
                ty: bool_ty,
                span,
            };
        }
        test
    }
}
