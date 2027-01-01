//! Name resolution for TSP (Phase 2 Milestone 2A).
//!
//! This crate owns the embedded standard library, the module graph, the
//! [`SymbolTable`], and Pass 1 / Pass 2 name resolution. It consumes immutable
//! [`tsp_syntax::ast`] trees and produces a read-only [`NameAnalysis`] holding
//! resolved references and diagnostics. It performs no type checking, lowering,
//! or code generation.

pub mod check;
pub mod effects;
pub mod flow;
pub mod impl_links;
pub mod model;
pub mod module_graph;
pub mod package;
pub mod stdlib;
pub mod symbol;
pub mod target;
pub mod ty;

mod bindings;
mod bodies;
mod collect;
mod exports;
mod link;
mod references;
mod resolve;
mod stdlib_cache;
mod types;

pub use check::{
    check_disk_file, check_disk_file_with_target, check_file, check_file_with_target,
    check_project, check_project_with_options, check_project_with_target, ResolvedCall,
    TypeCheckOutput, TypeCheckResult,
};
pub use flow::FlowCheckResult;
pub use impl_links::ImplementationLink;
pub use model::{MemberKind, MemberSummary, SemanticModel};

use std::collections::HashMap;
use std::path::Path;

use tsp_diagnostics::{DiagnosticBag, SourceMap, Span};
use tsp_syntax::ast::{Annotation, NodeId};

/// Identifies an AST node within a specific module.
///
/// Every source file numbers its syntax nodes independently, so a bare
/// [`NodeId`] is only meaningful together with the module that parsed it.
pub type ModuleNodeId = (ModuleId, NodeId);

pub use module_graph::{
    DiskFs, LinkMode, LoadedModule, MemoryFs, ModuleGraph, ModuleId, ModuleSource,
};
pub use symbol::{
    ExportTarget, ModuleExports, Scope, ScopeId, ScopeKind, Symbol, SymbolId, SymbolKind,
    SymbolTable,
};
pub use target::{
    filter_source_file, filter_source_file_with_inactive, target_from_cli, ArchitectureTarget,
    CompilationTarget, EvaluationPhase, InactiveRegion, PlatformTarget,
};

/// Whether `annotation` resolves to the standard-library `@name` macro.
///
/// Annotations are identified by the symbol their name resolved to, not by
/// their surface spelling: a user-declared `@Throws`-lookalike macro in a
/// project module must not be confused with the built-in `std` annotation.
/// This is the single canonical recognizer shared by the throws inference
/// pass, parameter-effect inference, the capability effects pass, and the
/// `.d.tsp` emitter.
pub fn is_std_macro_annotation(
    analysis: &NameAnalysis,
    annotation: &Annotation,
    name: &str,
) -> bool {
    let Some(symbol) = analysis.span_refs.get(&annotation.name.span).copied() else {
        return false;
    };
    let info = analysis.symbols.symbol(symbol);
    info.kind == SymbolKind::Macro && info.module == analysis.modules.std && info.name == name
}

/// Read-only result of loading modules and resolving every name.
#[derive(Clone, Debug)]
pub struct NameAnalysis {
    pub sources: SourceMap,
    pub modules: ModuleGraph,
    pub symbols: SymbolTable,
    pub module_scopes: HashMap<ModuleId, ScopeId>,
    pub value_refs: HashMap<ModuleNodeId, SymbolId>,
    pub(crate) written_bindings: std::collections::HashSet<SymbolId>,
    pub type_refs: HashMap<ModuleNodeId, SymbolId>,
    /// Declaration and reference spans mapped to the symbol they denote.
    pub span_refs: HashMap<Span, SymbolId>,
    pub loop_targets: HashMap<ModuleNodeId, NodeId>,
    /// Synthetic namespace symbol allocated for every loaded module.
    pub module_namespaces: HashMap<ModuleId, SymbolId>,
    /// Maps every namespace symbol (`import * as`, `export * as`, and module
    /// namespaces) to the module whose exports it mirrors.
    pub namespace_modules: HashMap<SymbolId, ModuleId>,
    pub diagnostics: DiagnosticBag,
}

impl NameAnalysis {
    /// Returns the module whose source file has `source`.
    pub fn module_for_source(&self, source: tsp_diagnostics::SourceId) -> Option<ModuleId> {
        self.modules
            .iter()
            .find(|module| module.source_id == source)
            .map(|module| module.id)
    }

    /// Returns the synthetic namespace symbol for `module`, if allocated.
    pub fn module_namespace(&self, module: ModuleId) -> Option<SymbolId> {
        self.module_namespaces.get(&module).copied()
    }

    /// Returns the canonical namespace symbol for `symbol`.
    ///
    /// `import * as ns` and `export * as ns` aliases mirror the target
    /// module's exports, so they share its synthetic module namespace identity
    /// (the spec defines namespace nominal identity by module identity).
    pub fn canonical_namespace(&self, symbol: SymbolId) -> SymbolId {
        self.namespace_modules
            .get(&symbol)
            .and_then(|module| self.module_namespaces.get(module))
            .copied()
            .unwrap_or(symbol)
    }
}

/// Loads `entry` and every statically referenced module through `fs` for the
/// host compilation target.
pub fn analyze_project(entry: &str, fs: &dyn ModuleSource) -> NameAnalysis {
    analyze_project_with_target(entry, fs, CompilationTarget::host())
}

/// Loads `entry` and every statically referenced module through `fs` for an
/// explicit compilation target.
pub fn analyze_project_with_target(
    entry: &str,
    fs: &dyn ModuleSource,
    target: CompilationTarget,
) -> NameAnalysis {
    analyze_project_with_options(entry, fs, target, LinkMode::FullImplementation)
}

/// Loads `entry` and every statically referenced module through `fs` for an
/// explicit compilation target and declaration/implementation link mode.
///
/// [`LinkMode::ContractOnly`] skips loading the backing `.tsp` implementation
/// modules of `.d.tsp` contracts, so Layer 1 consumers (editors, contract
/// checking) never pay for parsing or type-checking upstream
/// implementations.
pub fn analyze_project_with_options(
    entry: &str,
    fs: &dyn ModuleSource,
    target: CompilationTarget,
    link_mode: LinkMode,
) -> NameAnalysis {
    analyze_graph(ModuleGraph::build_with_options(
        entry, fs, target, link_mode,
    ))
}

/// Analyzes one in-memory source file; the embedded `std` is always available.
pub fn analyze_file(path: &str, text: &str) -> NameAnalysis {
    analyze_file_with_target(path, text, CompilationTarget::host())
}

/// Analyzes one in-memory source file for an explicit compilation target.
pub fn analyze_file_with_target(path: &str, text: &str, target: CompilationTarget) -> NameAnalysis {
    let fs = MemoryFs::new().with(path, text);
    analyze_project_with_target(path, &fs, target)
}

/// Reads `path` from disk and analyzes it together with its dependencies.
pub fn analyze_disk_file(path: &Path) -> Result<NameAnalysis, std::io::Error> {
    analyze_disk_file_with_target(path, CompilationTarget::host())
}

/// Reads `path` from disk and analyzes it together with its dependencies for an
/// explicit compilation target.
pub fn analyze_disk_file_with_target(
    path: &Path,
    target: CompilationTarget,
) -> Result<NameAnalysis, std::io::Error> {
    std::fs::read_to_string(path)?;
    let entry = path.to_string_lossy().into_owned();
    Ok(analyze_project_with_target(&entry, &DiskFs::new(), target))
}

fn analyze_graph(graph: ModuleGraph) -> NameAnalysis {
    let mut diagnostics = DiagnosticBag::new();
    diagnostics.extend(graph.diagnostics.iter().cloned());

    let mut symbols = SymbolTable::new();
    let (prelude, module_scopes) = collect::create_scope_graph(&mut symbols, &graph);
    let mut span_refs = HashMap::new();
    for module in graph.iter() {
        let scope = module_scopes[&module.id];
        collect::collect_module_declarations(
            &mut symbols,
            &mut diagnostics,
            module,
            scope,
            &mut span_refs,
        );
    }
    let link::LinkOutput {
        span_refs,
        module_namespaces,
        namespace_modules,
    } = link::link_modules(
        &mut symbols,
        &mut diagnostics,
        &graph,
        &module_scopes,
        prelude,
        span_refs,
    );
    let resolve::ResolveOutput {
        value_refs,
        written_bindings,
        type_refs,
        loop_targets,
        span_refs,
    } = resolve::resolve_modules(
        &mut symbols,
        &mut diagnostics,
        &graph,
        &module_scopes,
        span_refs,
    );

    NameAnalysis {
        sources: graph.sources.clone(),
        modules: graph,
        symbols,
        module_scopes,
        value_refs,
        written_bindings,
        type_refs,
        span_refs,
        loop_targets,
        module_namespaces,
        namespace_modules,
        diagnostics,
    }
}
