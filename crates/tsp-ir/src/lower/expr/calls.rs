//! Member access, call, construction, and enum-target lowering.
//!
//! Input: the active lowering state and surface AST nodes.
//! Output: typed Core IR expressions or statements for this responsibility.

use super::projections::ValueCall;
use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};

/// One call expression together with its lowering context.
pub(super) struct CallSite<'a> {
    pub(super) ctx: &'a mut FnCtx,
    pub(super) expr: &'a Expr,
    pub(super) callee: &'a Expr,
    pub(super) is_optional: bool,
    pub(super) args: &'a [Argument],
    pub(super) trailing_closure: Option<&'a BlockStmt>,
    pub(super) ty: TypeId,
    pub(super) span: &'a Span,
}

impl Lowerer<'_> {
    pub(crate) fn maybe_hoist(
        &self,
        ctx: &mut FnCtx,
        expr: CoreExpr,
        hoist: bool,
        stmts: &mut Vec<CoreStmt>,
    ) -> CoreExpr {
        if !hoist
            || matches!(
                expr.kind,
                CoreExprKind::Local(_)
                    | CoreExprKind::This
                    | CoreExprKind::Super
                    | CoreExprKind::Global(_)
                    | CoreExprKind::Const(_)
            )
        {
            return expr;
        }
        let temp = ctx.new_local();
        let ty = expr.ty;
        let span = expr.span;
        stmts.push(CoreStmt::Let {
            local: temp,
            name: "$ref".to_string(),
            mutable: false,
            ty,
            init: Some(expr),
        });
        CoreExpr {
            kind: CoreExprKind::Local(temp),
            ty,
            span,
        }
    }

    // ------------------------------------------------------------------
    // Member access, calls, and constructors
    // ------------------------------------------------------------------

    pub(crate) fn lower_member(
        &mut self,
        ctx: &mut FnCtx,
        expr: &Expr,
        object: &Expr,
        property: &Ident,
        optional: bool,
        ty: TypeId,
    ) -> CoreExpr {
        let span = &expr.span;
        if let Some(symbol) = self.enum_symbol_of_expr(ctx, object) {
            if let Some(enum_id) = self.enum_ids.get(&symbol).copied() {
                if let Some(variant) = self.enum_variant_position(enum_id, &property.name) {
                    return CoreExpr {
                        kind: CoreExprKind::MakeEnum {
                            enum_id,
                            variant,
                            payload: Vec::new(),
                        },
                        ty,
                        span: *span,
                    };
                }
            }
        }
        if let Some(symbol) = self.namespace_member(ctx, object, property) {
            let value = CoreExpr {
                kind: self.resolve_symbol_value(ctx, symbol, &property.name, ty),
                ty,
                span: *span,
            };
            if self.enum_symbol_of_namespace(ctx, object).is_some() {
                return value;
            }
            let receiver = self.lower_expr(ctx, object);
            return self.with_receiver(ctx, receiver, optional, value);
        }
        let object_expr = self.lower_expr(ctx, object);
        let keys = self.model.method_value_slots(ctx.module, expr.id);
        let mut slots: Vec<_> = keys
            .iter()
            .map(|key| {
                self.dispatch_slot_for(key)
                    .unwrap_or_else(|| key.name.clone())
            })
            .collect();
        let kind = if slots.len() > 1 {
            CoreExprKind::MethodGroup {
                object: Box::new(object_expr),
                slots,
                optional,
            }
        } else {
            CoreExprKind::MemberGet {
                object: Box::new(object_expr),
                member: slots.pop().unwrap_or_else(|| property.name.clone()),
                optional,
            }
        };
        CoreExpr {
            kind,
            ty,
            span: *span,
        }
    }

    pub(super) fn lower_call(&mut self, site: CallSite<'_>) -> CoreExpr {
        let CallSite {
            ctx,
            expr,
            callee,
            is_optional,
            args,
            trailing_closure,
            ty,
            span,
        } = site;
        let mut core_args: Vec<CoreExpr> = args
            .iter()
            .map(|argument| {
                let value = self.lower_expr(ctx, &argument.expr);
                if !argument.is_spread {
                    return value;
                }
                let length = match self.model.types().get(value.ty) {
                    Type::Tuple { elements, .. } => Some(elements.len()),
                    _ => None,
                };
                let value_ty = value.ty;
                CoreExpr {
                    kind: CoreExprKind::Spread {
                        value: Box::new(value),
                        length,
                    },
                    ty: value_ty,
                    span: argument.span,
                }
            })
            .collect();
        if let Some(block) = trailing_closure {
            let closure = self.lower_trailing_closure(ctx, block, span);
            core_args.push(closure);
        }
        let mut direct_callee = callee;
        while let ExprKind::Paren(inner) = &direct_callee.kind {
            direct_callee = inner;
        }
        if let ExprKind::Member {
            object, property, ..
        } = &direct_callee.kind
        {
            if matches!(property.name.as_str(), "resume" | "throw") {
                let receiver_symbol = match &object.kind {
                    ExprKind::Ident(ident) => {
                        self.resolve_value_symbol(ctx, object.id, &ident.name)
                    }
                    _ => None,
                };
                if let Some(symbol) = receiver_symbol {
                    if let Some(is_async) = ctx.effect_resumes.get(&symbol).copied() {
                        let is_throw = property.name == "throw";
                        let value = core_args
                            .into_iter()
                            .next()
                            .unwrap_or_else(|| CoreExpr::undefined(TypeId::UNDEFINED, *span));
                        if let Some(func) = ctx.func {
                            self.program.functions[func.0 as usize].effectful = true;
                        }
                        return CoreExpr {
                            kind: CoreExprKind::ResumeEffect {
                                value: Box::new(value),
                                is_throw,
                                is_async,
                            },
                            ty,
                            span: *span,
                        };
                    }
                }
            }
        }
        if let ExprKind::Member {
            object, property, ..
        } = &direct_callee.kind
        {
            let receiver = self.lower_expr(ctx, object);
            if let Type::Nominal { symbol, .. } = self.model.types().get(receiver.ty) {
                if self.model.world().registry.is_effect(*symbol) {
                    if let Some(func) = ctx.func {
                        self.program.functions[func.0 as usize].effectful = true;
                    }
                    return CoreExpr {
                        kind: CoreExprKind::PerformEffect {
                            effect_id: receiver.ty,
                            operation: property.name.clone(),
                            args: core_args,
                        },
                        ty,
                        span: *span,
                    };
                }
            }
        }
        let call_module = ctx.module;
        let capabilities = self.call_capability_arguments(ctx, call_module, expr.id, *span);
        if let Some((enum_id, variant)) = self.enum_variant_target(ctx, callee) {
            return CoreExpr {
                kind: CoreExprKind::MakeEnum {
                    enum_id,
                    variant,
                    payload: core_args,
                },
                ty,
                span: *span,
            };
        }
        if let Some(resolved) = self.model.resolved_call(ctx.module, expr.id).cloned() {
            match resolved {
                ResolvedCall::Function {
                    symbol,
                    overload_index,
                } => {
                    let (symbol, overload_index) =
                        self.implementation_function_target(symbol, overload_index);
                    if let Some(func) = self.func_overloads.get(&(symbol, overload_index)).copied()
                    {
                        return self.attach_expr_capabilities(
                            self.call_function_expr(func, core_args, ty, span),
                            capabilities,
                        );
                    }
                    let mut target = callee;
                    while let ExprKind::Paren(inner) = &target.kind {
                        target = inner;
                    }
                    if let ExprKind::Member {
                        object, property, ..
                    } = &target.kind
                    {
                        if self.namespace_member(ctx, object, property).is_some() {
                            let value = self.lower_expr(ctx, callee);
                            let value = self.call_value(
                                ctx,
                                ValueCall {
                                    value,
                                    projection: None,
                                    optional: is_optional || optional_member(callee),
                                    args: core_args,
                                    ty,
                                    span: *span,
                                },
                            );
                            return self.attach_expr_capabilities(value, capabilities);
                        }
                    }
                    if let Some(kind) = self.std_builtin_for(symbol) {
                        if let ExprKind::Member {
                            object,
                            property,
                            optional,
                        } = &target.kind
                        {
                            let value = CoreExpr {
                                kind: CoreExprKind::CallMethod {
                                    object: Box::new(self.lower_expr(ctx, object)),
                                    method: property.name.clone(),
                                    optional: *optional || is_optional,
                                    args: core_args,
                                },
                                ty,
                                span: *span,
                            };
                            return self.attach_expr_capabilities(value, capabilities);
                        }
                        let value = CoreExpr {
                            kind: CoreExprKind::Call {
                                callee: Box::new(CoreExpr {
                                    kind,
                                    ty: TypeId::UNKNOWN,
                                    span: *span,
                                }),
                                args: core_args,
                            },
                            ty,
                            span: *span,
                        };
                        return self.attach_expr_capabilities(value, capabilities);
                    }
                }
                ResolvedCall::Method { name, .. } => {
                    let mut member = callee;
                    while let ExprKind::Paren(inner) = &member.kind {
                        member = inner;
                    }
                    if let ExprKind::Member {
                        object, optional, ..
                    } = &member.kind
                    {
                        let dispatch_name = self
                            .model
                            .resolved_method(ctx.module, expr.id)
                            .map(|key| self.implementation_method_key(key))
                            .and_then(|key| self.dispatch_slot_for(&key))
                            .unwrap_or(name);
                        let object_expr = self.lower_expr(ctx, object);
                        let value = CoreExpr {
                            kind: CoreExprKind::CallMethod {
                                object: Box::new(object_expr),
                                method: dispatch_name,
                                optional: *optional || is_optional,
                                args: core_args,
                            },
                            ty,
                            span: *span,
                        };
                        return self.attach_expr_capabilities(value, capabilities);
                    }
                }
                ResolvedCall::Constructor {
                    class_symbol,
                    overload_index,
                } => {
                    let (class_symbol, overload_index) =
                        self.implementation_constructor_target(class_symbol, overload_index);
                    let mut target = callee;
                    while let ExprKind::Paren(inner) = &target.kind {
                        target = inner;
                    }
                    let is_super = matches!(target.kind, ExprKind::Super);
                    ctx.calls_super |= is_super;
                    if let Some(class_id) = self.class_ids.get(&class_symbol).copied() {
                        let ctor = self
                            .ctor_funcs
                            .get(&(class_symbol, overload_index))
                            .copied();
                        let value = CoreExpr {
                            kind: CoreExprKind::New {
                                class: class_id,
                                ctor,
                                is_super,
                                args: core_args,
                            },
                            ty,
                            span: *span,
                        };
                        return self.attach_expr_capabilities(value, capabilities);
                    }
                    if let Some(kind) = self.std_builtin_for(class_symbol) {
                        let builtin = CoreExpr {
                            kind,
                            ty: TypeId::UNKNOWN,
                            span: *span,
                        };
                        let value = CoreExpr {
                            kind: CoreExprKind::Call {
                                callee: Box::new(builtin),
                                args: core_args,
                            },
                            ty,
                            span: *span,
                        };
                        return self.attach_expr_capabilities(value, capabilities);
                    }
                }
                ResolvedCall::ConstructValue { targets } => {
                    let callee = self.lower_expr(ctx, callee);
                    let targets: Vec<_> = targets
                        .into_iter()
                        .filter_map(|(symbol, index)| {
                            let (symbol, index) =
                                self.implementation_constructor_target(symbol, index);
                            Some((
                                *self.class_ids.get(&symbol)?,
                                self.ctor_funcs.get(&(symbol, index)).copied(),
                            ))
                        })
                        .collect();
                    let kind = if let CoreExprKind::ClassRef(class) = callee.kind {
                        if let Some((_, ctor)) = targets.iter().find(|(id, ctor)| {
                            *id == class && (ctor.is_some() || core_args.is_empty())
                        }) {
                            CoreExprKind::New {
                                class,
                                ctor: *ctor,
                                is_super: false,
                                args: core_args,
                            }
                        } else {
                            CoreExprKind::NewValue {
                                callee: Box::new(callee),
                                args: core_args,
                                targets,
                            }
                        }
                    } else {
                        CoreExprKind::NewValue {
                            callee: Box::new(callee),
                            args: core_args,
                            targets,
                        }
                    };
                    let value = CoreExpr {
                        kind,
                        ty,
                        span: *span,
                    };
                    return self.attach_expr_capabilities(value, capabilities);
                }
                ResolvedCall::OperatorProtocol { method, .. } => {
                    let receiver = self.lower_expr(ctx, callee);
                    let value = CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(receiver),
                            method,
                            optional: false,
                            args: core_args,
                        },
                        ty,
                        span: *span,
                    };
                    return self.attach_expr_capabilities(value, capabilities);
                }
                ResolvedCall::OverloadValue { index } => {
                    let value = self.lower_expr(ctx, callee);
                    let value = self.call_value(
                        ctx,
                        ValueCall {
                            value,
                            projection: Some(index),
                            optional: is_optional || optional_member(callee),
                            args: core_args,
                            ty,
                            span: *span,
                        },
                    );
                    return self.attach_expr_capabilities(value, capabilities);
                }
                ResolvedCall::CallableValue => {
                    let value = self.lower_expr(ctx, callee);
                    let value = self.call_value(
                        ctx,
                        ValueCall {
                            value,
                            projection: None,
                            optional: is_optional || optional_member(callee),
                            args: core_args,
                            ty,
                            span: *span,
                        },
                    );
                    return self.attach_expr_capabilities(value, capabilities);
                }
            }
        }
        let callee = self.lower_expr(ctx, callee);
        let value = CoreExpr {
            kind: CoreExprKind::Call {
                callee: Box::new(callee),
                args: core_args,
            },
            ty,
            span: *span,
        };
        self.attach_expr_capabilities(value, capabilities)
    }

    pub(crate) fn call_function_expr(
        &self,
        func: FuncId,
        args: Vec<CoreExpr>,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        CoreExpr {
            kind: CoreExprKind::Call {
                callee: Box::new(CoreExpr {
                    kind: CoreExprKind::FuncRef(func),
                    ty: TypeId::UNKNOWN,
                    span: *span,
                }),
                args,
            },
            ty,
            span: *span,
        }
    }

    /// Returns `(EnumId, variant index)` when `callee` constructs a variant.
    pub(crate) fn enum_variant_target(
        &self,
        ctx: &FnCtx,
        callee: &Expr,
    ) -> Option<(EnumId, usize)> {
        match &callee.kind {
            ExprKind::Paren(inner) => self.enum_variant_target(ctx, inner),
            ExprKind::Member {
                object, property, ..
            } => {
                let symbol = self.enum_symbol_of_expr(ctx, object)?;
                let symbol = self.implementation_symbol(symbol);
                let enum_id = self.enum_ids.get(&symbol).copied()?;
                let variant = self.enum_variant_position(enum_id, &property.name)?;
                Some((enum_id, variant))
            }
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_value_symbol(ctx, callee.id, &ident.name)?;
                if let Some(pair) = self.enum_variant_ids.get(&symbol) {
                    return Some(*pair);
                }
                let enum_id = self.enum_ids.get(&symbol).copied()?;
                let variant = self.enum_variant_position(enum_id, &ident.name)?;
                Some((enum_id, variant))
            }
            _ => None,
        }
    }

    /// Resolves an expression naming an enum type in value position.
    pub(crate) fn enum_symbol_of_expr(&self, ctx: &FnCtx, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Paren(inner) => self.enum_symbol_of_expr(ctx, inner),
            ExprKind::Ident(ident) => {
                if let Some(symbol) = ctx.lookup_name(&ident.name) {
                    if self.enum_ids.contains_key(&symbol) {
                        return Some(symbol);
                    }
                }
                if let Some(symbol) = self.lookup_ident_symbol(ctx.module, expr.id, &ident.name) {
                    if self.enum_ids.contains_key(&symbol) {
                        return Some(symbol);
                    }
                }
                self.program
                    .enums
                    .iter()
                    .find(|item| item.name == ident.name)
                    .map(|item| item.symbol)
            }
            ExprKind::Member {
                object, property, ..
            } => {
                let parent = self.enum_symbol_of_namespace(ctx, object)?;
                let parent = self.implementation_symbol(parent);
                let symbol = self
                    .model
                    .symbols()
                    .lookup_member_in_namespace(parent, &property.name)?;
                self.enum_ids.contains_key(&symbol).then_some(symbol)
            }
            _ => None,
        }
    }

    pub(crate) fn enum_symbol_of_namespace(&self, ctx: &FnCtx, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Paren(inner) => self.enum_symbol_of_namespace(ctx, inner),
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_value_symbol(ctx, expr.id, &ident.name)?;
                matches!(
                    self.model.symbols().symbol(symbol).kind,
                    SymbolKind::Namespace | SymbolKind::Enum
                )
                .then_some(symbol)
            }
            ExprKind::Member {
                object, property, ..
            } => {
                let parent = self.enum_symbol_of_namespace(ctx, object)?;
                let symbol = self
                    .model
                    .symbols()
                    .lookup_member_in_namespace(parent, &property.name)?;
                matches!(
                    self.model.symbols().symbol(symbol).kind,
                    SymbolKind::Namespace | SymbolKind::Enum
                )
                .then_some(symbol)
            }
            _ => None,
        }
    }
}

fn optional_member(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => optional_member(inner),
        ExprKind::Member { optional, .. } | ExprKind::Index { optional, .. } => *optional,
        _ => false,
    }
}
