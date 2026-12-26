//! Dispose helpers, parameter lowering, and literal decoding support.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::{FnCtx, Lowerer};

impl Lowerer<'_> {
    pub(crate) fn dispose_stmt(&self, value: CoreExpr, is_await: bool, span: Span) -> CoreStmt {
        let call = CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(value.clone()),
                method: "dispose".to_string(),
                optional: false,
                args: Vec::new(),
            },
            ty: TypeId::UNKNOWN,
            span,
        };
        let dispose_expr = if is_await {
            CoreExpr {
                kind: CoreExprKind::Await(Box::new(call)),
                ty: TypeId::UNKNOWN,
                span,
            }
        } else {
            call
        };
        let not_null = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Ne,
                left: Box::new(value.clone()),
                right: Box::new(CoreExpr {
                    kind: CoreExprKind::Const(CoreConst::Null),
                    ty: TypeId::NULL,
                    span,
                }),
            },
            ty: self.bool_type(),
            span,
        };
        let not_undefined = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Ne,
                left: Box::new(value),
                right: Box::new(CoreExpr {
                    kind: CoreExprKind::Const(CoreConst::Undefined),
                    ty: TypeId::UNDEFINED,
                    span,
                }),
            },
            ty: self.bool_type(),
            span,
        };
        let cond = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::LogicalAnd,
                left: Box::new(not_null),
                right: Box::new(not_undefined),
            },
            ty: self.bool_type(),
            span,
        };
        CoreStmt::If {
            cond,
            then_branch: vec![CoreStmt::Expr(dispose_expr)],
            else_branch: Vec::new(),
        }
    }

    /// Lowers a parameter list, returning core parameters and prologue
    /// statements for destructured parameter patterns.
    pub(crate) fn lower_params(
        &mut self,
        ctx: &mut FnCtx,
        params: &[Parameter],
    ) -> (Vec<CoreParam>, Vec<CoreStmt>) {
        let mut core_params = Vec::new();
        let mut prologue = Vec::new();
        for (index, param) in params.iter().enumerate() {
            match &param.pattern {
                BindingPattern::Ident { name, .. } => {
                    let symbol = self.symbol_at_span(ctx.module, name.span);
                    let local = if let Some(symbol) = symbol {
                        let local = ctx.alloc_symbol_local(symbol);
                        ctx.bind_name(name.name.clone(), symbol);
                        local
                    } else {
                        ctx.new_local()
                    };
                    let ty = symbol
                        .and_then(|symbol| self.model.type_of_symbol(symbol))
                        .unwrap_or(TypeId::UNKNOWN);
                    let default = param
                        .default
                        .as_ref()
                        .map(|expr| self.lower_expr(ctx, expr));
                    core_params.push(CoreParam {
                        local,
                        name: name.name.clone(),
                        ty,
                        is_optional: param.is_optional,
                        is_rest: param.is_rest,
                        default,
                    });
                }
                pattern @ BindingPattern::Array { .. } => {
                    let temp = ctx.new_local();
                    let ty = self
                        .symbol_at_span(ctx.module, *pattern_span(pattern))
                        .and_then(|symbol| self.model.type_of_symbol(symbol))
                        .unwrap_or(TypeId::UNKNOWN);
                    let default = param
                        .default
                        .as_ref()
                        .map(|expr| self.lower_expr(ctx, expr));
                    core_params.push(CoreParam {
                        local: temp,
                        name: format!("$param{index}"),
                        ty,
                        is_optional: param.is_optional,
                        is_rest: param.is_rest,
                        default,
                    });
                    let value = CoreExpr {
                        kind: CoreExprKind::Local(temp),
                        ty,
                        span: param.span,
                    };
                    let _ = self.lower_binding_pattern(ctx, pattern, value, true, &mut prologue);
                }
            }
        }
        (core_params, prologue)
    }

    /// Reports a numeric literal token whose text cannot be parsed into a Core
    /// IR constant. The caller substitutes a zero constant so lowering can
    /// continue, but the malformed source is never silently accepted.
    pub(crate) fn invalid_numeric_literal(&mut self, raw: &str, kind: &str, span: Span) {
        self.program.diagnostics.push(
            tsp_diagnostics::Diagnostic::error(format!(
                "cannot lower malformed {kind} literal `{raw}`"
            ))
            .with_code("E5006")
            .with_primary(span, "malformed numeric literal"),
        );
    }
}

fn pattern_span(pattern: &BindingPattern) -> &Span {
    match pattern {
        BindingPattern::Ident { span, .. } | BindingPattern::Array { span, .. } => span,
    }
}

/// Parses a raw unsigned integer magnitude, optionally applying a leading
/// minus sign. The magnitude `i64::MAX + 1` is accepted only when negated so
/// that `-9223372036854775808` lowers to `i64::MIN` without an overflow error.
pub(crate) fn parse_signed_int_literal(raw: &str, negated: bool) -> Option<i64> {
    let text = raw.replace('_', "");
    let (radix, digits) =
        if let Some(rest) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            (16, rest)
        } else if let Some(rest) = text.strip_prefix("0o").or_else(|| text.strip_prefix("0O")) {
            (8, rest)
        } else if let Some(rest) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
            (2, rest)
        } else {
            (10, text.as_str())
        };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negated {
        if magnitude == (i64::MAX as u128) + 1 {
            Some(i64::MIN)
        } else if magnitude <= i64::MAX as u128 {
            Some(-(magnitude as i64))
        } else {
            None
        }
    } else if magnitude <= i64::MAX as u128 {
        Some(magnitude as i64)
    } else {
        None
    }
}

/// Parses a raw integer literal, accepting an optional leading sign.
pub(crate) fn parse_int_literal(raw: &str) -> Option<i64> {
    let text = raw.replace('_', "");
    if let Some(digits) = text.strip_prefix('-') {
        parse_signed_int_literal(digits, true)
    } else if let Some(digits) = text.strip_prefix('+') {
        parse_signed_int_literal(digits, false)
    } else {
        parse_signed_int_literal(&text, false)
    }
}

/// Parses a raw float literal, returning `None` for malformed input.
pub(crate) fn parse_float_literal(raw: &str) -> Option<f64> {
    let text = raw.replace('_', "");
    text.parse::<f64>().ok()
}

pub(crate) use tsp_syntax::{decode_string_literal, decode_template_text as unescape_text};

/// Extension helper for runtime type descriptions.
pub(crate) trait OrUnknown {
    fn or_unknown(self, _parts: usize) -> Self;
}

impl OrUnknown for RuntimeTypeDesc {
    fn or_unknown(self, _parts: usize) -> Self {
        self
    }
}
