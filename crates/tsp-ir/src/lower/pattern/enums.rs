//! Enum, or-pattern, and enum-resolution lowering.
//!
//! Input: the active lowering state, a match scrutinee, and surface patterns.
//! Output: Core IR expressions and statements for this pattern responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};

use super::EnumPatternSite;

/// Source-level metadata for a lowered enum, including the synthetic
/// `IteratorResult` protocol enum whose stdlib declaration file is skipped.
pub(crate) struct EnumMeta {
    pub(crate) name: String,
    pub(crate) is_tagged: bool,
    pub(crate) variants: Vec<String>,
}

impl Lowerer<'_> {
    /// Returns enum metadata for both declared enums and synthetic protocol
    /// enums that have no entry in `CoreProgram::enums`.
    pub(crate) fn enum_meta(&self, enum_id: EnumId) -> Option<EnumMeta> {
        if enum_id == crate::ir::ITERATOR_RESULT_ENUM {
            return Some(EnumMeta {
                name: "IteratorResult".to_string(),
                is_tagged: true,
                variants: vec!["Yield".to_string(), "Done".to_string()],
            });
        }
        if enum_id == crate::ir::JSON_VALUE_ENUM {
            return Some(EnumMeta {
                name: "JsonValue".to_string(),
                is_tagged: true,
                variants: vec![
                    "Null".to_string(),
                    "Boolean".to_string(),
                    "Number".to_string(),
                    "String".to_string(),
                    "Array".to_string(),
                    "Object".to_string(),
                ],
            });
        }
        if enum_id == crate::ir::ORDERING_ENUM {
            return Some(EnumMeta {
                name: "Ordering".to_string(),
                is_tagged: false,
                variants: vec![
                    "Less".to_string(),
                    "Equal".to_string(),
                    "Greater".to_string(),
                    "Unordered".to_string(),
                ],
            });
        }
        if enum_id == crate::ir::MONTH_ENUM {
            return Some(EnumMeta {
                name: "Month".to_string(),
                is_tagged: false,
                variants: [
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ]
                .iter()
                .map(|name| name.to_string())
                .collect(),
            });
        }
        if enum_id == crate::ir::WEEKDAY_ENUM {
            return Some(EnumMeta {
                name: "Weekday".to_string(),
                is_tagged: false,
                variants: [
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                    "Sunday",
                ]
                .iter()
                .map(|name| name.to_string())
                .collect(),
            });
        }
        if enum_id == crate::ir::BASE64_ALPHABET_ENUM {
            return Some(EnumMeta {
                name: "Alphabet".to_string(),
                is_tagged: false,
                variants: vec!["Standard".to_string(), "UrlSafe".to_string()],
            });
        }
        if enum_id == crate::ir::TEXT_ENCODING_ENUM {
            return Some(EnumMeta {
                name: "TextEncoding".to_string(),
                is_tagged: false,
                variants: vec!["Utf8".to_string()],
            });
        }
        if enum_id == crate::ir::PROMISE_SETTLED_RESULT_ENUM {
            return Some(EnumMeta {
                name: "SettledResult".to_string(),
                is_tagged: true,
                variants: vec!["Fulfilled".to_string(), "Rejected".to_string()],
            });
        }
        if enum_id == crate::ir::SETTLE_MODE_ENUM {
            return Some(EnumMeta {
                name: "SettleMode".to_string(),
                is_tagged: false,
                variants: vec!["FailFast".to_string(), "AllSettled".to_string()],
            });
        }
        self.program
            .enumeration(enum_id)
            .map(|enumeration| EnumMeta {
                name: enumeration.name.clone(),
                is_tagged: enumeration.is_tagged,
                variants: enumeration
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect(),
            })
    }

    /// Returns the variant index of `name` within `enum_id`.
    pub(crate) fn enum_variant_position(&self, enum_id: EnumId, name: &str) -> Option<usize> {
        self.enum_meta(enum_id)?
            .variants
            .iter()
            .position(|variant| variant == name)
    }

    /// Lowers an enum pattern. Tagged enums compare identity, tag, and each
    /// payload field; constant enums compare the constructed variant value.
    pub(super) fn lower_enum_pattern(
        &mut self,
        ctx: &mut FnCtx,
        site: EnumPatternSite<'_>,
    ) -> CoreExpr {
        let EnumPatternSite {
            pattern_node,
            path,
            args,
            value,
            bindings,
            span,
        } = site;
        let bool_ty = self.bool_type();
        let int_ty = self.int_type();
        let Some((enum_id, variant)) = self.resolve_enum_pattern(ctx, pattern_node, path) else {
            return CoreExpr::boolean(false, bool_ty, span);
        };
        let Some(core_enum) = self.enum_meta(enum_id) else {
            return CoreExpr::boolean(false, bool_ty, span);
        };
        let enum_name = core_enum.name;
        let is_tagged = core_enum.is_tagged;
        let mut test = if is_tagged {
            let identity = CoreExpr {
                kind: CoreExprKind::InstanceOf {
                    value: Box::new(value.clone()),
                    target: RuntimeTypeDesc::Enum(enum_id, enum_name),
                },
                ty: bool_ty,
                span,
            };
            let tag = CoreExpr {
                kind: CoreExprKind::EnumTag(Box::new(value.clone())),
                ty: int_ty,
                span,
            };
            let tag_test = CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::Eq,
                    left: Box::new(tag),
                    right: Box::new(CoreExpr::int(variant as i64, int_ty, span)),
                },
                ty: bool_ty,
                span,
            };
            CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(identity),
                    right: Box::new(tag_test),
                },
                ty: bool_ty,
                span,
            }
        } else {
            CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::Eq,
                    left: Box::new(value.clone()),
                    right: Box::new(CoreExpr {
                        kind: CoreExprKind::MakeEnum {
                            enum_id,
                            variant,
                            payload: Vec::new(),
                        },
                        ty: TypeId::UNKNOWN,
                        span,
                    }),
                },
                ty: bool_ty,
                span,
            }
        };
        if let Some(args) = args {
            for (index, argument) in args.iter().enumerate() {
                let field_value = CoreExpr {
                    kind: CoreExprKind::EnumField {
                        value: Box::new(value.clone()),
                        index,
                    },
                    ty: TypeId::UNKNOWN,
                    span: argument.span,
                };
                let field_test = self.lower_pattern_inner(ctx, argument, &field_value, bindings);
                test = CoreExpr {
                    kind: CoreExprKind::Binary {
                        op: CoreBinaryOp::LogicalAnd,
                        left: Box::new(test),
                        right: Box::new(field_test),
                    },
                    ty: bool_ty,
                    span,
                };
            }
        }
        test
    }

    /// Lowers an or-pattern into a short-circuiting alternative chain. Each
    /// alternative's bindings execute only when that alternative matches.
    pub(crate) fn lower_or_pattern(
        &mut self,
        ctx: &mut FnCtx,
        alternatives: &[Pattern],
        value: &CoreExpr,
        span: Span,
    ) -> CoreExpr {
        let bool_ty = self.bool_type();
        let matched = ctx.new_local();
        let mut stmts = vec![CoreStmt::Let {
            local: matched,
            name: "$or".to_string(),
            mutable: true,
            ty: bool_ty,
            init: Some(CoreExpr::boolean(false, bool_ty, span)),
        }];
        for alternative in alternatives {
            let mut alternative_bindings = Vec::new();
            let alternative_test =
                self.lower_pattern_inner(ctx, alternative, value, &mut alternative_bindings);
            let not_matched = CoreExpr {
                kind: CoreExprKind::Unary {
                    op: crate::ir::CoreUnaryOp::BoolNot,
                    operand: Box::new(CoreExpr {
                        kind: CoreExprKind::Local(matched),
                        ty: bool_ty,
                        span,
                    }),
                },
                ty: bool_ty,
                span,
            };
            let condition = CoreExpr {
                kind: CoreExprKind::Binary {
                    op: CoreBinaryOp::LogicalAnd,
                    left: Box::new(not_matched),
                    right: Box::new(alternative_test),
                },
                ty: bool_ty,
                span,
            };
            let mut then_branch = alternative_bindings;
            then_branch.push(CoreStmt::Assign {
                target: CoreTarget::Local(matched),
                value: CoreExpr::boolean(true, bool_ty, span),
            });
            stmts.push(CoreStmt::If {
                cond: condition,
                then_branch,
                else_branch: Vec::new(),
            });
        }
        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(CoreExpr {
                    kind: CoreExprKind::Local(matched),
                    ty: bool_ty,
                    span,
                }),
            },
            ty: bool_ty,
            span,
        }
    }

    /// Resolves an enum pattern's `EnumId` and variant index.
    pub(crate) fn resolve_enum_pattern(
        &self,
        ctx: &FnCtx,
        pattern_node: tsp_syntax::ast::NodeId,
        path: &QualifiedName,
    ) -> Option<(crate::ir::EnumId, usize)> {
        if let Some(symbol) = self
            .model
            .analysis()
            .value_refs
            .get(&(ctx.module, pattern_node))
        {
            let symbol = self.implementation_symbol(*symbol);
            if let Some(pair) = self.enum_variant_ids.get(&symbol) {
                return Some(*pair);
            }
            if let Some(enum_id) = self.enum_ids.get(&symbol) {
                let variant_name = path.parts.last()?.name.clone();
                let variant = self.enum_variant_position(*enum_id, &variant_name)?;
                return Some((*enum_id, variant));
            }
        }
        let scope = self
            .model
            .analysis()
            .module_scopes
            .get(&ctx.module)
            .copied()?;
        let symbols = self.model.symbols();
        let first = path.parts.first()?;
        let mut current = ctx
            .lookup_name(&first.name)
            .or_else(|| symbols.lookup_value(scope, &first.name))
            .or_else(|| symbols.lookup_type(scope, &first.name))?;
        current = self.implementation_symbol(current);
        if path.parts.len() == 1 {
            return self.enum_variant_ids.get(&current).copied();
        }
        for part in &path.parts[1..path.parts.len() - 1] {
            current = self
                .implementation_symbol(symbols.lookup_member_in_namespace(current, &part.name)?);
        }
        let variant_name = path.parts.last()?.name.clone();
        let enum_id = self.enum_ids.get(&current).copied()?;
        let variant = self.enum_variant_position(enum_id, &variant_name)?;
        Some((enum_id, variant))
    }
}
