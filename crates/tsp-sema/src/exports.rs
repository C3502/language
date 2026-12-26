//! Pass 1: ESM export collection and linking.
//!
//! Collects export declarations and resolves local export lists, re-exports,
//! `export *`, and `export * as ns` in a monotone fixed point. Explicit
//! exports override star re-exports; missing names, duplicate exports, and
//! ambiguous star re-exports are diagnosed after resolution. Namespace scopes
//! for `import * as ns` and `export * as ns` are refreshed from final exports.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{ExportDeclaration, ExportKind, Ident};

use crate::link::{Linker, ModuleCtx};
use crate::module_graph::{specifier_text, ModuleId};
use crate::symbol::{
    duplicate_export, ExportTarget, ScopeId, ScopeKind, SymbolId, SymbolKind, SymbolTable,
};

/// Records a named export, merging compatible targets and diagnosing clashes.
pub(crate) fn record_named_export(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: ModuleId,
    name: &str,
    target: ExportTarget,
) {
    let existing = symbols
        .module_exports(module)
        .and_then(|exports| exports.named.get(name).copied());
    match existing {
        Some(existing) if existing.compatible(&target) => {
            let merged = existing.merge(target);
            symbols
                .exports_mut(module)
                .named
                .insert(name.to_string(), merged);
        }
        Some(existing) => duplicate_export(diagnostics, name, target.span, existing.span),
        None => {
            symbols
                .exports_mut(module)
                .named
                .insert(name.to_string(), target);
        }
    }
}

/// Records the default export, diagnosing a second default export.
pub(crate) fn record_default_export(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: ModuleId,
    target: ExportTarget,
) {
    let existing = symbols
        .module_exports(module)
        .and_then(|exports| exports.default.map(|export| export.span));
    if let Some(span) = existing {
        diagnostics.push(
            Diagnostic::error("duplicate default export")
                .with_code("E2002")
                .with_primary(target.span, "duplicate default export")
                .with_secondary(span, "previous default export here"),
        );
        return;
    }
    symbols.exports_mut(module).default = Some(target);
}

pub(crate) struct ExportSpec {
    name: Ident,
    alias: Option<Ident>,
    is_type_only: bool,
}

impl ExportSpec {
    fn exported_name(&self) -> &str {
        self.alias.as_ref().unwrap_or(&self.name).name.as_str()
    }
}

pub(crate) enum ExportSiteKind {
    Local(Vec<ExportSpec>),
    Reexport(Option<ModuleId>, String, Vec<ExportSpec>),
    Star(Option<ModuleId>),
    StarAs(Option<ModuleId>, Ident),
    Done,
}

pub(crate) struct ExportSite {
    module: ModuleId,
    scope: ScopeId,
    is_type_only: bool,
    kind: ExportSiteKind,
    span: Span,
}

struct StarCandidate {
    source: ModuleId,
    target: ExportTarget,
    span: Span,
}

pub(crate) struct ModuleState {
    module: ModuleId,
    explicit: HashSet<String>,
    star_candidates: HashMap<String, Vec<StarCandidate>>,
}

impl ModuleState {
    pub(crate) fn new(module: ModuleId, explicit: HashSet<String>) -> Self {
        Self {
            module,
            explicit,
            star_candidates: HashMap::new(),
        }
    }
}

impl Linker<'_> {
    pub(crate) fn collect_export(&mut self, declaration: &ExportDeclaration, ctx: ModuleCtx) {
        let kind = match &declaration.kind {
            ExportKind::Named(specifiers, source) => {
                let specs = specifiers
                    .iter()
                    .filter(|specifier| !specifier.name.name.is_empty())
                    .map(|specifier| ExportSpec {
                        name: specifier.name.clone(),
                        alias: specifier.alias.clone(),
                        is_type_only: declaration.is_type_only || specifier.is_type_only,
                    })
                    .collect();
                match source {
                    Some(source) => ExportSiteKind::Reexport(
                        self.graph.resolve_specifier(ctx.module, source),
                        specifier_text(source).to_string(),
                        specs,
                    ),
                    None => ExportSiteKind::Local(specs),
                }
            }
            ExportKind::All(alias, source) => {
                let target = self.graph.resolve_specifier(ctx.module, source);
                match alias {
                    Some(alias) => ExportSiteKind::StarAs(target, alias.clone()),
                    None => ExportSiteKind::Star(target),
                }
            }
        };
        self.exports.push(ExportSite {
            module: ctx.module,
            scope: ctx.scope,
            is_type_only: declaration.is_type_only,
            kind,
            span: declaration.span,
        });
    }

    pub(crate) fn resolve_exports(&mut self) -> bool {
        let mut sites = std::mem::take(&mut self.exports);
        let mut changed = false;
        for site in &mut sites {
            let state = &mut self.states[site.module.0 as usize];
            let mut finished = false;
            match &mut site.kind {
                ExportSiteKind::Done => finished = true,
                ExportSiteKind::Local(specs) => {
                    changed |= resolve_local_exports(
                        self.symbols,
                        self.diagnostics,
                        &mut self.span_refs,
                        state,
                        site.scope,
                        site.is_type_only,
                        specs,
                    );
                    finished = specs.is_empty();
                }
                ExportSiteKind::Reexport(target, _, specs) => {
                    if let Some(target_module) = *target {
                        changed |= resolve_reexport_specs(
                            self.symbols,
                            self.diagnostics,
                            &mut self.span_refs,
                            state,
                            target_module,
                            site.is_type_only,
                            specs,
                        );
                        finished = specs.is_empty();
                    } else {
                        specs.clear();
                    }
                }
                ExportSiteKind::Star(target) => {
                    if let Some(target_module) = *target {
                        changed |=
                            record_star_exports(self.symbols, state, target_module, site.span);
                    }
                }
                ExportSiteKind::StarAs(target, alias) => {
                    if let Some(target_module) = *target {
                        changed |= record_star_as(
                            self.symbols,
                            self.diagnostics,
                            state,
                            &mut self.namespaces,
                            &mut self.namespace_modules,
                            target_module,
                            alias,
                        );
                        finished = true;
                    }
                }
            }
            if finished {
                site.kind = ExportSiteKind::Done;
            }
        }
        self.exports = sites;
        changed
    }

    pub(crate) fn materialize_stars(&mut self) -> bool {
        let mut changed = false;
        for state in &mut self.states {
            for (name, candidates) in &state.star_candidates {
                if state.explicit.contains(name) || candidates.is_empty() {
                    continue;
                }
                let exists = self
                    .symbols
                    .module_exports(state.module)
                    .and_then(|exports| exports.named.get(name))
                    .is_some();
                if !exists {
                    self.symbols
                        .exports_mut(state.module)
                        .named
                        .insert(name.clone(), candidates[0].target);
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn report_unresolved_exports(&mut self) {
        for site in &self.exports {
            match &site.kind {
                ExportSiteKind::Local(specs) => {
                    for spec in specs {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "cannot export `{}`: no local binding",
                                spec.name.name
                            ))
                            .with_code("E2004")
                            .with_primary(spec.name.span, "no local binding"),
                        );
                    }
                }
                ExportSiteKind::Reexport(_, source, specs) => {
                    for spec in specs {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "module `{source}` has no exported member `{}`",
                                spec.name.name
                            ))
                            .with_code("E2004")
                            .with_primary(spec.name.span, "missing re-export"),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn report_star_ambiguities(&mut self) {
        for state in &self.states {
            for (name, candidates) in &state.star_candidates {
                if state.explicit.contains(name) {
                    continue;
                }
                let mut distinct: Vec<&StarCandidate> = Vec::new();
                for candidate in candidates {
                    let duplicate = distinct.iter().any(|existing| {
                        existing.target.value == candidate.target.value
                            && existing.target.ty == candidate.target.ty
                    });
                    if !duplicate {
                        distinct.push(candidate);
                    }
                }
                if distinct.len() > 1 {
                    self.diagnostics.push(
                        Diagnostic::error(format!("ambiguous re-export of `{name}`"))
                            .with_code("E2005")
                            .with_primary(distinct[1].span, "conflicting re-export")
                            .with_secondary(distinct[0].span, "first re-export here")
                            .with_note("add an explicit export to resolve the ambiguity"),
                    );
                }
            }
        }
    }

    /// Rebuilds every module-namespace scope from its target module's exports.
    pub(crate) fn refresh_namespaces(&mut self) {
        for &(scope, module) in &self.namespaces {
            let exports = self
                .symbols
                .module_exports(module)
                .cloned()
                .unwrap_or_default();
            let mut values = HashMap::new();
            let mut types = HashMap::new();
            let entries = exports.named.into_iter().chain(
                exports
                    .default
                    .map(|target| ("default".to_string(), target)),
            );
            for (name, target) in entries {
                if let Some(symbol) = target.value {
                    values.insert(name.clone(), symbol);
                }
                if let Some(symbol) = target.ty {
                    types.insert(name, symbol);
                }
            }
            let scope = self.symbols.scope_mut(scope);
            scope.value_bindings = values;
            scope.type_bindings = types;
        }
    }
}

fn resolve_local_exports(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    span_refs: &mut HashMap<Span, SymbolId>,
    state: &mut ModuleState,
    scope: ScopeId,
    site_type_only: bool,
    specs: &mut Vec<ExportSpec>,
) -> bool {
    let mut changed = false;
    specs.retain(|spec| {
        let type_only = site_type_only || spec.is_type_only;
        let (value, ty) = if type_only {
            (
                None,
                symbols
                    .lookup_type_in_scope(scope, &spec.name.name)
                    .or_else(|| symbols.lookup_value_in_scope(scope, &spec.name.name)),
            )
        } else {
            (
                symbols.lookup_value_in_scope(scope, &spec.name.name),
                symbols.lookup_type_in_scope(scope, &spec.name.name),
            )
        };
        if value.is_none() && ty.is_none() {
            return true;
        }
        for symbol in value.into_iter().chain(ty) {
            symbols.symbol_mut(symbol).is_exported = true;
        }
        let target = ExportTarget {
            value,
            ty,
            is_type_only: type_only || value.is_none(),
            span: spec.name.span,
        };
        record_export_spec_spans(span_refs, spec, target);
        add_explicit_export(symbols, diagnostics, state, spec.exported_name(), target);
        changed = true;
        false
    });
    changed
}

fn resolve_reexport_specs(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    span_refs: &mut HashMap<Span, SymbolId>,
    state: &mut ModuleState,
    target_module: ModuleId,
    site_type_only: bool,
    specs: &mut Vec<ExportSpec>,
) -> bool {
    let mut changed = false;
    specs.retain(|spec| {
        let Some(exported) = lookup_export(symbols, target_module, &spec.name.name) else {
            return true;
        };
        let type_only = site_type_only || spec.is_type_only;
        let (value, ty) = if type_only {
            (None, exported.ty.or(exported.value))
        } else {
            (exported.value, exported.ty)
        };
        let target = ExportTarget {
            value,
            ty,
            is_type_only: type_only || exported.is_type_only,
            span: spec.name.span,
        };
        record_export_spec_spans(span_refs, spec, target);
        add_explicit_export(symbols, diagnostics, state, spec.exported_name(), target);
        changed = true;
        false
    });
    changed
}

/// Records the exported name and any alias of an export specifier so
/// position queries resolve them to the underlying declaration.
fn record_export_spec_spans(
    span_refs: &mut HashMap<Span, SymbolId>,
    spec: &ExportSpec,
    target: ExportTarget,
) {
    let Some(symbol) = target.value.or(target.ty) else {
        return;
    };
    span_refs.entry(spec.name.span).or_insert(symbol);
    if let Some(alias) = &spec.alias {
        span_refs.entry(alias.span).or_insert(symbol);
    }
}

fn record_star_exports(
    symbols: &SymbolTable,
    state: &mut ModuleState,
    target_module: ModuleId,
    span: Span,
) -> bool {
    let Some(exports) = symbols.module_exports(target_module) else {
        return false;
    };
    let mut changed = false;
    for (name, target) in &exports.named {
        if state.explicit.contains(name) {
            continue;
        }
        let candidates = state.star_candidates.entry(name.clone()).or_default();
        let duplicate = candidates.iter().any(|candidate| {
            candidate.source == target_module
                && candidate.target.value == target.value
                && candidate.target.ty == target.ty
        });
        if !duplicate {
            candidates.push(StarCandidate {
                source: target_module,
                target: *target,
                span,
            });
            changed = true;
        }
    }
    changed
}

fn record_star_as(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    state: &mut ModuleState,
    namespaces: &mut Vec<(ScopeId, ModuleId)>,
    namespace_modules: &mut HashMap<SymbolId, ModuleId>,
    target_module: ModuleId,
    alias: &Ident,
) -> bool {
    if alias.name.is_empty() {
        return false;
    }
    let symbol = symbols.add_symbol(
        alias.name.clone(),
        SymbolKind::Namespace,
        state.module,
        alias.span,
        None,
        true,
    );
    let scope = symbols.add_scope(None, ScopeKind::Namespace(symbol));
    symbols.symbol_mut(symbol).namespace_scope = Some(scope);
    namespaces.push((scope, target_module));
    namespace_modules.insert(symbol, target_module);
    add_explicit_export(
        symbols,
        diagnostics,
        state,
        &alias.name,
        ExportTarget::both(symbol, alias.span),
    );
    true
}

pub(crate) fn lookup_export(
    symbols: &SymbolTable,
    module: ModuleId,
    name: &str,
) -> Option<ExportTarget> {
    let exports = symbols.module_exports(module)?;
    if name == "default" {
        exports.default
    } else {
        exports.named.get(name).copied()
    }
}

fn add_explicit_export(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    state: &mut ModuleState,
    name: &str,
    target: ExportTarget,
) {
    if name == "default" {
        record_default_export(symbols, diagnostics, state.module, target);
        return;
    }
    let was_explicit = state.explicit.contains(name);
    state.explicit.insert(name.to_string());
    let existing = symbols
        .module_exports(state.module)
        .and_then(|exports| exports.named.get(name).copied());
    let existing = if was_explicit { existing } else { None };
    let Some(existing) = existing else {
        symbols
            .exports_mut(state.module)
            .named
            .insert(name.to_string(), target);
        return;
    };
    if existing.compatible(&target) {
        let merged = existing.merge(target);
        symbols
            .exports_mut(state.module)
            .named
            .insert(name.to_string(), merged);
    } else {
        duplicate_export(diagnostics, name, target.span, existing.span);
    }
}
