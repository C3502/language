//! Pass 1: ESM import binding and export linking.
//!
//! Starting from the declarations collected by [`crate::collect`], this pass
//! binds imports and resolves local export lists, re-exports, `export *`, and
//! `export * as ns` in a monotone fixed point so cyclic modules terminate.
//! Explicit exports override star re-exports; missing names and ambiguous star
//! re-exports are diagnosed once after the fixed point. Finally the six Prelude
//! names are injected into the root Prelude scope using the exact `std` symbols.

use std::collections::HashMap;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    Declaration, Ident, ImportDeclaration, ModuleItem, NamespaceItem, Statement, StmtKind,
};

use crate::exports::{lookup_export, ModuleState};
use crate::module_graph::{specifier_text, ModuleGraph, ModuleId};
use crate::stdlib::PRELUDE_NAMES;
use crate::symbol::{
    duplicate_declaration, namespace_scope_for, ExportTarget, ScopeId, ScopeKind, SymbolId,
    SymbolKind, SymbolTable,
};

/// Records a named export, merging compatible targets and diagnosing clashes.
struct ImportRequest {
    module: ModuleId,
    scope: ScopeId,
    target: Option<ModuleId>,
    source: String,
    kind: ImportKind,
    is_type_only: bool,
    span: Span,
    resolved: bool,
}

enum ImportKind {
    Default(Ident),
    /// `imported`, `local`.
    Named(Ident, Ident),
    Namespace(Ident),
}

#[derive(Copy, Clone)]
pub(crate) struct ModuleCtx {
    pub(crate) module: ModuleId,
    pub(crate) scope: ScopeId,
}

pub(crate) struct Linker<'a> {
    pub(crate) symbols: &'a mut SymbolTable,
    pub(crate) diagnostics: &'a mut DiagnosticBag,
    pub(crate) graph: &'a ModuleGraph,
    module_scopes: &'a HashMap<ModuleId, ScopeId>,
    pub(crate) span_refs: HashMap<Span, SymbolId>,
    imports: Vec<ImportRequest>,
    pub(crate) exports: Vec<crate::exports::ExportSite>,
    pub(crate) states: Vec<ModuleState>,
    pub(crate) namespaces: Vec<(ScopeId, ModuleId)>,
    /// Synthetic namespace symbol for each module, used as the nominal type
    /// identity of `typeof import("./m")` and dynamic `import("./m")`.
    pub(crate) module_namespaces: HashMap<ModuleId, SymbolId>,
    /// Maps every namespace symbol (including `import * as` and `export * as`
    /// aliases) to the module whose exports it mirrors.
    pub(crate) namespace_modules: HashMap<SymbolId, ModuleId>,
}

/// Output of Pass 1 linking.
pub(crate) struct LinkOutput {
    pub(crate) span_refs: HashMap<Span, SymbolId>,
    pub(crate) module_namespaces: HashMap<ModuleId, SymbolId>,
    pub(crate) namespace_modules: HashMap<SymbolId, ModuleId>,
}

pub(crate) fn link_modules(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    graph: &ModuleGraph,
    module_scopes: &HashMap<ModuleId, ScopeId>,
    prelude: ScopeId,
    span_refs: HashMap<Span, SymbolId>,
) -> LinkOutput {
    let mut linker = Linker {
        symbols,
        diagnostics,
        graph,
        module_scopes,
        span_refs,
        imports: Vec::new(),
        exports: Vec::new(),
        states: Vec::new(),
        namespaces: Vec::new(),
        module_namespaces: HashMap::new(),
        namespace_modules: HashMap::new(),
    };
    linker.run(prelude);
    LinkOutput {
        span_refs: linker.span_refs,
        module_namespaces: linker.module_namespaces,
        namespace_modules: linker.namespace_modules,
    }
}

impl Linker<'_> {
    fn run(&mut self, prelude: ScopeId) {
        self.collect_all();
        self.allocate_module_namespaces();
        self.states = self
            .graph
            .iter()
            .map(|module| {
                let explicit = self
                    .symbols
                    .module_exports(module.id)
                    .map(|exports| exports.named.keys().cloned().collect())
                    .unwrap_or_default();
                ModuleState::new(module.id, explicit)
            })
            .collect();
        let limit = (self.graph.len() * 4 + 16).max(32);
        for _ in 0..limit {
            let mut changed = self.resolve_imports();
            changed |= self.resolve_exports();
            changed |= self.materialize_stars();
            self.refresh_namespaces();
            if !changed {
                break;
            }
        }
        self.report_unresolved_imports();
        self.report_unresolved_exports();
        self.report_star_ambiguities();
        self.inject_prelude(self.graph.std, prelude);
    }

    /// Allocates one synthetic namespace symbol per module. The symbol is the
    /// canonical type identity of the module namespace: `typeof import("./m")`,
    /// dynamic `import("./m")`, and `import * as ns` all refer to it.
    fn allocate_module_namespaces(&mut self) {
        let modules: Vec<(ModuleId, String, Span)> = self
            .graph
            .iter()
            .map(|module| {
                (
                    module.id,
                    module.specifier.clone(),
                    Span::empty(module.source_id, 0),
                )
            })
            .collect();
        for (module, specifier, span) in modules {
            let symbol =
                self.symbols
                    .add_synthetic_symbol(specifier, SymbolKind::Namespace, module, span);
            let scope = self.symbols.add_scope(None, ScopeKind::Namespace(symbol));
            self.symbols.symbol_mut(symbol).namespace_scope = Some(scope);
            self.namespaces.push((scope, module));
            self.module_namespaces.insert(module, symbol);
            self.namespace_modules.insert(symbol, module);
        }
    }

    fn collect_all(&mut self) {
        let graph = self.graph;
        for module in graph.iter() {
            self.symbols.exports_mut(module.id);
            let ctx = ModuleCtx {
                module: module.id,
                scope: self.module_scopes[&module.id],
            };
            for item in &module.ast.items {
                match item {
                    ModuleItem::Import(declaration) => self.collect_imports(declaration, ctx),
                    ModuleItem::Export(declaration) => self.collect_export(declaration, ctx),
                    ModuleItem::Statement(statement) => {
                        self.collect_statement_imports(statement, ctx);
                    }
                    ModuleItem::ExportDefault(_) => {}
                }
            }
        }
    }

    fn add_import(
        &mut self,
        ctx: ModuleCtx,
        target: Option<ModuleId>,
        source: &str,
        kind: ImportKind,
        span: Span,
        is_type_only: bool,
    ) {
        self.imports.push(ImportRequest {
            module: ctx.module,
            scope: ctx.scope,
            target,
            source: source.to_string(),
            kind,
            is_type_only,
            span,
            resolved: false,
        });
    }

    fn collect_imports(&mut self, declaration: &ImportDeclaration, ctx: ModuleCtx) {
        let Some(clause) = &declaration.clause else {
            return;
        };
        let target = self
            .graph
            .resolve_specifier(ctx.module, &declaration.source);
        let source = specifier_text(&declaration.source);
        let source = source.as_ref();
        if let Some(local) = &clause.default {
            if !local.name.is_empty() {
                self.add_import(
                    ctx,
                    target,
                    source,
                    ImportKind::Default(local.clone()),
                    local.span,
                    declaration.is_type_only,
                );
            }
        }
        if let Some(local) = &clause.namespace {
            if !local.name.is_empty() {
                self.add_import(
                    ctx,
                    target,
                    source,
                    ImportKind::Namespace(local.clone()),
                    local.span,
                    declaration.is_type_only,
                );
            }
        }
        if let Some(named) = &clause.named {
            for specifier in named {
                if specifier.name.name.is_empty() {
                    continue;
                }
                let local = specifier
                    .alias
                    .clone()
                    .unwrap_or_else(|| specifier.name.clone());
                self.add_import(
                    ctx,
                    target,
                    source,
                    ImportKind::Named(specifier.name.clone(), local),
                    specifier.span,
                    declaration.is_type_only || specifier.is_type_only,
                );
            }
        }
    }

    fn collect_statement_imports(&mut self, statement: &Statement, ctx: ModuleCtx) {
        let StmtKind::Decl(declaration) = &statement.kind else {
            return;
        };
        match declaration.as_ref() {
            Declaration::Namespace(namespace) => {
                let Some(scope) = namespace_scope_for(self.symbols, ctx.scope, &namespace.name)
                else {
                    return;
                };
                let inner = ModuleCtx { scope, ..ctx };
                for item in &namespace.items {
                    match item {
                        NamespaceItem::Import(declaration) => {
                            self.collect_imports(declaration, inner);
                        }
                        NamespaceItem::Statement(statement) => {
                            self.collect_statement_imports(statement, inner);
                        }
                        NamespaceItem::Export(_) => {}
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.collect_statement_imports(statement, ctx);
                }
            }
            _ => {}
        }
    }

    fn resolve_imports(&mut self) -> bool {
        let mut imports = std::mem::take(&mut self.imports);
        let mut changed = false;
        for request in &mut imports {
            if request.resolved {
                continue;
            }
            let Some(target) = request.target else {
                continue;
            };
            match &request.kind {
                ImportKind::Namespace(local) => {
                    self.bind_namespace_import(request, local, target);
                }
                ImportKind::Default(local) => {
                    let Some(exported) = lookup_export(self.symbols, target, "default") else {
                        continue;
                    };
                    self.record_import_span(local.span, exported);
                    self.bind_import(request, local, exported);
                }
                ImportKind::Named(imported, local) => {
                    let Some(exported) = lookup_export(self.symbols, target, &imported.name) else {
                        continue;
                    };
                    self.record_named_import_spans(imported.span, local.span, exported);
                    self.bind_import(request, local, exported);
                }
            }
            request.resolved = true;
            changed = true;
        }
        self.imports = imports;
        changed
    }

    fn report_unresolved_imports(&mut self) {
        for request in &self.imports {
            if request.resolved || request.target.is_none() {
                continue;
            }
            match &request.kind {
                ImportKind::Default(_) => self.diagnostics.push(
                    Diagnostic::error(format!("module `{}` has no default export", request.source))
                        .with_code("E2004")
                        .with_primary(request.span, "no default export"),
                ),
                ImportKind::Named(imported, _) => self.diagnostics.push(
                    Diagnostic::error(format!(
                        "module `{}` has no exported member `{}`",
                        request.source, imported.name
                    ))
                    .with_code("E2004")
                    .with_primary(request.span, format!("`{}` is not exported", imported.name)),
                ),
                ImportKind::Namespace(_) => {}
            }
        }
    }
    fn bind_namespace_import(&mut self, request: &ImportRequest, local: &Ident, target: ModuleId) {
        if has_binding_in_scope(self.symbols, request.scope, &local.name) {
            report_duplicate_binding(self.symbols, self.diagnostics, request.scope, local);
            return;
        }
        let symbol = self.symbols.add_symbol(
            local.name.clone(),
            SymbolKind::Namespace,
            request.module,
            local.span,
            None,
            false,
        );
        self.span_refs.entry(local.span).or_insert(symbol);
        let namespace_scope = self.symbols.add_scope(None, ScopeKind::Namespace(symbol));
        self.symbols.symbol_mut(symbol).namespace_scope = Some(namespace_scope);
        self.namespaces.push((namespace_scope, target));
        self.namespace_modules.insert(symbol, target);
        if request.is_type_only {
            self.symbols
                .bind_type_only(request.scope, local.name.clone(), symbol);
        } else {
            self.symbols
                .bind_value(request.scope, local.name.clone(), symbol);
            self.symbols
                .bind_type(request.scope, local.name.clone(), symbol);
        }
    }

    fn bind_import(&mut self, request: &ImportRequest, local: &Ident, exported: ExportTarget) {
        if has_binding_in_scope(self.symbols, request.scope, &local.name) {
            report_duplicate_binding(self.symbols, self.diagnostics, request.scope, local);
        } else if request.is_type_only || exported.is_type_only {
            if let Some(symbol) = exported.ty.or(exported.value) {
                self.symbols
                    .bind_type_only(request.scope, local.name.clone(), symbol);
            }
        } else {
            if let Some(symbol) = exported.value {
                self.symbols
                    .bind_value(request.scope, local.name.clone(), symbol);
            }
            if let Some(symbol) = exported.ty {
                self.symbols
                    .bind_type(request.scope, local.name.clone(), symbol);
            }
        }
    }

    fn record_import_span(&mut self, span: Span, exported: ExportTarget) {
        if let Some(symbol) = exported.value.or(exported.ty) {
            self.span_refs.entry(span).or_insert(symbol);
        }
    }

    fn record_named_import_spans(&mut self, imported: Span, local: Span, exported: ExportTarget) {
        if let Some(symbol) = exported.value.or(exported.ty) {
            self.span_refs.entry(imported).or_insert(symbol);
            self.span_refs.entry(local).or_insert(symbol);
        }
    }

    fn inject_prelude(&mut self, std_module: ModuleId, prelude: ScopeId) {
        let Some(exports) = self.symbols.module_exports(std_module).cloned() else {
            return;
        };
        for &name in PRELUDE_NAMES {
            let Some(target) = exports.named.get(name).copied() else {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "standard library module `std` does not export prelude symbol `{name}`"
                    ))
                    .with_code("E2004"),
                );
                continue;
            };
            if target.is_type_only {
                if let Some(symbol) = target.ty.or(target.value) {
                    self.symbols.bind_type(prelude, name.to_string(), symbol);
                }
            } else {
                if let Some(symbol) = target.value {
                    self.symbols.bind_value(prelude, name.to_string(), symbol);
                }
                if let Some(symbol) = target.ty {
                    self.symbols.bind_type(prelude, name.to_string(), symbol);
                }
            }
        }
    }
}

fn has_binding_in_scope(symbols: &SymbolTable, scope: ScopeId, name: &str) -> bool {
    symbols.lookup_value_in_scope(scope, name).is_some()
        || symbols.lookup_type_in_scope(scope, name).is_some()
}

fn report_duplicate_binding(
    symbols: &SymbolTable,
    diagnostics: &mut DiagnosticBag,
    scope: ScopeId,
    local: &Ident,
) {
    let previous_span = symbols
        .lookup_value_in_scope(scope, &local.name)
        .or_else(|| symbols.lookup_type_in_scope(scope, &local.name))
        .map(|symbol| symbols.symbol(symbol).decl_span)
        .unwrap_or(local.span);
    duplicate_declaration(diagnostics, &local.name, local.span, previous_span);
}
