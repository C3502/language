//! Name resolution for TSP (Phase 2 Milestone 2A).
//!
//! This crate owns the embedded standard library, the module graph, the
//! [`SymbolTable`], and Pass 1 / Pass 2 name resolution. It consumes immutable
//! [`tsp_syntax::ast`] trees and produces a read-only [`NameAnalysis`] holding
//! resolved references and diagnostics. It performs no type checking, lowering,
//! or code generation.

pub mod check;
pub mod flow;
pub mod model;
pub mod module_graph;
pub mod stdlib;
pub mod symbol;
pub mod ty;

mod bodies;
mod collect;
mod exports;
mod link;
mod references;
mod resolve;
mod types;

pub use check::{
    check_disk_file, check_file, check_project, ResolvedCall, TypeCheckOutput, TypeCheckResult,
};
pub use flow::FlowCheckResult;
pub use model::{MemberSummary, SemanticModel};

use std::collections::HashMap;
use std::path::Path;

use tsp_diagnostics::{DiagnosticBag, SourceMap};
use tsp_syntax::ast::NodeId;

pub use module_graph::{DiskFs, LoadedModule, MemoryFs, ModuleGraph, ModuleId, ModuleSource};
pub use symbol::{
    ExportTarget, ModuleExports, Scope, ScopeId, ScopeKind, Symbol, SymbolId, SymbolKind,
    SymbolTable,
};

/// Read-only result of loading modules and resolving every name.
#[derive(Clone, Debug)]
pub struct NameAnalysis {
    pub sources: SourceMap,
    pub modules: ModuleGraph,
    pub symbols: SymbolTable,
    pub module_scopes: HashMap<ModuleId, ScopeId>,
    pub value_refs: HashMap<NodeId, SymbolId>,
    pub type_refs: HashMap<NodeId, SymbolId>,
    pub loop_targets: HashMap<NodeId, NodeId>,
    pub diagnostics: DiagnosticBag,
}

/// Loads `entry` and every statically referenced module through `fs`.
pub fn analyze_project(entry: &str, fs: &dyn ModuleSource) -> NameAnalysis {
    analyze_graph(ModuleGraph::build(entry, fs))
}

/// Analyzes one in-memory source file; the embedded `std` is always available.
pub fn analyze_file(path: &str, text: &str) -> NameAnalysis {
    let fs = MemoryFs::new().with(path, text);
    analyze_project(path, &fs)
}

/// Reads `path` from disk and analyzes it together with its dependencies.
pub fn analyze_disk_file(path: &Path) -> Result<NameAnalysis, std::io::Error> {
    std::fs::read_to_string(path)?;
    let entry = path.to_string_lossy().into_owned();
    Ok(analyze_project(&entry, &DiskFs::new()))
}

fn analyze_graph(graph: ModuleGraph) -> NameAnalysis {
    let mut diagnostics = DiagnosticBag::new();
    diagnostics.extend(graph.diagnostics.iter().cloned());

    let mut symbols = SymbolTable::new();
    let (prelude, module_scopes) = collect::create_scope_graph(&mut symbols, &graph);
    for module in graph.iter() {
        let scope = module_scopes[&module.id];
        collect::collect_module_declarations(&mut symbols, &mut diagnostics, module, scope);
    }
    link::link_modules(
        &mut symbols,
        &mut diagnostics,
        &graph,
        &module_scopes,
        prelude,
    );
    let (value_refs, type_refs, loop_targets) =
        resolve::resolve_modules(&mut symbols, &mut diagnostics, &graph, &module_scopes);

    NameAnalysis {
        sources: graph.sources.clone(),
        modules: graph,
        symbols,
        module_scopes,
        value_refs,
        type_refs,
        loop_targets,
        diagnostics,
    }
}
