//! Literal, identifier, array, and template expression lowering.
//!
//! Input: the active lowering state and surface AST nodes.
//! Output: typed Core IR expressions or statements for this responsibility.

use super::helpers::*;
use crate::lower::prelude::*;
use crate::lower::support::*;
use crate::lower::{FnCtx, Lowerer};

impl Lowerer<'_> {
    // ------------------------------------------------------------------
    // Literals and identifiers
    // ------------------------------------------------------------------

    pub(crate) fn lower_literal(&mut self, literal: &Literal, ty: TypeId, span: &Span) -> CoreExpr {
        let value = match &literal.kind {
            LiteralKind::Int(raw) => CoreConst::Int(match parse_int_literal(raw) {
                Some(value) => value,
                None => {
                    self.invalid_numeric_literal(raw, "integer", *span);
                    0
                }
            }),
            LiteralKind::Float(raw) => CoreConst::float(match parse_float_literal(raw) {
                Some(value) => value,
                None => {
                    self.invalid_numeric_literal(raw, "float", *span);
                    0.0
                }
            }),
            LiteralKind::String(raw) => CoreConst::String(decode_string_literal(raw)),
            LiteralKind::Boolean(value) => CoreConst::Bool(*value),
            LiteralKind::Null => CoreConst::Null,
            LiteralKind::Undefined => CoreConst::Undefined,
            LiteralKind::RegExp { pattern, flags } => CoreConst::RegExp {
                pattern: pattern.clone(),
                flags: flags.clone(),
            },
        };
        CoreExpr {
            kind: CoreExprKind::Const(value),
            ty,
            span: *span,
        }
    }

    pub(crate) fn lower_ident(
        &mut self,
        ctx: &mut FnCtx,
        expr: &Expr,
        ident: &Ident,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        if ident.name == "NaN" {
            return float_const(f64::NAN, self.float_type(), span);
        }
        if ident.name == "Infinity" {
            return float_const(f64::INFINITY, self.float_type(), span);
        }
        if ident.name == "undefined" {
            return CoreExpr::undefined(TypeId::UNDEFINED, *span);
        }
        let Some(symbol) = self.resolve_value_symbol(ctx, expr.id, &ident.name) else {
            return CoreExpr::undefined(ty, *span);
        };
        let kind = self.resolve_symbol_value(ctx, symbol, &ident.name, ty);
        CoreExpr {
            kind,
            ty,
            span: *span,
        }
    }

    /// Resolves an identifier to its semantic symbol, preferring lexical
    /// bindings and falling back to the analyzed module scope.
    pub(crate) fn resolve_value_symbol(
        &self,
        ctx: &FnCtx,
        node: tsp_syntax::ast::NodeId,
        name: &str,
    ) -> Option<SymbolId> {
        self.model
            .analysis()
            .value_refs
            .get(&(ctx.module, node))
            .copied()
            .or_else(|| ctx.lookup_name(name))
            .or_else(|| self.lookup_ident_symbol(ctx.module, node, name))
            .map(|symbol| self.implementation_symbol(symbol))
    }

    /// Converts one resolved symbol into the `CoreExprKind` that reads its
    /// value: local, captured local, global, standard builtin, class
    /// reference, function reference, or bare enum variant.
    pub(crate) fn resolve_symbol_value(
        &mut self,
        ctx: &mut FnCtx,
        symbol: SymbolId,
        name: &str,
        ty: TypeId,
    ) -> CoreExprKind {
        if let Some(local) = ctx.local_for_symbol(symbol) {
            return CoreExprKind::Local(local);
        }
        if let Some(outer) = ctx.outer_local_for_symbol(symbol) {
            let local = self.capture_outer(ctx, symbol, name, outer, ty);
            return CoreExprKind::Local(local);
        }
        if let Some(global) = self.global_ids.get(&symbol).copied() {
            return CoreExprKind::Global(global);
        }
        if let Some(kind) = self.std_builtin_for(symbol) {
            return kind;
        }
        if let Some(class_id) = self.class_ids.get(&symbol).copied() {
            return CoreExprKind::ClassRef(class_id);
        }
        let info = self.model.symbols().symbol(symbol);
        if info.kind == SymbolKind::Namespace {
            if let Some(global) = self.namespace_value(symbol) {
                return CoreExprKind::Global(global);
            }
        }
        if info.overloads.len() > 1 && info.kind == SymbolKind::Function {
            if let Some(func) = self.free_overload_selector(symbol) {
                return CoreExprKind::FuncRef(func);
            }
        }
        if let Some(func) = self.function_for_symbol(symbol) {
            return CoreExprKind::FuncRef(func);
        }
        if let Some((enum_id, variant)) = self.enum_variant_ids.get(&symbol).copied() {
            return CoreExprKind::MakeEnum {
                enum_id,
                variant,
                payload: Vec::new(),
            };
        }
        CoreExprKind::Const(CoreConst::Undefined)
    }

    /// Registers one captured outer binding on the closure currently lowering.
    pub(crate) fn capture_outer(
        &mut self,
        ctx: &mut FnCtx,
        symbol: SymbolId,
        name: &str,
        outer_local: LocalId,
        fallback_ty: TypeId,
    ) -> LocalId {
        let local = ctx.new_local();
        ctx.locals.insert(symbol, local);
        let info = self.model.symbols().symbol(symbol);
        let ty = self
            .model
            .type_of_symbol(symbol)
            .filter(|ty| *ty != TypeId::UNKNOWN)
            .unwrap_or(fallback_ty);
        let mutable = matches!(
            info.kind,
            SymbolKind::Variable(VariableKind::Let) | SymbolKind::Parameter
        );
        ctx.captures.push(CoreCapture {
            local,
            name: name.to_string(),
            ty,
            mutable,
        });
        ctx.capture_outer.push(outer_local);
        local
    }

    pub(crate) fn function_for_symbol(&self, symbol: SymbolId) -> Option<FuncId> {
        if let Some(func) = self.func_overloads.get(&(symbol, 0)) {
            return Some(*func);
        }
        self.program
            .functions
            .iter()
            .find(|func| func.symbol == Some(symbol))
            .map(|func| func.id)
    }

    // ------------------------------------------------------------------
    // Arrays and templates
    // ------------------------------------------------------------------

    pub(crate) fn lower_array_literal(
        &mut self,
        ctx: &mut FnCtx,
        elements: &[Option<ArrayElement>],
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let has_spread = elements.iter().flatten().any(|element| element.is_spread);
        if !has_spread {
            let lowered = elements
                .iter()
                .map(|element| match element {
                    Some(element) => self.lower_expr(ctx, &element.expr),
                    None => CoreExpr::undefined(TypeId::UNDEFINED, *span),
                })
                .collect();
            return CoreExpr {
                kind: CoreExprKind::MakeArray(lowered),
                ty,
                span: *span,
            };
        }
        let mut chunk: Vec<CoreExpr> = Vec::new();
        let mut acc: Option<CoreExpr> = None;
        for element in elements {
            let Some(element) = element else {
                chunk.push(CoreExpr::undefined(TypeId::UNDEFINED, *span));
                continue;
            };
            let value = self.lower_expr(ctx, &element.expr);
            if element.is_spread {
                if !chunk.is_empty() {
                    let literal = CoreExpr {
                        kind: CoreExprKind::MakeArray(std::mem::take(&mut chunk)),
                        ty,
                        span: *span,
                    };
                    acc = Some(concat_into(acc, literal, ty, span));
                }
                let value = if self.is_string_type(value.ty) {
                    CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(value),
                            method: "split".to_string(),
                            optional: false,
                            args: vec![CoreExpr {
                                kind: CoreExprKind::Const(CoreConst::String(String::new())),
                                ty: self.string_type(),
                                span: *span,
                            }],
                        },
                        ty,
                        span: *span,
                    }
                } else {
                    value
                };
                acc = Some(concat_into(acc, value, ty, span));
            } else {
                chunk.push(value);
            }
        }
        if !chunk.is_empty() {
            let literal = CoreExpr {
                kind: CoreExprKind::MakeArray(chunk),
                ty,
                span: *span,
            };
            acc = Some(concat_into(acc, literal, ty, span));
        }
        acc.unwrap_or_else(|| CoreExpr {
            kind: CoreExprKind::MakeArray(Vec::new()),
            ty,
            span: *span,
        })
    }

    pub(crate) fn lower_template(
        &mut self,
        ctx: &mut FnCtx,
        template: &TemplateExpr,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let string_ty = self.string_type();
        let mut raw_strings: Vec<CoreExpr> = Vec::new();
        let mut values: Vec<CoreExpr> = Vec::new();
        let mut pieces: Vec<CoreExpr> = Vec::new();
        for part in &template.parts {
            match part {
                TemplatePart::Raw(raw) => {
                    let text = unescape_text(self.source_text(raw));
                    let piece = CoreExpr {
                        kind: CoreExprKind::Const(CoreConst::String(text)),
                        ty: string_ty,
                        span: *raw,
                    };
                    raw_strings.push(piece.clone());
                    pieces.push(piece);
                }
                TemplatePart::Interpolation(interpolation) => {
                    let value = self.lower_expr(ctx, &interpolation.expr);
                    values.push(value.clone());
                    pieces.push(value);
                }
            }
        }
        if let Some(tag) = &template.tag {
            let callee = self.lower_expr(ctx, tag);
            let mut args = vec![CoreExpr {
                kind: CoreExprKind::MakeArray(raw_strings),
                ty: TypeId::UNKNOWN,
                span: *span,
            }];
            args.extend(values);
            return CoreExpr {
                kind: CoreExprKind::Call {
                    callee: Box::new(callee),
                    args,
                },
                ty,
                span: *span,
            };
        }
        let candidate = if let Some((first, rest)) = pieces.split_first() {
            let first = if self.is_string_type(first.ty) {
                first.clone()
            } else {
                to_string_expr(first.clone(), string_ty, span)
            };
            rest.iter().fold(first, |left, piece| {
                let piece = if self.is_string_type(piece.ty) {
                    piece.clone()
                } else {
                    to_string_expr(piece.clone(), string_ty, span)
                };
                CoreExpr {
                    kind: CoreExprKind::Binary {
                        op: CoreBinaryOp::StringConcat,
                        left: Box::new(left),
                        right: Box::new(piece),
                    },
                    ty: string_ty,
                    span: *span,
                }
            })
        } else {
            CoreExpr {
                kind: CoreExprKind::Const(CoreConst::String(String::new())),
                ty: string_ty,
                span: *span,
            }
        };

        CoreExpr { ty, ..candidate }
    }
}
