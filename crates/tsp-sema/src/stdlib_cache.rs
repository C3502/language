//! Process-wide cache of parsed standard-library modules.
//!
//! The embedded `stdlib/std/*.d.tsp` corpus is identical for every analysis
//! run. Parsing and extracting import requests from it on each
//! `ModuleGraph::build_with_target` call dominated small analyses. The default
//! path parses that embedded corpus once per [`CompilationTarget`] and shares
//! the resulting immutable ASTs, diagnostics, and import requests through
//! `Arc`. When a [`ModuleSource`] exposes a live standard-library directory,
//! its text is fingerprinted and cached by content instead.
//!
//! Source ids are assigned in [`ALL_STD_SPECIFIERS`] order, so the ten stdlib
//! files always occupy `SourceId(0..10)` and user files start at `SourceId(10)`.
//! Only the stdlib modules actually reachable from `std` or the entry module
//! are inserted into a [`crate::module_graph::ModuleGraph`]; the cache never
//! changes module reachability or [`crate::module_graph::ModuleId`] ordering.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use tsp_diagnostics::{Diagnostic, SourceId, SourceMap};
use tsp_syntax::ast::SourceFile;
use tsp_syntax::{parse, parse_declaration};

use crate::module_graph::{collect_requests, Request};
use crate::stdlib::{std_source, ALL_STD_SPECIFIERS};
use crate::target::{filter_declaration_file_with_inactive, CompilationTarget, InactiveRegion};
use crate::ModuleSource;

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
type LiveStdlibCache = HashMap<CompilationTarget, (u64, Arc<CachedStdlib>)>;
static LIVE_CACHE: OnceLock<Mutex<LiveStdlibCache>> = OnceLock::new();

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

/// Returns the standard library for `target`, reading files from the source's
/// live standard-library directory when one is configured.
///
/// All declared files are read on every call so an editor overlay or disk edit
/// participates immediately. Parsing is reused while their content fingerprint
/// is unchanged.
pub(crate) fn cached_stdlib_for(
    target: CompilationTarget,
    fs: &dyn ModuleSource,
) -> Arc<CachedStdlib> {
    let Some(dir) = fs.stdlib_dir() else {
        return cached_stdlib(target);
    };
    let mut modules = Vec::with_capacity(ALL_STD_SPECIFIERS.len());
    for &specifier in ALL_STD_SPECIFIERS {
        let Some((path, embedded_text)) = std_source(specifier) else {
            continue;
        };
        let raw_path = dir.join(path).to_string_lossy().into_owned();
        let normalized_path = raw_path.replace('\\', "/");
        let text = fs
            .read_module(&normalized_path)
            .or_else(|| {
                (raw_path != normalized_path)
                    .then(|| fs.read_module(&raw_path))
                    .flatten()
            })
            .unwrap_or_else(|| embedded_text.to_string());
        modules.push((specifier, path, text));
    }

    let fingerprint = live_fingerprint(&modules);
    let cache = LIVE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_fingerprint, cached)) = guard.get(&target) {
        if *cached_fingerprint == fingerprint {
            return Arc::clone(cached);
        }
    }
    let cached = Arc::new(build_cached_stdlib_from_texts(target, modules));
    guard.insert(target, (fingerprint, Arc::clone(&cached)));
    cached
}

fn live_fingerprint(modules: &[(&'static str, &'static str, String)]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for (specifier, _, text) in modules {
        specifier.hash(&mut hasher);
        text.len().hash(&mut hasher);
        hasher.write(text.as_bytes());
    }
    hasher.finish()
}

fn build_cached_stdlib(target: CompilationTarget) -> CachedStdlib {
    let texts = ALL_STD_SPECIFIERS
        .iter()
        .filter_map(|&specifier| {
            std_source(specifier).map(|(path, text)| (specifier, path, text.to_string()))
        })
        .collect();
    build_cached_stdlib_from_texts(target, texts)
}

fn build_cached_stdlib_from_texts(
    target: CompilationTarget,
    texts: Vec<(&'static str, &'static str, String)>,
) -> CachedStdlib {
    let mut sources = SourceMap::new();
    let mut modules = Vec::with_capacity(ALL_STD_SPECIFIERS.len());
    for (specifier, path, text) in texts {
        let source_id = sources.add_file(path.to_string(), text);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::module_graph::MemoryFs;

    struct LiveDirFs(PathBuf);

    impl ModuleSource for LiveDirFs {
        fn read_module(&self, path: &str) -> Option<String> {
            fs::read_to_string(path).ok()
        }

        fn stdlib_dir(&self) -> Option<&Path> {
            Some(&self.0)
        }
    }

    struct TempTree(PathBuf);

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_tree() -> TempTree {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "tsp-sema-live-stdlib-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temporary directory");
        TempTree(path)
    }

    #[test]
    fn live_stdlib_reads_disk_falls_back_to_embedded_and_reuses_by_fingerprint() {
        let tree = temp_tree();
        let std_dir = tree.0.join("std");
        fs::create_dir_all(&std_dir).expect("create std directory");
        let index_path = std_dir.join("index.d.tsp");
        let embedded = std_source("std").expect("embedded std index").1;
        let first_text = format!("{}\n{embedded}", "\n".repeat(7));
        fs::write(&index_path, &first_text).expect("write live index");

        let target = CompilationTarget::host();
        let live = LiveDirFs(tree.0.clone());
        let first = cached_stdlib_for(target, &live);
        let second = cached_stdlib_for(target, &live);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.modules.len(), ALL_STD_SPECIFIERS.len());
        let index = first.module("std").expect("std module");
        assert_eq!(index.path, "std/index.d.tsp");
        assert_eq!(first.sources.get(index.source_id).text(), first_text);

        // Missing files (all but index here) use the embedded declarations.
        for &specifier in ALL_STD_SPECIFIERS {
            assert!(first.module(specifier).is_some(), "missing {specifier}");
        }

        let edited_text = format!("{}\n{embedded}", "\n".repeat(9));
        fs::write(&index_path, &edited_text).expect("update live index");
        let edited = cached_stdlib_for(target, &live);
        assert!(!Arc::ptr_eq(&first, &edited));
        let index = edited.module("std").expect("edited std module");
        assert_eq!(edited.sources.get(index.source_id).text(), edited_text);
    }

    #[test]
    fn absent_stdlib_dir_uses_the_embedded_cache() {
        let target = CompilationTarget::host();
        let embedded = cached_stdlib(target);
        let via_default = cached_stdlib_for(target, &MemoryFs::new());
        assert!(Arc::ptr_eq(&embedded, &via_default));
    }
}
