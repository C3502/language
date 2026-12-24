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
        match &expr.kind {
            ExprKind::Literal(literal) => self.lower_literal(literal, ty, &span),
            ExprKind::Ident(ident) => self.lower_ident(ctx, expr, ident, ty, &span),
            ExprKind::This => CoreExpr {
                kind: CoreExprKind::This,
                ty,
                span,
            },
            ExprKind::Super => CoreExpr {
                kind: CoreExprKind::Super,
                ty,
                span,
            },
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
            } => self.lower_update(ctx, expr, *op, *prefix, operand, ty, &span),
            ExprKind::Binary { op, left, right } => {
                self.lower_binary(ctx, expr, *op, left, right, ty, &span)
            }
            ExprKind::Assign { op, left, right } => {
                self.lower_assignment(ctx, expr, *op, left, right, ty, &span)
            }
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
            } => self.lower_member(ctx, object, property, *optional, ty, &span),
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
            } => self.lower_call(
                ctx,
                expr,
                callee,
                *is_optional,
                args,
                trailing_closure.as_ref(),
                ty,
                &span,
            ),
            ExprKind::ArrowFunction(arrow) => self.lower_arrow(ctx, arrow, ty, &span),
            ExprKind::GeneratorFunction(generator) => {
                self.lower_generator(ctx, generator, ty, &span)
            }
            ExprKind::Match(match_expr) => self.lower_match(ctx, match_expr, ty, &span),
            ExprKind::Import(_) => CoreExpr::undefined(TypeId::UNKNOWN, span),
            ExprKind::Quote(quote) => {
                let text = self.source_text(&quote.span).trim().to_string();
                CoreExpr {
                    kind: CoreExprKind::Const(CoreConst::String(text)),
                    ty: self.string_type(),
                    span,
                }
            }
        }
    }
}

mod assign;
mod calls;
mod closures;
mod helpers;
mod operators;
mod values;
