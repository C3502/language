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
}

fn pattern_span(pattern: &BindingPattern) -> &Span {
    match pattern {
        BindingPattern::Ident { span, .. } | BindingPattern::Array { span, .. } => span,
    }
}

/// Parses a raw integer literal (without a leading minus sign).
pub(crate) fn parse_int_literal(raw: &str) -> Option<i64> {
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
    i64::from_str_radix(digits, radix).ok()
}

/// Parses a raw float literal.
pub(crate) fn parse_float_literal(raw: &str) -> f64 {
    let text = raw.replace('_', "");
    text.parse::<f64>().unwrap_or(0.0)
}

/// Decodes a quoted string literal, accepting single and double quotes.
pub(crate) fn decode_string_literal(raw: &str) -> String {
    let trimmed = raw.trim();
    let inner = if trimmed.len() >= 2 {
        let first = trimmed.as_bytes()[0];
        let last = trimmed.as_bytes()[trimmed.len() - 1];
        if (first == b'"' || first == b'\'' || first == b'`') && first == last {
            &trimmed[1..trimmed.len() - 1]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    unescape_text(inner)
}

/// Decodes common escape sequences in a string or template fragment.
pub(crate) fn unescape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(next) = chars.next() else {
            out.push('\\');
            break;
        };
        match next {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '`' => out.push('`'),
            'x' => {
                let mut hex = String::new();
                for _ in 0..2 {
                    if let Some(c) = chars.next() {
                        hex.push(c);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                }
            }
            'u' => {
                let mut hex = String::new();
                if chars.peek() == Some(&'{') {
                    chars.next();
                    for c in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                        hex.push(c);
                    }
                } else {
                    for _ in 0..4 {
                        if let Some(c) = chars.next() {
                            hex.push(c);
                        }
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                }
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// Extension helper for runtime type descriptions.
pub(crate) trait OrUnknown {
    fn or_unknown(self, _parts: usize) -> Self;
}

impl OrUnknown for RuntimeTypeDesc {
    fn or_unknown(self, _parts: usize) -> Self {
        self
    }
}
