//! Expression lowering: surface expressions -> typed Core IR expressions.
//!
//! Input: an analyzed AST expression and the active [`FnCtx`].
//! Output: a [`CoreExpr`] in which operators, calls, constructors, arrow
//! functions, trailing closures, template literals, and assignments have been
//! desugared into the explicit forms declared by `crate::ir`.

use super::prelude::*;
use super::{FnCtx, Lowerer};

impl Lowerer<'_> {
    /// Lowers one expression into a typed Core IR expression.
    pub(crate) fn lower_expr(&mut self, ctx: &mut FnCtx, expr: &Expr) -> CoreExpr {
        let ty = self.expr_type(ctx.module, expr);
        let span = expr.span;
        let mut lowered = match &expr.kind {
            ExprKind::Literal(literal) => self.lower_literal(literal, ty, &span),
            ExprKind::Ident(ident) => self.lower_ident(ctx, expr, ident, ty, &span),
            ExprKind::This | ExprKind::Super => {
                ctx.uses_receiver = true;
                let kind = if matches!(expr.kind, ExprKind::This) {
                    CoreExprKind::This
                } else {
                    CoreExprKind::Super
                };
                CoreExpr { kind, ty, span }
            }
            ExprKind::Paren(inner) => {
                let mut lowered = self.lower_expr(ctx, inner);
                if lowered.ty == TypeId::UNKNOWN && ty != TypeId::UNKNOWN {
                    lowered.ty = ty;
                }
                lowered.span = span;
                lowered
            }
            ExprKind::Array(elements) => self.lower_array_literal(ctx, elements, ty, &span),
            ExprKind::Template(template) => self.lower_template(ctx, template, ty, &span),
            ExprKind::Unary { op, operand } => self.lower_unary(ctx, expr, *op, operand, ty, &span),
            ExprKind::Update {
                op,
                prefix,
                operand,
            } => self.lower_update(operators::UpdateSite {
                ctx,
                expr,
                op: *op,
                prefix: *prefix,
                operand,
                ty,
                span: &span,
            }),
            ExprKind::Binary { op, left, right } => self.lower_binary(operators::BinarySite {
                ctx,
                expr,
                op: *op,
                left,
                right,
                ty,
                span: &span,
            }),
            ExprKind::Assign { op, left, right } => self.lower_assignment(assign::AssignmentSite {
                ctx,
                expr,
                op: *op,
                left,
                right,
                ty,
                span: &span,
            }),
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => CoreExpr {
                kind: CoreExprKind::Conditional {
                    cond: Box::new(self.lower_expr(ctx, condition)),
                    then_expr: Box::new(self.lower_expr(ctx, then_branch)),
                    else_expr: Box::new(self.lower_expr(ctx, else_branch)),
                },
                ty,
                span,
            },
            ExprKind::InstanceOf {
                expr: value,
                ty: target,
            } => CoreExpr {
                kind: CoreExprKind::InstanceOf {
                    value: Box::new(self.lower_expr(ctx, value)),
                    target: self.runtime_type_desc(ctx.module, target),
                },
                ty,
                span,
            },
            ExprKind::As {
                expr: value,
                ty: target,
            } => {
                let target = self.runtime_type_desc(ctx.module, target);
                CoreExpr {
                    kind: CoreExprKind::CheckedCast {
                        value: Box::new(self.lower_expr(ctx, value)),
                        target,
                    },
                    ty,
                    span,
                }
            }
            ExprKind::Await(inner) => CoreExpr {
                kind: CoreExprKind::Await(Box::new(self.lower_expr(ctx, inner))),
                ty,
                span,
            },
            ExprKind::Yield { delegate, value } => {
                self.lower_yield(ctx, *delegate, value, ty, &span)
            }
            ExprKind::Member {
                object,
                property,
                optional,
            } => self.lower_member(ctx, expr, object, property, *optional, ty),
            ExprKind::Index {
                object,
                index,
                optional,
            } => CoreExpr {
                kind: CoreExprKind::IndexGet {
                    object: Box::new(self.lower_expr(ctx, object)),
                    index: Box::new(self.lower_expr(ctx, index)),
                    optional: *optional,
                },
                ty,
                span,
            },
            ExprKind::Call {
                callee,
                is_optional,
                args,
                trailing_closure,
                ..
            } => self.lower_call(calls::CallSite {
                ctx,
                expr,
                callee,
                is_optional: *is_optional,
                args,
                trailing_closure: trailing_closure.as_ref(),
                ty,
                span: &span,
            }),
            ExprKind::ArrowFunction(arrow) => self.lower_arrow(ctx, arrow, ty, &span),
            ExprKind::GeneratorFunction(generator) => {
                self.lower_generator(ctx, generator, ty, &span)
            }
            ExprKind::Match(match_expr) => self.lower_match(ctx, match_expr, ty, &span),
            ExprKind::Import(source) => self.lower_import(ctx, source, &span),
            ExprKind::Quote(quote) => self.lower_quote(ctx, quote, ty, span),
            ExprKind::Try(try_expr) => {
                self.program.diagnostics.push(
                    tsp_diagnostics::Diagnostic::error(
                        "`try` expressions require the Phase 4 effect state machine and are not supported by this backend yet",
                    )
                    .with_code("E5005")
                    .with_primary(try_expr.span, "unsupported try expression"),
                );
                CoreExpr::undefined(TypeId::ERROR, span)
            }
        };
        if let Some(index) = self.model.overload_projection(ctx.module, expr.id) {
            lowered = self.project_overload(lowered, index, ty);
        }
        lowered
    }

    /// Rejects a dynamic `import(...)` during Core IR lowering.
    ///
    /// The type checker resolves the target module and types the expression as
    /// `Promise<typeof import("./target"), Error>`. The Core IR runtime has no
    /// module namespace object or dynamic loader, so lowering must not silently
    /// produce `undefined`: it reports an explicit, documented diagnostic.
    fn lower_import(&mut self, ctx: &mut FnCtx, raw_source: &str, span: &Span) -> CoreExpr {
        let specifier = tsp_sema::module_graph::specifier_text(raw_source);
        let resolved = self
            .model
            .modules()
            .resolve_specifier(ctx.module, raw_source)
            .is_some();
        let (message, label) = if resolved {
            (
                format!(
                    "dynamic `import(\"{specifier}\")` has no Core IR lowering: runtime module namespace loading is not supported"
                ),
                "unsupported dynamic import",
            )
        } else {
            (
                format!("cannot resolve module `{specifier}` while lowering dynamic `import`"),
                "module not found",
            )
        };
        self.program.diagnostics.push(
            tsp_diagnostics::Diagnostic::error(message)
                .with_code("E5004")
                .with_primary(*span, label),
        );
        CoreExpr::undefined(TypeId::ERROR, *span)
    }

    /// Lowers `quote { ... }` into a call to the `std/ast` compile-time quote
    /// builtin. Raw segments become string constants; interpolations are
    /// lowered normally and wrapped in `__tsp_quote_spread` when spread.
    fn lower_quote(
        &mut self,
        ctx: &mut FnCtx,
        quote: &tsp_syntax::ast::QuoteExpr,
        ty: TypeId,
        span: Span,
    ) -> CoreExpr {
        let string_ty = self.string_type();
        let mut args = Vec::with_capacity(quote.parts.len());
        for part in &quote.parts {
            match part {
                QuotePart::Raw(raw_span) => {
                    let raw = self.source_text(raw_span);
                    args.push(CoreExpr {
                        kind: CoreExprKind::Const(CoreConst::String(format!(
                            "{}{}{}",
                            crate::ir::RAW_START,
                            raw,
                            crate::ir::RAW_END
                        ))),
                        ty: string_ty,
                        span: *raw_span,
                    });
                }
                QuotePart::Interpolation(interpolation) => {
                    let value = self.lower_expr(ctx, &interpolation.expr);
                    if interpolation.is_spread {
                        let spread = CoreExpr {
                            kind: CoreExprKind::StdBuiltin {
                                module: "std/ast".to_string(),
                                name: "__tsp_quote_spread".to_string(),
                            },
                            ty: TypeId::UNKNOWN,
                            span: interpolation.span,
                        };
                        args.push(CoreExpr {
                            kind: CoreExprKind::Call {
                                callee: Box::new(spread),
                                args: vec![value],
                            },
                            ty: TypeId::UNKNOWN,
                            span: interpolation.span,
                        });
                    } else {
                        args.push(value);
                    }
                }
            }
        }
        let callee = CoreExpr {
            kind: CoreExprKind::StdBuiltin {
                module: "std/ast".to_string(),
                name: "__tsp_quote".to_string(),
            },
            ty: TypeId::UNKNOWN,
            span,
        };
        CoreExpr {
            kind: CoreExprKind::Call {
                callee: Box::new(callee),
                args,
            },
            ty,
            span,
        }
    }
}

mod assign;
mod calls;
mod closures;
mod helpers;
mod operators;
mod projections;
mod values;
