//! Scope, provider, injection, and escape helpers used during traversal.

use std::collections::HashSet;

use tsp_diagnostics::Diagnostic;
use tsp_diagnostics::Span;
use tsp_syntax::ast::{Annotation, Expr, ExprKind, Statement, VariableKind, VariableStmt};

use super::walk_symbols::{collect_call_nodes, collect_closure_symbols};
use super::{callable_injects_in, Analyzer, LexicalEnv, Offer};
use crate::check::{CapabilityAnnotation, ResolvedCall};
use crate::symbol::SymbolId;
use crate::ty::{CapabilityKey, Type, TypeId};

impl Analyzer<'_> {
    /// Records which parameter bindings are forwarded through this callable's
    /// `@Forward` contract.
    pub(super) fn register_inject_param_symbols(
        &mut self,
        owner: &super::EffectNode,
        params: &[tsp_syntax::ast::Parameter],
        indices: &[usize],
    ) {
        let mut symbols = HashSet::new();
        for index in indices {
            let Some(param) = params.get(*index) else {
                continue;
            };
            if let tsp_syntax::ast::BindingPattern::Ident { name, .. } = &param.pattern {
                if let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() {
                    symbols.insert(symbol);
                }
            }
        }
        if !symbols.is_empty() {
            self.inject_param_symbols.insert(owner.clone(), symbols);
        }
    }

    /// True when `expr` directly names a non-escaping callback parameter
    /// forwarded by `owner`'s `@Forward` contract.
    pub(super) fn is_owner_inject_param(
        &self,
        module: crate::ModuleId,
        owner: Option<&super::EffectNode>,
        expr: &Expr,
    ) -> bool {
        let Some(owner) = owner else {
            return false;
        };
        let Some(symbols) = self.inject_param_symbols.get(owner) else {
            return false;
        };
        let mut expr = expr;
        loop {
            match &expr.kind {
                ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => expr = inner,
                ExprKind::Ident(ident) => {
                    return self
                        .analysis
                        .value_refs
                        .get(&(module, expr.id))
                        .or_else(|| self.analysis.span_refs.get(&ident.span))
                        .is_some_and(|symbol| symbols.contains(symbol));
                }
                _ => return false,
            }
        }
    }

    pub(super) fn capability_macro_name(&self, annotation: &Annotation) -> Option<&'static str> {
        ["Inject", "Provide"]
            .into_iter()
            .find(|name| crate::is_std_macro_annotation(self.analysis, annotation, name))
    }

    pub(super) fn annotation_tag(&self, annotation: &Annotation) -> Option<Option<String>> {
        match self.checked.capability_annotations.get(&annotation.span) {
            Some(CapabilityAnnotation::InjectBinding { tag }) => Some(tag.clone()),
            _ => {
                if self.capability_macro_name(annotation) == Some("Inject") {
                    Some(None)
                } else {
                    None
                }
            }
        }
    }

    pub(super) fn record_scoped_declaration(
        &mut self,
        statement: &Statement,
        variable: &VariableStmt,
        symbol: SymbolId,
        depth: usize,
    ) {
        if variable.kind != VariableKind::Using {
            return;
        }
        if statement
            .annotations
            .iter()
            .any(|annotation| self.capability_macro_name(annotation) == Some("Provide"))
        {
            self.scoped.record(symbol, variable.span, depth);
        }
    }

    pub(super) fn install_provides(
        &mut self,
        statement: &Statement,
        variable: &VariableStmt,
        symbol: Option<SymbolId>,
        env: &mut LexicalEnv,
        locals: &HashSet<SymbolId>,
        depth: usize,
    ) {
        let Some(symbol) = symbol else {
            return;
        };
        for annotation in &statement.annotations {
            if self.capability_macro_name(annotation) != Some("Provide") {
                continue;
            }
            if variable.kind == VariableKind::Using {
                self.scoped.record(symbol, statement.span, depth);
            }
            let Some(CapabilityAnnotation::Provide { keys }) =
                self.checked.capability_annotations.get(&annotation.span)
            else {
                continue;
            };
            for key in keys {
                if let Some(previous) = env.offers.get(key) {
                    if locals.contains(&previous.symbol) && previous.symbol != symbol {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "duplicate `@Provide` for capability {} in the same lexical block",
                                self.display_key(key.clone())
                            ))
                            .with_code("E4074")
                            .with_primary(annotation.span, "capability is already provided here")
                            .with_secondary(
                                self.analysis.symbols.symbol(previous.symbol).decl_span,
                                "previous provider",
                            ),
                        );
                    }
                }
                env.offers.insert(key.clone(), Offer { symbol });
            }
        }
    }

    /// Capability keys requested by one local `@Inject` binding.
    ///
    /// An effect handle is expanded per operation, just like
    /// `@Inject(Eff)` on a declaration. This is what lets a handler suppress
    /// exactly the operation performed in its `try` body while all remaining
    /// operations keep propagating outward.
    pub(super) fn injected_binding_keys(
        &mut self,
        statement: &Statement,
        symbol: SymbolId,
    ) -> Vec<CapabilityKey> {
        let Some(annotation) = statement
            .annotations
            .iter()
            .find(|annotation| self.capability_macro_name(annotation) == Some("Inject"))
        else {
            return Vec::new();
        };
        let tag = self.annotation_tag(annotation).flatten();
        let Some(ty) = self.binding_type(symbol) else {
            return Vec::new();
        };
        let effect = match self.arena().get(ty) {
            Type::Nominal { symbol, .. } if self.world.registry.is_effect(*symbol) => Some(*symbol),
            _ => None,
        };
        // An effect handle is a call-only, non-escaping local binding. Merely
        // declaring it requests nothing: requirements come from the actual
        // `handle.operation(...)` calls, which lets a handler eliminate one
        // operation without suppressing unrelated operations of the same
        // effect.
        if effect.is_some() {
            Vec::new()
        } else {
            vec![CapabilityKey::new(ty, tag)]
        }
    }

    pub(super) fn injected_field_key(
        &mut self,
        annotations: &[Annotation],
        symbol: SymbolId,
    ) -> Option<CapabilityKey> {
        let annotation = annotations
            .iter()
            .find(|annotation| self.capability_macro_name(annotation) == Some("Inject"))?;
        let tag = self.annotation_tag(annotation).flatten();
        let ty = self.binding_type(symbol)?;
        Some(CapabilityKey::new(ty, tag))
    }

    pub(super) fn binding_type(&self, symbol: SymbolId) -> Option<TypeId> {
        self.checked
            .binding_types
            .get(&symbol)
            .copied()
            .or_else(|| self.world.value_types.get(&symbol).copied())
            .filter(|ty| !matches!(*ty, TypeId::UNKNOWN | TypeId::ERROR))
    }

    /// Capability keys declared on the callee of one call expression.
    pub(super) fn call_inject_keys(
        &self,
        module: crate::ModuleId,
        node: tsp_syntax::ast::NodeId,
    ) -> Vec<CapabilityKey> {
        let (symbol, overload) = match self.checked.resolved_calls.get(&(module, node)) {
            Some(ResolvedCall::Function {
                symbol,
                overload_index,
            }) => (Some(*symbol), Some(*overload_index)),
            Some(ResolvedCall::Method {
                owner,
                name,
                overload_index,
            }) => (
                self.analysis
                    .symbols
                    .lookup_member_in_namespace(*owner, name),
                Some(*overload_index),
            ),
            _ => (None, None),
        };
        let Some(symbol) = symbol else {
            return Vec::new();
        };
        let Some(ty) = self.binding_type(symbol) else {
            return Vec::new();
        };
        callable_injects_in(self.arena(), &self.world.registry, ty, overload)
    }

    pub(super) fn declared_injects(&self, symbol: SymbolId) -> Vec<CapabilityKey> {
        let Some(ty) = self.binding_type(symbol).or_else(|| {
            self.world
                .value_types
                .get(&symbol)
                .copied()
                .filter(|ty| !matches!(*ty, TypeId::UNKNOWN | TypeId::ERROR))
        }) else {
            return Vec::new();
        };
        callable_injects_in(self.arena(), &self.world.registry, ty, None)
    }

    pub(super) fn member_injects(&self, ty: TypeId) -> Vec<CapabilityKey> {
        callable_injects_in(self.arena(), &self.world.registry, ty, None)
    }

    /// Callback parameter slots whose capabilities this call forwards to the
    /// caller. The selected overload comes from the semantic call resolution;
    /// callable values use the function type already synthesized by checking.
    pub(super) fn call_inject_params(
        &self,
        callee_ty: TypeId,
        resolved: Option<&ResolvedCall>,
        overload: Option<usize>,
    ) -> Vec<usize> {
        let mut params = match resolved {
            Some(ResolvedCall::Function { symbol, .. }) => self
                .binding_type(*symbol)
                .map(|ty| {
                    crate::effects::callable_inject_params_in(
                        self.arena(),
                        &self.world.registry,
                        ty,
                        overload,
                    )
                })
                .unwrap_or_default(),
            Some(ResolvedCall::Method { owner, name, .. }) => self
                .world
                .registry
                .member(*owner, name)
                .and_then(|member| overload.and_then(|index| member.overloads.get(index)))
                .map(|signature| {
                    crate::effects::callable_inject_params_in(
                        self.arena(),
                        &self.world.registry,
                        signature.ty,
                        None,
                    )
                })
                .unwrap_or_default(),
            Some(ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            }) => self
                .world
                .registry
                .class(*class_symbol)
                .and_then(|class| class.constructors.get(*overload_index))
                .map(|constructor| constructor.inject_params.clone())
                .unwrap_or_default(),
            Some(ResolvedCall::ConstructValue { targets }) => {
                let mut params = Vec::new();
                for (class, index) in targets {
                    if let Some(constructor) = self
                        .world
                        .registry
                        .class(*class)
                        .and_then(|class| class.constructors.get(*index))
                    {
                        params.extend(constructor.inject_params.iter().copied());
                    }
                }
                params.sort_unstable();
                params.dedup();
                params
            }
            _ => crate::effects::callable_inject_params_in(
                self.arena(),
                &self.world.registry,
                callee_ty,
                overload,
            ),
        };
        params.sort_unstable();
        params.dedup();
        params
    }

    /// Requirements declared by the parameter type at `param_index` of the
    /// selected callee (`@Inject(...)` on a callback parameter's function
    /// type). Call-site forwardng subtracts these from the supplied callback's
    /// own requirements: `injects(arg) \ injects(param_type)`.
    pub(super) fn call_param_injects(
        &self,
        callee_ty: TypeId,
        resolved: Option<&ResolvedCall>,
        overload: Option<usize>,
        param_index: usize,
    ) -> Vec<CapabilityKey> {
        let param_ty = match resolved {
            Some(ResolvedCall::Function { symbol, .. }) => {
                self.binding_type(*symbol).and_then(|ty| {
                    selected_callable_param_type(
                        self.arena(),
                        &self.world.registry,
                        ty,
                        overload,
                        param_index,
                    )
                })
            }
            Some(ResolvedCall::Method { owner, name, .. }) => self
                .world
                .registry
                .member(*owner, name)
                .and_then(|member| overload.and_then(|index| member.overloads.get(index)))
                .and_then(|signature| {
                    selected_callable_param_type(
                        self.arena(),
                        &self.world.registry,
                        signature.ty,
                        None,
                        param_index,
                    )
                }),
            Some(ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            }) => self
                .world
                .registry
                .class(*class_symbol)
                .and_then(|class| class.constructors.get(*overload_index))
                .and_then(|constructor| constructor.params.get(param_index))
                .map(|param| param.ty),
            Some(ResolvedCall::ConstructValue { targets }) => {
                targets.iter().find_map(|(class, index)| {
                    self.world
                        .registry
                        .class(*class)
                        .and_then(|class| class.constructors.get(*index))
                        .and_then(|constructor| constructor.params.get(param_index))
                        .map(|param| param.ty)
                })
            }
            _ => selected_callable_param_type(
                self.arena(),
                &self.world.registry,
                callee_ty,
                overload,
                param_index,
            ),
        };
        param_ty
            .map(|ty| callable_injects_in(self.arena(), &self.world.registry, ty, None))
            .unwrap_or_default()
    }

    pub(super) fn check_scoped_return(
        &mut self,
        expr: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        depth: usize,
        span: Span,
    ) {
        let _ = depth;
        self.report_scoped_escape(expr, env, module, span);
    }

    pub(super) fn check_scoped_assignment(
        &mut self,
        left: &Expr,
        right: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        depth: usize,
    ) {
        match &left.kind {
            ExprKind::Ident(_) => {
                // Only assignments that write to a binding declared outside the
                // current lexical block can let a scoped value escape. A local
                // variable of the same block stays inside the block.
                let lhs = self.analysis.value_refs.get(&(module, left.id)).copied();
                let outer = match lhs {
                    Some(symbol) => self.decl_depths.get(&symbol).copied().unwrap_or(0) < depth,
                    None => true,
                };
                if outer {
                    self.report_scoped_escape(right, env, module, left.span);
                }
            }
            // Writing through a property or index of an object that outlives
            // the block stores the scoped value into that outer container.
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                let container_depth = self.root_declaration_depth(object, module);
                self.report_scoped_escape_limited(
                    right,
                    env,
                    module,
                    left.span,
                    Some(container_depth),
                );
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.check_scoped_assignment(inner, right, env, module, depth);
            }
            _ => {}
        }
    }

    /// Lexical block depth at which the root object of a property/index chain
    /// was declared. Objects that are not tracked local bindings (`this`,
    /// parameters, globals, call results) report `0`, the outermost depth.
    pub(super) fn root_declaration_depth(&self, expr: &Expr, module: crate::ModuleId) -> usize {
        match &expr.kind {
            ExprKind::Ident(_) => match self.analysis.value_refs.get(&(module, expr.id)).copied() {
                Some(symbol) => self.decl_depths.get(&symbol).copied().unwrap_or(0),
                None => 0,
            },
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                self.root_declaration_depth(object, module)
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.root_declaration_depth(inner, module)
            }
            // `this`, `super`, parameters, globals, and temporaries are all
            // treated as outliving the innermost scoped binding.
            _ => 0,
        }
    }

    /// Rejects passing a scoped `@Provide using` value to a mutating method of
    /// an outer-scope container (`outer.items.push(resource)`,
    /// `outer.set(resource)`, ...). Read-only calls on the resource itself and
    /// `resource.query()` style calls stay valid.
    pub(super) fn check_scoped_call(
        &mut self,
        callee: &Expr,
        args: &[tsp_syntax::ast::Argument],
        env: &LexicalEnv,
        module: crate::ModuleId,
        span: Span,
    ) {
        let ExprKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        if !is_container_mutator(&property.name) {
            return;
        }
        let container_depth = self.root_declaration_depth(object, module);
        for argument in args {
            self.report_scoped_escape_limited(
                &argument.expr,
                env,
                module,
                span,
                Some(container_depth),
            );
        }
    }

    /// Reports every way `expr` can let a `@Provide using` / `@Provide await
    /// using` binding outlive its lexical block:
    /// 1. the binding value itself is returned or stored;
    /// 2. a closure that captures the binding leaves the block;
    /// 3. a class instance whose injected field or constructor received the
    ///    scoped binding is returned or stored;
    /// 4. a call that consumed the scoped binding is returned as an unawaited
    ///    `Promise` (the fix is `return await call()`).
    pub(super) fn report_scoped_escape(
        &mut self,
        expr: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        span: Span,
    ) {
        self.report_scoped_escape_limited(expr, env, module, span, None);
    }

    /// Reports scoped escapes in `expr`, optionally restricted to bindings
    /// declared deeper than `min_binding_depth`. A value stored into a
    /// container declared at depth `d` only escapes when the binding lives in
    /// a strictly inner block (`binding.depth > d`).
    fn report_scoped_escape_limited(
        &mut self,
        expr: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        span: Span,
        min_binding_depth: Option<usize>,
    ) {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Reason {
            Direct,
            Closure,
            Instance,
            Promise,
        }

        let mut found: Vec<(SymbolId, Reason)> = Vec::new();

        // 1. The expression is the scoped binding itself, possibly wrapped in
        // container literals such as `[resource]` or `{ slot: resource }`.
        let mut direct = Vec::new();
        self.collect_direct_scoped_symbols(expr, module, &mut direct);
        for symbol in direct {
            if self.scoped.get(symbol).is_some() {
                found.push((symbol, Reason::Direct));
            }
        }

        // 2. Closures nested in the expression that reference a scoped binding.
        let mut closure_symbols = Vec::new();
        collect_closure_symbols(self.analysis, module, expr, &mut closure_symbols);
        for symbol in closure_symbols {
            if self.scoped.get(symbol).is_some() {
                found.push((symbol, Reason::Closure));
            }
        }

        // 3 & 4. Calls resolved against a scoped provider.
        let mut call_nodes = Vec::new();
        collect_call_nodes(expr, false, &mut call_nodes);
        for &(node, awaited) in &call_nodes {
            let constructed = matches!(
                self.checked.resolved_calls.get(&(module, node)),
                Some(ResolvedCall::Constructor { .. }) | Some(ResolvedCall::ConstructValue { .. })
            );
            if let Some(resolutions) = self.resolutions.get(&(module, node)) {
                for resolution in resolutions {
                    let crate::effects::CapabilitySource::LocalProvide { symbol } =
                        &resolution.source
                    else {
                        continue;
                    };
                    if self.scoped.get(*symbol).is_none() {
                        continue;
                    }
                    if constructed {
                        found.push((*symbol, Reason::Instance));
                    } else if !awaited {
                        found.push((*symbol, Reason::Promise));
                    }
                }
            }
            // The call graph has not been propagated yet while walking, so
            // derive the callee's contract directly from its declaration.
            if !constructed && !awaited {
                for key in self.call_inject_keys(module, node) {
                    if let Some(offer) = env.offers.get(&key) {
                        if self.scoped.get(offer.symbol).is_some() {
                            found.push((offer.symbol, Reason::Promise));
                        }
                    }
                }
            }
        }

        // 3b. Constructed class instances whose constructor requirements are
        // satisfied by a scoped provider in the current environment.
        for &(node, _) in &call_nodes {
            let constructed: Vec<SymbolId> = match self.checked.resolved_calls.get(&(module, node))
            {
                Some(ResolvedCall::Constructor { class_symbol, .. }) => vec![*class_symbol],
                Some(ResolvedCall::ConstructValue { targets }) => {
                    targets.iter().map(|(class, _)| *class).collect()
                }
                _ => Vec::new(),
            };
            for class in constructed {
                let mut seen = HashSet::new();
                let requirements = self.collect_class_requirements(class, &mut seen);
                for key in requirements {
                    if let Some(offer) = env.offers.get(&key) {
                        if self.scoped.get(offer.symbol).is_some() {
                            found.push((offer.symbol, Reason::Instance));
                        }
                    }
                }
            }
        }

        for (symbol, reason) in found {
            let Some(binding) = self.scoped.get(symbol).cloned() else {
                continue;
            };
            if let Some(min_depth) = min_binding_depth {
                if binding.depth <= min_depth {
                    continue;
                }
            }
            let (message, hint) = match reason {
                Reason::Direct | Reason::Closure => (
                    "`@Provide using` binding escapes its lexical block through a returned or captured value",
                    "this `@Provide using` binding is scoped to its lexical block",
                ),
                Reason::Instance => (
                    "class instance holding a `@Provide using` binding escapes its lexical block",
                    "this `@Provide using` binding is scoped to its lexical block",
                ),
                Reason::Promise => (
                    "Promise derived from a `@Provide using` binding escapes its lexical block without `await`",
                    "await the asynchronous call before leaving this scoped block",
                ),
            };
            self.scoped.escape(&binding, span, message, Some(hint));
        }
    }

    /// Collects identifiers that directly evaluate to a binding (unwrapping
    /// parentheses, casts, conditional branches, and array literals) without
    /// descending into calls or member accesses, so `resource.query()` does not
    /// count as returning the resource itself.
    fn collect_direct_scoped_symbols(
        &self,
        expr: &Expr,
        module: crate::ModuleId,
        out: &mut Vec<SymbolId>,
    ) {
        match &expr.kind {
            ExprKind::Ident(_) => {
                if let Some(symbol) = self.analysis.value_refs.get(&(module, expr.id)).copied() {
                    out.push(symbol);
                }
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.collect_direct_scoped_symbols(inner, module, out);
            }
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.collect_direct_scoped_symbols(&element.expr, module, out);
                }
            }
            ExprKind::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                self.collect_direct_scoped_symbols(then_branch, module, out);
                self.collect_direct_scoped_symbols(else_branch, module, out);
            }
            _ => {}
        }
    }
}

/// Selects the parameter type at `param_index` from a callable, overload set,
/// or callable union/intersection.
fn selected_callable_param_type(
    arena: &crate::ty::TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    overload: Option<usize>,
    param_index: usize,
) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(callable) => callable.params.get(param_index).map(|param| param.ty),
        Type::OverloadSet(signatures) => {
            let signature = overload
                .and_then(|index| signatures.get(index))
                .or_else(|| signatures.first())
                .copied()?;
            selected_callable_param_type(arena, registry, signature, None, param_index)
        }
        Type::Union(items) | Type::Intersection(items) => items.iter().find_map(|item| {
            selected_callable_param_type(arena, registry, *item, overload, param_index)
        }),
        Type::Nominal { symbol, args } => {
            let signatures = registry.call_signatures(*symbol)?;
            let signature = overload
                .and_then(|index| signatures.get(index))
                .or_else(|| signatures.first())?;
            let param_ty = signature.params.get(param_index)?.ty;
            let subst = super::nominal_subst(registry, *symbol, args);
            Some(arena.substitute_lookup(param_ty, &subst))
        }
        _ => None,
    }
}

/// Names of methods that store an argument into the receiver container.
/// Calls to these methods are the mutating-container escape channel for both
/// scoped resources and `Scoped Promise` values.
pub(super) fn is_container_mutator(name: &str) -> bool {
    matches!(
        name,
        "push"
            | "unshift"
            | "splice"
            | "fill"
            | "copyWithin"
            | "set"
            | "add"
            | "insert"
            | "append"
            | "prepend"
            | "put"
            | "putIfAbsent"
            | "enqueue"
            | "pushBack"
            | "push_back"
            | "update"
    )
}
