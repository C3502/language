//! Pattern and match lowering.
//!
//! Input: analyzed `Pattern` / `MatchExpr` surface nodes and the active
//! [`FnCtx`].
//! Output: core expressions that test one runtime value against a pattern,
//! execute any pattern bindings, and deliver the first successful `match` arm
//! into a result local.

use super::prelude::*;
use super::{FnCtx, Lowerer};

/// One identifier or type pattern binding site.
struct PatternBindingSite<'a> {
    pattern_node: tsp_syntax::ast::NodeId,
    name_span: Span,
    name: &'a str,
    mutable: bool,
    value: CoreExpr,
    bindings: &'a mut Vec<CoreStmt>,
}

/// One enum pattern together with its lowering context.
pub(super) struct EnumPatternSite<'a> {
    pub(super) pattern_node: tsp_syntax::ast::NodeId,
    pub(super) path: &'a QualifiedName,
    pub(super) args: Option<&'a [Pattern]>,
    pub(super) value: &'a CoreExpr,
    pub(super) bindings: &'a mut Vec<CoreStmt>,
    pub(super) span: Span,
}

impl Lowerer<'_> {
    /// Lowers a top-level pattern test. When `allow_bindings` is true, the
    /// binding `let`s are appended to `bindings`; otherwise they are embedded
    /// in the returned `BlockExpr` so the test remains self-contained.
    pub(crate) fn lower_pattern_test(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &Pattern,
        value: &CoreExpr,
        bindings: &mut Vec<CoreStmt>,
        allow_bindings: bool,
    ) -> CoreExpr {
        let mut inner = Vec::new();
        let test = self.lower_pattern_inner(ctx, pattern, value, &mut inner);
        if allow_bindings {
            bindings.extend(inner);
            return test;
        }
        if inner.is_empty() {
            return test;
        }
        CoreExpr {
            ty: self.bool_type(),
            span: pattern.span,
            kind: CoreExprKind::BlockExpr {
                stmts: inner,
                tail: Box::new(test),
            },
        }
    }

    /// Lowers one pattern form into a boolean expression and collects bindings.
    fn lower_pattern_inner(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &Pattern,
        value: &CoreExpr,
        bindings: &mut Vec<CoreStmt>,
    ) -> CoreExpr {
        let bool_ty = self.bool_type();
        let span = pattern.span;
        match &pattern.kind {
            PatternKind::Wildcard => CoreExpr::boolean(true, bool_ty, span),
            PatternKind::Ident { is_mutable, name } => {
                self.bind_pattern_ident(
                    ctx,
                    PatternBindingSite {
                        pattern_node: pattern.id,
                        name_span: name.span,
                        name: &name.name,
                        mutable: *is_mutable,
                        value: value.clone(),
                        bindings,
                    },
                );
                CoreExpr::boolean(true, bool_ty, span)
            }
            PatternKind::Type {
                is_mutable,
                name,
                ty,
            } => {
                let target = self.runtime_type_desc(ctx.module, ty);
                let test = CoreExpr {
                    kind: CoreExprKind::InstanceOf {
                        value: Box::new(value.clone()),
                        target,
                    },
                    ty: bool_ty,
                    span,
                };
                self.bind_pattern_ident(
                    ctx,
                    PatternBindingSite {
                        pattern_node: pattern.id,
                        name_span: name.span,
                        name: &name.name,
                        mutable: *is_mutable,
                        value: value.clone(),
                        bindings,
                    },
                );
                test
            }
            PatternKind::Literal(literal) => {
                let (constant, literal_ty) = self.literal_pattern_value(literal);
                CoreExpr {
                    kind: CoreExprKind::Binary {
                        op: CoreBinaryOp::Eq,
                        left: Box::new(value.clone()),
                        right: Box::new(CoreExpr {
                            kind: CoreExprKind::Const(constant),
                            ty: literal_ty,
                            span: literal.span,
                        }),
                    },
                    ty: bool_ty,
                    span,
                }
            }
            PatternKind::FloatConstant(constant) => self.lower_float_pattern(constant, value, span),
            PatternKind::Array { elements, rest } => {
                self.lower_array_pattern(ctx, elements, rest.as_deref(), value, bindings, span)
            }
            PatternKind::Enum { path, args } => self.lower_enum_pattern(
                ctx,
                EnumPatternSite {
                    pattern_node: pattern.id,
                    path,
                    args: args.as_deref(),
                    value,
                    bindings,
                    span,
                },
            ),
            PatternKind::Or(alternatives) => self.lower_or_pattern(ctx, alternatives, value, span),
        }
    }

    /// Declares one binding local for a matched identifier or type pattern.
    fn bind_pattern_ident(&mut self, ctx: &mut FnCtx, site: PatternBindingSite<'_>) {
        let PatternBindingSite {
            pattern_node,
            name_span,
            name,
            mutable,
            value,
            bindings,
        } = site;
        // Name analysis records the resolved symbol against the pattern node.
        // Alias alternatives in an or-pattern share the same symbol so each
        // alternative writes the same local slot.
        let symbol = self
            .model
            .analysis()
            .value_refs
            .get(&(ctx.module, pattern_node))
            .copied()
            .or_else(|| self.symbol_at_span(ctx.module, name_span));
        let local = match symbol {
            Some(symbol) => {
                let local = ctx.alloc_symbol_local(symbol);
                ctx.bind_name(name.to_string(), symbol);
                local
            }
            None => ctx.new_local(),
        };
        let ty = symbol
            .and_then(|symbol| self.model.type_of_symbol(symbol))
            .unwrap_or(value.ty);
        bindings.push(CoreStmt::Let {
            local,
            name: name.to_string(),
            mutable,
            ty,
            init: Some(value),
        });
    }
}

mod enums;
mod literals;
mod matching;
