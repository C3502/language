//! Lowering helpers for the capability channel.
//!
//! Capability values are represented by dedicated Core fields and never by
//! entries in ordinary argument vectors.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};
use tsp_sema::model::CapabilitySource;
use tsp_sema::ty::CapabilityKey;

impl Lowerer<'_> {
    pub(crate) fn core_capability(key: &CapabilityKey) -> CoreCapability {
        CoreCapability {
            ty: key.ty,
            tag: key.tag.clone(),
        }
    }

    pub(crate) fn capabilities_from_sema(&self, keys: &[CapabilityKey]) -> Vec<CoreCapability> {
        // Control-flow effects are resolved by `try ... catch` handlers rather
        // than through the runtime capability bag.
        let mut out: Vec<_> = keys
            .iter()
            .filter(|key| !key.is_effect())
            .map(Self::core_capability)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn set_symbol_capabilities(
        &mut self,
        func: FuncId,
        symbol: SymbolId,
        overload: Option<usize>,
    ) {
        let mut keys = self.model.effects().requirements_of(symbol).to_vec();
        if let Some(injected) = overload.and_then(|index| {
            let ty = self.model.type_of_symbol(symbol)?;
            match self.model.types().get(ty) {
                Type::OverloadSet(signatures) => signatures.get(index).and_then(|signature| {
                    match self.model.types().get(*signature) {
                        Type::Callable(callable) => Some(callable.injects.clone()),
                        _ => None,
                    }
                }),
                _ => None,
            }
        }) {
            keys = injected;
        }
        self.program.functions[func.0 as usize].capabilities = self.capabilities_from_sema(&keys);
    }

    pub(crate) fn set_span_capabilities(&mut self, func: FuncId, span: Span) {
        let keys = self.model.effects().closure_requirements_at(span).to_vec();
        self.program.functions[func.0 as usize].capabilities = self.capabilities_from_sema(&keys);
    }

    pub(crate) fn install_capability_slots(
        &mut self,
        ctx: &mut FnCtx,
        func: FuncId,
    ) -> Vec<CoreStmt> {
        let capabilities = self.program.functions[func.0 as usize].capabilities.clone();
        let function_span = self.program.functions[func.0 as usize].span;
        let mut prologue = Vec::with_capacity(capabilities.len());
        for (index, key) in capabilities.into_iter().enumerate() {
            let local = ctx.new_local();
            ctx.capability_locals.insert(key.clone(), local);
            let ty = key.ty;
            prologue.push(CoreStmt::Let {
                local,
                name: format!("$cap{index}"),
                mutable: false,
                ty,
                init: Some(CoreExpr {
                    kind: CoreExprKind::Capability { key },
                    ty,
                    span: function_span,
                }),
            });
        }
        prologue
    }

    pub(crate) fn capability_expr(
        &self,
        ctx: &FnCtx,
        key: &CoreCapability,
        span: Span,
    ) -> CoreExpr {
        let kind = ctx.capability_locals.get(key).copied().map_or_else(
            || CoreExprKind::Capability { key: key.clone() },
            CoreExprKind::Local,
        );
        CoreExpr {
            kind,
            ty: key.ty,
            span,
        }
    }

    /// Lowers the provider expressions selected for one call site.
    pub(crate) fn call_capability_arguments(
        &mut self,
        ctx: &mut FnCtx,
        module: ModuleId,
        node: NodeId,
        span: Span,
    ) -> Vec<CoreCapabilityArgument> {
        let resolutions = self.model.effects().resolutions_at(module, node).to_vec();
        let mut out = Vec::with_capacity(resolutions.len());
        for resolution in resolutions {
            // Control-flow effects never travel through the capability bag:
            // no runtime value can represent a `try ... catch` handler.
            // The receiver binding lowers to `undefined` and every
            // `h.op(...)` becomes `PerformEffect`, dispatched by the
            // dynamically enclosing handler driver.
            if resolution.key.is_effect() {
                continue;
            }
            let key = Self::core_capability(&resolution.key);
            let value = match resolution.source {
                CapabilitySource::LocalProvide { symbol }
                | CapabilitySource::ClosureCapture { provider: symbol } => {
                    let info = self.model.symbols().symbol(symbol);
                    let kind =
                        self.resolve_symbol_value(ctx, symbol, &info.name, resolution.key.ty);
                    CoreExpr {
                        kind,
                        ty: resolution.key.ty,
                        span,
                    }
                }
                CapabilitySource::FunctionParameter { .. } => self.capability_expr(ctx, &key, span),
            };
            if !out
                .iter()
                .any(|existing: &CoreCapabilityArgument| existing.key == key)
            {
                out.push(CoreCapabilityArgument {
                    key,
                    value: Box::new(value),
                });
            }
        }
        out
    }

    pub(crate) fn attach_capabilities(
        &self,
        kind: CoreExprKind,
        capabilities: Vec<CoreCapabilityArgument>,
    ) -> CoreExprKind {
        if capabilities.is_empty() {
            return kind;
        }
        match kind {
            CoreExprKind::Call { callee, args } => CoreExprKind::CallCap {
                callee,
                args,
                capabilities,
            },
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => CoreExprKind::CallMethodCap {
                object,
                method,
                optional,
                args,
                capabilities,
            },
            CoreExprKind::New {
                class,
                ctor,
                is_super,
                args,
            } => CoreExprKind::NewCap {
                class,
                ctor,
                is_super,
                args,
                capabilities,
            },
            CoreExprKind::NewValue {
                callee,
                args,
                targets,
            } => CoreExprKind::NewValueCap {
                callee,
                args,
                targets,
                capabilities,
            },
            other => other,
        }
    }

    pub(crate) fn attach_expr_capabilities(
        &self,
        mut expr: CoreExpr,
        capabilities: Vec<CoreCapabilityArgument>,
    ) -> CoreExpr {
        expr.kind = self.attach_capabilities(expr.kind, capabilities);
        expr
    }

    /// Lowers an uninitialized `@Inject const` binding from the selected
    /// capability provider. This helper only runs when sema recorded a
    /// binding resolution, so ordinary uninitialized declarations keep their
    /// existing diagnostics and lowering path.
    pub(crate) fn lower_injected_binding(
        &mut self,
        ctx: &mut FnCtx,
        statement: &Statement,
        variable: &tsp_syntax::ast::VariableStmt,
    ) -> Option<Vec<CoreStmt>> {
        if variable.default.is_some() {
            return None;
        }
        let resolution = self
            .model
            .effects()
            .resolutions_at(ctx.module, statement.id)
            .first()?
            .clone();
        let BindingPattern::Ident { name, .. } = &variable.pattern else {
            return None;
        };
        let symbol = self.symbol_at_span(ctx.module, name.span)?;
        let local = ctx.alloc_symbol_local(symbol);
        ctx.bind_name(name.name.clone(), symbol);
        let key = Self::core_capability(&resolution.key);
        let value = match resolution.source {
            CapabilitySource::LocalProvide { symbol }
            | CapabilitySource::ClosureCapture { provider: symbol } => {
                let info = self.model.symbols().symbol(symbol);
                let kind = self.resolve_symbol_value(ctx, symbol, &info.name, resolution.key.ty);
                CoreExpr {
                    kind,
                    ty: resolution.key.ty,
                    span: statement.span,
                }
            }
            CapabilitySource::FunctionParameter { .. } if resolution.key.is_effect() => {
                // The receiver binding only marks a control-flow effect; every
                // `h.op(...)` is rewritten to `PerformEffect` by lowering.
                CoreExpr::undefined(resolution.key.ty, statement.span)
            }
            CapabilitySource::FunctionParameter { .. } => {
                self.capability_expr(ctx, &key, statement.span)
            }
        };
        Some(vec![CoreStmt::Let {
            local,
            name: name.name.clone(),
            mutable: false,
            ty: resolution.key.ty,
            init: Some(value),
        }])
    }
}
