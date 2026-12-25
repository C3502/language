//! Process-wide cache of parsed standard-library modules.
//!
//! The embedded `stdlib/std/*.d.tsp` corpus spans 14,452 lines and is identical
//! for every analysis run. Parsing and extracting import requests from it on
//! each `ModuleGraph::build_with_target` call dominated small analyses. This
//! module parses the corpus once per [`CompilationTarget`] and shares the
//! resulting immutable ASTs, diagnostics, and import requests through `Arc`.
//!
//! Source ids are assigned in [`ALL_STD_SPECIFIERS`] order, so the ten stdlib
//! files always occupy `SourceId(0..10)` and user files start at `SourceId(10)`.
//! Only the stdlib modules actually reachable from `std` or the entry module
//! are inserted into a [`crate::module_graph::ModuleGraph`]; the cache never
//! changes module reachability or [`crate::module_graph::ModuleId`] ordering.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tsp_diagnostics::{Diagnostic, SourceId, SourceMap};
use tsp_syntax::ast::SourceFile;
use tsp_syntax::{parse, parse_declaration};

use crate::module_graph::{collect_requests, Request};
use crate::stdlib::{std_source, ALL_STD_SPECIFIERS};
use crate::target::{filter_declaration_file_with_inactive, CompilationTarget, InactiveRegion};

/// One parsed standard-library module shared across analyses.
pub(crate) struct CachedStdlibModule {
    pub(crate) specifier: &'static str,
    pub(crate) path: &'static str,
    pub(crate) source_id: SourceId,
    pub(crate) ast: Arc<SourceFile>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) requests: Vec<Request>,
    /// Regions of the standard-library module excluded by conditional
    /// compilation for the cache's target.
    pub(crate) inactive_regions: Vec<InactiveRegion>,
}

/// Every embedded standard-library module parsed for one target.
pub(crate) struct CachedStdlib {
    pub(crate) modules: Vec<CachedStdlibModule>,
    pub(crate) sources: SourceMap,
}

impl CachedStdlib {
    /// Looks up a cached stdlib module by its public specifier.
    pub(crate) fn module(&self, specifier: &str) -> Option<&CachedStdlibModule> {
        self.modules
            .iter()
            .find(|module| module.specifier == specifier)
    }
}

static CACHE: OnceLock<Mutex<HashMap<CompilationTarget, Arc<CachedStdlib>>>> = OnceLock::new();

/// Returns the cached standard library for `target`, parsing it on first use.
pub(crate) fn cached_stdlib(target: CompilationTarget) -> Arc<CachedStdlib> {
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = guard.get(&target) {
        return Arc::clone(cached);
    }
    let cached = Arc::new(build_cached_stdlib(target));
    guard.insert(target, Arc::clone(&cached));
    cached
}

fn build_cached_stdlib(target: CompilationTarget) -> CachedStdlib {
    let mut sources = SourceMap::new();
    let mut modules = Vec::with_capacity(ALL_STD_SPECIFIERS.len());
    for &specifier in ALL_STD_SPECIFIERS {
        let Some((path, text)) = std_source(specifier) else {
            continue;
        };
        let source_id = sources.add_file(path.to_string(), text.to_string());
        let source_text = sources.get(source_id).text();
        let result = if path.ends_with(".d.tsp") {
            parse_declaration(source_id, source_text)
        } else {
            parse(source_id, source_text)
        };
        let (ast, conditional_diagnostics, inactive_regions) =
            filter_declaration_file_with_inactive(&result.file, target);
        let mut diagnostics: Vec<Diagnostic> = result.diagnostics.into_vec();
        diagnostics.extend(conditional_diagnostics);
        let requests = collect_requests(&ast);
        modules.push(CachedStdlibModule {
            specifier,
            path,
            source_id,
            ast: Arc::new(ast),
            diagnostics,
            requests,
            inactive_regions,
        });
    }
    CachedStdlib { modules, sources }
}
