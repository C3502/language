//! Scope, provider, injection, and escape helpers used during traversal.

use std::collections::HashSet;

use tsp_diagnostics::Diagnostic;
use tsp_diagnostics::Span;
use tsp_syntax::ast::{Annotation, Expr, ExprKind, Statement, VariableKind, VariableStmt};

use super::walk_symbols::{collect_call_nodes, collect_closure_symbols};
use super::{callable_injects_in, Analyzer, LexicalEnv, Offer};
use crate::check::{CapabilityAnnotation, ResolvedCall};
use crate::symbol::SymbolId;
use crate::ty::{CapabilityKey, TypeId};

impl Analyzer<'_> {
    pub(super) fn capability_macro_name(&self, annotation: &Annotation) -> Option<&'static str> {
        let symbol = self
            .analysis
            .span_refs
            .get(&annotation.name.span)
            .copied()?;
        let symbol = self.analysis.symbols.symbol(symbol);
        if symbol.kind != crate::SymbolKind::Macro || symbol.module != self.analysis.modules.std {
            return None;
        }
        match symbol.name.as_str() {
            "Inject" => Some("Inject"),
            "Provide" => Some("Provide"),
            _ => None,
        }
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

    pub(super) fn injected_binding_key(
        &mut self,
        statement: &Statement,
        symbol: SymbolId,
    ) -> Option<CapabilityKey> {
        let annotation = statement
            .annotations
            .iter()
            .find(|annotation| self.capability_macro_name(annotation) == Some("Inject"))?;
        let tag = self.annotation_tag(annotation).flatten();
        let ty = self.binding_type(symbol)?;
        Some(CapabilityKey { ty, tag })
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
        Some(CapabilityKey { ty, tag })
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
        callable_injects_in(self.arena(), ty, overload)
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
        callable_injects_in(self.arena(), ty, None)
    }

    pub(super) fn member_injects(&self, ty: TypeId) -> Vec<CapabilityKey> {
        callable_injects_in(self.arena(), ty, None)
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
        if !matches!(left.kind, ExprKind::Ident(_)) {
            return;
        }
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
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Reason {
            Direct,
            Closure,
            Instance,
            Promise,
        }

        let mut found: Vec<(SymbolId, Reason)> = Vec::new();

        // 1. The expression is the scoped binding itself.
        if let ExprKind::Ident(_) = &expr.kind {
            if let Some(symbol) = self.analysis.value_refs.get(&(module, expr.id)).copied() {
                if self.scoped.get(symbol).is_some() {
                    found.push((symbol, Reason::Direct));
                }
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
}
