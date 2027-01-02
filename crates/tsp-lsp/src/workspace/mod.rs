//! In-memory document overlays, cached semantic models, and module loading.
//!
//! [`Workspace`] stores open editor documents and virtual files by canonical
//! path. [`OverlayFs`] exposes those buffers to `tsp-sema` while falling back
//! to [`DiskFs`] for files that are not open, so unsaved edits participate in
//! analysis without duplicating any semantic logic.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tsp_macro::ExpandedModel;
use tsp_sema::package::{analyze_packages, ExportEntry, PackageGraph, PackageManifest};
use tsp_sema::{CompilationTarget, LinkMode, ModuleSource, SemanticModel, SymbolKind};

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::semantic_position::EditorModels;
use crate::position::LineIndex;

mod cache;
mod discovery;
mod documents;
mod index;
mod overlay;

pub use cache::CacheStats;
use cache::{model_dependencies, CachedExpanded, CachedModel};
use discovery::{discover_tsp_files, discover_tsp_files_with_info, relative_module_path};
pub(super) use documents::Document;
pub use index::{ExportedSymbolSummary, WorkspaceSymbolSummary};
use overlay::OverlayFs;

/// Owns open documents, URI mappings, and cached semantic snapshots.
pub struct Workspace {
    docs: HashMap<String, Document>,
    path_by_uri: HashMap<String, String>,
    uri_by_path: HashMap<String, String>,
    aliases_by_path: HashMap<String, BTreeSet<String>>,
    models: HashMap<String, CachedModel>,
    target_models: HashMap<(String, CompilationTarget), CachedModel>,
    full_models: HashMap<(String, CompilationTarget), CachedModel>,
    expanded: HashMap<String, CachedExpanded>,
    index_caches: HashMap<String, Arc<ModuleIndexCache>>,
    disk_line_indexes: HashMap<String, Arc<LineIndex>>,
    file_index: index::WorkspaceIndex,
    cancellation: Option<Arc<AtomicBool>>,
    roots: Vec<PathBuf>,
    next_revision: u64,
    semantic_epoch: u64,
    stdlib_dir: Option<PathBuf>,
    target: CompilationTarget,
    discovery_truncated: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            docs: HashMap::new(),
            path_by_uri: HashMap::new(),
            uri_by_path: HashMap::new(),
            aliases_by_path: HashMap::new(),
            models: HashMap::new(),
            target_models: HashMap::new(),
            full_models: HashMap::new(),
            expanded: HashMap::new(),
            index_caches: HashMap::new(),
            disk_line_indexes: HashMap::new(),
            file_index: index::WorkspaceIndex::default(),
            cancellation: None,
            roots: Vec::new(),
            next_revision: 0,
            semantic_epoch: 0,
            stdlib_dir: None,
            target: CompilationTarget::host(),
            discovery_truncated: false,
        }
    }
}

impl Workspace {
    /// Creates an empty workspace.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a workspace with a local standard-library directory.
    pub fn with_stdlib_dir(stdlib_dir: Option<PathBuf>) -> Self {
        let mut workspace = Self::default();
        workspace.set_stdlib_dir(stdlib_dir);
        workspace
    }

    /// Sets (or clears) the local standard-library directory.
    pub fn set_stdlib_dir(&mut self, stdlib_dir: Option<PathBuf>) {
        let stdlib_dir = stdlib_dir.map(crate::stdlib::normalize_dir);
        if self.stdlib_dir != stdlib_dir {
            self.stdlib_dir = stdlib_dir;
            self.invalidate_all();
        }
    }

    /// Returns the local standard-library directory, when known.
    pub fn stdlib_dir(&self) -> Option<&Path> {
        self.stdlib_dir.as_deref()
    }

    /// Records the workspace root folders reported during `initialize`.
    ///
    /// Roots are normalized (symlinks resolved when possible) and deduplicated
    /// so disk discovery visits each project tree once.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        let mut normalized: Vec<PathBuf> = Vec::with_capacity(roots.len());
        for root in roots {
            let canonical = std::fs::canonicalize(&root).unwrap_or(root);
            if !normalized.contains(&canonical) {
                normalized.push(canonical);
            }
        }
        self.roots = normalized;
        self.invalidate_all();
    }

    /// Returns the normalized workspace root folders.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Discovers unopened `.tsp` files under the workspace roots.
    ///
    /// When no root was reported the directory containing `current_path` is
    /// used. The walk is bounded in depth and file count, skips common build
    /// and dependency directories, never follows directory symlinks, and
    /// excludes the configured standard-library tree and open documents.
    pub(crate) fn discover_workspace_files(&mut self, current_path: &str) -> Vec<String> {
        let result = self.discover_workspace_files_outcome(current_path);
        if result.cancelled {
            Vec::new()
        } else {
            result.files
        }
    }

    fn discover_workspace_files_outcome(
        &mut self,
        current_path: &str,
    ) -> discovery::DiscoveryResult {
        let roots: Vec<PathBuf> = if self.roots.is_empty() {
            Path::new(current_path)
                .parent()
                .filter(|parent| parent.parent().is_some())
                .map(|parent| vec![parent.to_path_buf()])
                .unwrap_or_default()
        } else {
            self.roots.clone()
        };
        let mut excluded: Vec<PathBuf> = Vec::new();
        if let Some(stdlib) = &self.stdlib_dir {
            excluded.push(stdlib.clone());
        }
        excluded.extend(self.docs.keys().map(PathBuf::from));
        let result =
            discover_tsp_files_with_info(&roots, &excluded, current_path, || self.is_cancelled());
        self.discovery_truncated |= result.truncated;
        result
    }

    pub(crate) fn take_discovery_truncation_notice(&mut self) -> bool {
        std::mem::take(&mut self.discovery_truncated)
    }

    /// Lists `.tsp` files reachable from `from_file` for module completion.
    ///
    /// Returns paths relative to `from_file`'s directory using forward slashes,
    /// stripped of the `.tsp` extension, including `./name` for siblings and
    /// `../dir/name` for parents. Bounded so completion stays responsive.
    pub(crate) fn relative_module_paths(&self, from_file: &str) -> Vec<String> {
        let Some(base_dir) = Path::new(from_file).parent() else {
            return Vec::new();
        };
        if self.roots.is_empty() && base_dir.parent().is_none() {
            return Vec::new();
        }
        let root = self
            .roots
            .iter()
            .find(|root| base_dir.starts_with(root))
            .cloned()
            .unwrap_or_else(|| base_dir.to_path_buf());
        let mut excluded = Vec::new();
        if let Some(stdlib) = &self.stdlib_dir {
            excluded.push(stdlib.clone());
        }
        if let Ok(current) = std::fs::canonicalize(from_file) {
            excluded.push(current);
        }
        let mut files =
            discover_tsp_files(std::slice::from_ref(&root), &excluded, from_file, || {
                self.is_cancelled()
            });
        for open_uri in self.open_uris() {
            let Some(path) = self.path(&open_uri) else {
                continue;
            };
            if path != from_file
                && Path::new(path).starts_with(&root)
                && path.ends_with(".tsp")
                && !excluded.iter().any(|skip| skip == Path::new(path))
            {
                files.push(path.to_string());
            }
        }
        files.sort();
        files.dedup();
        let mut relative: Vec<String> = files
            .iter()
            .filter_map(|path| relative_module_path(base_dir, path))
            .collect();
        relative.sort_by_key(|right| (right.matches('/').count(), right.clone()));
        relative.dedup();
        relative
    }

    fn workspace_file_paths(&mut self, current_path: &str) -> Option<Vec<String>> {
        if self.file_index.files().is_none() {
            let discovery = self.discover_workspace_files_outcome(current_path);
            // A cancelled walk is not a valid empty workspace. Do not cache
            // it; the next uncancelled query will retry discovery.
            if discovery.cancelled {
                return None;
            }
            self.file_index.replace_files(discovery.files);
        }
        Some(self.file_index.files().unwrap_or_default().to_vec())
    }

    fn open_path_set(&self) -> std::collections::HashSet<String> {
        self.docs.keys().cloned().collect()
    }

    /// Returns prefix-filtered exports from lightweight summaries of unopened
    /// workspace modules. No semantic model is built by this query.
    pub fn workspace_export_summaries(
        &mut self,
        current_path: &str,
        prefix_lower: &str,
    ) -> Vec<(String, Vec<ExportedSymbolSummary>)> {
        let Some(paths) = self.workspace_file_paths(current_path) else {
            return Vec::new();
        };
        let excluded = self.open_path_set();
        let cancellation = self.cancellation.clone();
        let cancelled = move || {
            cancellation
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        };
        self.file_index
            .exports(&paths, &excluded, prefix_lower, &cancelled)
    }

    /// Returns query-filtered symbols from lightweight workspace summaries.
    pub fn workspace_symbol_summaries(
        &mut self,
        current_path: &str,
        query_lower: &str,
    ) -> Vec<(String, WorkspaceSymbolSummary)> {
        let Some(paths) = self.workspace_file_paths(current_path) else {
            return Vec::new();
        };
        let excluded = self.open_path_set();
        let cancellation = self.cancellation.clone();
        let cancelled = move || {
            cancellation
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        };
        self.file_index
            .symbols(&paths, &excluded, query_lower, &cancelled)
    }

    /// Replaces the request-scoped cancellation flag, returning the previous
    /// token so the caller can restore it when dispatch exits.
    pub(crate) fn replace_cancellation(
        &mut self,
        flag: Option<Arc<AtomicBool>>,
    ) -> Option<Arc<AtomicBool>> {
        std::mem::replace(&mut self.cancellation, flag)
    }

    /// Whether the active request has been cancelled.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub(crate) fn cancellation_flag(&self) -> Option<Arc<AtomicBool>> {
        self.cancellation.clone()
    }

    /// Returns the compilation target used for conditional compilation.
    pub fn target(&self) -> CompilationTarget {
        self.target
    }

    /// Updates the compilation target, invalidating cached semantic models.
    pub fn set_target(&mut self, target: CompilationTarget) {
        if self.target != target {
            self.target = target;
            self.invalidate_all();
        }
    }

    /// White-box access to the number of cached semantic models.
    #[doc(hidden)]
    pub fn cached_model_count(&self) -> usize {
        self.models.len() + self.target_models.len()
    }

    /// White-box access to overall cache occupancy.
    #[doc(hidden)]
    pub fn cache_stats(&self) -> CacheStats {
        CacheStats {
            models: self.models.len(),
            target_models: self.target_models.len(),
            expanded: self.expanded.len(),
            index_caches: self.index_caches.len(),
            index_files: self.file_index.cached_file_count(),
        }
    }

    /// Returns the cached semantic model for `uri`, rebuilding on demand.
    pub fn analysis(&mut self, uri: &str) -> Option<&SemanticModel> {
        let path = self.path_by_uri.get(uri)?.clone();
        self.ensure_model(path.clone());
        self.models.get(&path).map(|entry| &entry.model)
    }

    /// Returns a cached semantic model keyed by module path, including disk
    /// files that have never been opened in the editor.
    pub fn analysis_for_path(&mut self, path: &str) -> Option<&SemanticModel> {
        let path = path.to_string();
        self.ensure_model(path.clone());
        self.models.get(&path).map(|entry| &entry.model)
    }

    fn ensure_model(&mut self, path: String) {
        if !self.models.contains_key(&path) {
            let model = self.editor_model(&path, self.target);
            let deps = model_dependencies(&model, self.stdlib_dir.as_deref());
            self.models.insert(path, CachedModel { model, deps });
        }
    }

    /// Builds the default editor model for `path`.
    ///
    /// Regular editing, hover, completion, diagnostics, and first-hop
    /// definition only need the `.d.tsp` contract layer, so the model is
    /// analyzed in [`LinkMode::ContractOnly`]: backing `.tsp` implementation
    /// modules are never read, parsed, or type-checked.
    ///
    /// A `.d.tsp` may declare user macros whose bodies live in the backing
    /// `.tsp` implementation. Macro expansion and macro diagnostics need
    /// those bodies, so those models are upgraded to
    /// [`LinkMode::FullImplementation`] on demand.
    fn editor_model(&self, path: &str, target: CompilationTarget) -> SemanticModel {
        let model = self.analyze_path(path, target, LinkMode::ContractOnly);
        if contract_declares_user_macros(&model) {
            return self.analyze_path(path, target, LinkMode::FullImplementation);
        }
        model
    }

    fn analyze_path(
        &self,
        path: &str,
        target: CompilationTarget,
        link_mode: LinkMode,
    ) -> SemanticModel {
        let fs = OverlayFs {
            docs: &self.docs,
            synthetic: None,
            stdlib_dir: self.stdlib_dir.as_deref(),
        };
        SemanticModel::analyze_project_with_options(path, &fs, target, link_mode)
    }

    /// Returns the cached full-implementation model for `uri`, building it on
    /// demand.
    ///
    /// Regular editor models are [`LinkMode::ContractOnly`] and never load
    /// the `.tsp` implementations linked from `.d.tsp` contracts. Layer-two
    /// navigation — `textDocument/implementation`, and definition inside a
    /// `.d.tsp` file — asks for this model only when the query actually needs
    /// the implementation link table.
    pub fn full_implementation_model(&mut self, uri: &str) -> Option<&SemanticModel> {
        let path = self.path_by_uri.get(uri)?.clone();
        let target = self.target;
        let key = (path.clone(), target);
        if !self.full_models.contains_key(&key) {
            let model = self.build_full_implementation_model(&path, target);
            let deps = model_dependencies(&model, self.stdlib_dir.as_deref());
            self.full_models
                .insert(key.clone(), CachedModel { model, deps });
        }
        self.full_models.get(&key).map(|entry| &entry.model)
    }

    fn build_full_implementation_model(
        &self,
        path: &str,
        target: CompilationTarget,
    ) -> SemanticModel {
        // A `.d.tsp` analyzed as the entry module only learns its paired
        // `exports: { types, source }` implementation when it is loaded
        // through the package's export table, so use the synthetic package
        // import when one exists.
        if path.ends_with(".d.tsp") {
            if let Some(model) = self.synthetic_implementation_model_for(path, target) {
                return model;
            }
        }
        self.analyze_path(path, target, LinkMode::FullImplementation)
    }

    /// Returns the shared syntax index for a module path.
    pub fn index_cache_for_path(&mut self, path: &str) -> Arc<ModuleIndexCache> {
        Arc::clone(
            self.index_caches
                .entry(path.to_string())
                .or_insert_with(|| Arc::new(ModuleIndexCache::new())),
        )
    }

    /// Whether `path` currently has an in-memory document overlay.
    pub fn is_open_path(&self, path: &str) -> bool {
        self.docs.contains_key(path)
    }

    /// Returns an editor model for `uri` analyzed for `target`.
    ///
    /// The active target reuses the authoring snapshot; other targets are
    /// analyzed lazily and cached separately so navigation inside
    /// conditionally inactive code can resolve against that region's target.
    pub fn analysis_for_target(
        &mut self,
        uri: &str,
        target: CompilationTarget,
    ) -> Option<&SemanticModel> {
        if target == self.target {
            return self.editor_models(uri).map(|models| models.raw);
        }
        let path = self.path_by_uri.get(uri)?.clone();
        let key = (path.clone(), target);
        if !self.target_models.contains_key(&key) {
            let model = self.editor_model(&path, target);
            let deps = model_dependencies(&model, self.stdlib_dir.as_deref());
            self.target_models
                .insert(key.clone(), CachedModel { model, deps });
        }
        self.target_models.get(&key).map(|entry| &entry.model)
    }

    /// Returns the compiler's snapshots before and after macro expansion.
    /// Both snapshots include checked macro bodies and interpolations.
    pub fn analysis_with_expanded(
        &mut self,
        uri: &str,
    ) -> Option<(&SemanticModel, Option<&ExpandedModel>)> {
        let path = self.path_by_uri.get(uri)?.clone();
        if !self.models.contains_key(&path) {
            self.ensure_model(path.clone());
        }
        if !self.expanded.contains_key(&path) {
            let compiler = self.models.get(&path)?;
            let expanded = tsp_macro::has_user_macros(&compiler.model)
                .then(|| tsp_macro::expand_model(&compiler.model));
            // A rewrite can remove imports. The evaluation that performed
            // it still depended on the original graph as well as the final one.
            let mut deps = compiler.deps.clone();
            if let Some(expanded) = &expanded {
                deps.extend(model_dependencies(
                    &expanded.model,
                    self.stdlib_dir.as_deref(),
                ));
            }
            self.expanded.insert(
                path.clone(),
                CachedExpanded {
                    expanded,
                    quote_preview: Default::default(),
                    deps,
                },
            );
        }
        let model = self.models.get(&path)?;
        let entry = self.expanded.get(&path)?;
        Some((&model.model, entry.expanded.as_ref()))
    }

    pub(crate) fn editor_models(&mut self, uri: &str) -> Option<EditorModels<'_>> {
        let path = self.path_by_uri.get(uri)?.clone();
        self.analysis_with_expanded(uri)?;
        let model = &self.models.get(&path)?.model;
        let entry = self.expanded.get(&path)?;
        Some(EditorModels {
            raw: model,
            expanded: entry.expanded.as_ref(),
            quote_preview: Some(&entry.quote_preview),
        })
    }

    /// Returns the package graph seen by `path`, including unsaved `tsp.json`
    /// overlays and files opened only in memory.
    pub(crate) fn package_graph_for_path(&self, path: &str) -> PackageGraph {
        let fs = OverlayFs {
            docs: &self.docs,
            synthetic: None,
            stdlib_dir: self.stdlib_dir.as_deref(),
        };
        analyze_packages(path, &fs)
    }

    /// Finds the nearest enclosing `tsp.json` package for `path`.
    pub(crate) fn package_context_for_path(&self, path: &str) -> Option<(String, PackageManifest)> {
        let fs = OverlayFs {
            docs: &self.docs,
            synthetic: None,
            stdlib_dir: self.stdlib_dir.as_deref(),
        };
        let mut directory = Path::new(path).parent()?;
        loop {
            let manifest_path = directory
                .join("tsp.json")
                .to_string_lossy()
                .replace('\\', "/");
            if let Some(text) = fs.read_text(&manifest_path) {
                let manifest = PackageManifest::parse_json(&text).ok()?;
                return Some((directory.to_string_lossy().replace('\\', "/"), manifest));
            }
            directory = directory.parent()?;
        }
    }

    /// Builds an auxiliary full-implementation semantic model for a
    /// declaration file whose implementation is paired through a layered
    /// package `exports` entry.
    ///
    /// When a `.d.tsp` file is analysed as the entry module, the module graph
    /// only sees its own request list; the `source` half of
    /// `exports: { types, source }` is only recorded when the contract is
    /// loaded through the package's export table. This model loads the same
    /// contract through a synthetic self-referencing package import so the
    /// semantic linker can build its normal implementation links.
    fn synthetic_implementation_model_for(
        &self,
        decl_path: &str,
        compilation_target: CompilationTarget,
    ) -> Option<SemanticModel> {
        let (root, manifest) = self.package_context_for_path(decl_path)?;
        let package_name = manifest.name.as_deref()?;
        let root = root.trim_end_matches('/');
        let decl_path = decl_path.replace('\\', "/");
        let relative = decl_path.strip_prefix(root)?.strip_prefix('/')?;
        for (key, entry) in &manifest.exports {
            let Some(target) = export_primary_path(entry) else {
                continue;
            };
            let target = target.strip_prefix("./").unwrap_or(target);
            let Some(capture) = wildcard_capture(target, relative) else {
                continue;
            };
            let key_path = if key == "." {
                String::new()
            } else {
                key.strip_prefix("./").unwrap_or(key).to_string()
            };
            let subpath = match key_path.find('*') {
                Some(index) => {
                    let mut replaced = String::with_capacity(key_path.len() + capture.len());
                    replaced.push_str(&key_path[..index]);
                    replaced.push_str(&capture);
                    replaced.push_str(&key_path[index + 1..]);
                    replaced
                }
                None => key_path,
            };
            let specifier = if subpath.is_empty() {
                package_name.to_string()
            } else {
                format!("{package_name}/{subpath}")
            };
            let entry_path = format!("{root}/__tsp_lsp_implementation_entry__.tsp");
            let entry_text = format!("import \"{specifier}\";\n");
            let fs = OverlayFs {
                docs: &self.docs,
                synthetic: Some((&entry_path, &entry_text)),
                stdlib_dir: self.stdlib_dir.as_deref(),
            };
            return Some(SemanticModel::analyze_project_with_options(
                &entry_path,
                &fs,
                compilation_target,
                LinkMode::FullImplementation,
            ));
        }
        None
    }

    /// Returns the cached expanded model for `uri`, computing it on demand.
    pub fn expanded_analysis(&mut self, uri: &str) -> Option<&ExpandedModel> {
        self.analysis_with_expanded(uri)?.1
    }

    /// Evicts every cached snapshot that transitively depends on `path`.
    fn invalidate_path(&mut self, path: &str) {
        self.file_index.invalidate_path(path);
        self.invalidate_semantic_path(path);
    }

    /// Evicts semantic snapshots after an edit to an already-open overlay.
    ///
    /// Open documents are excluded from lightweight workspace discovery, so
    /// editing one cannot change the set of unopened files. Keep the
    /// discovery cache (and therefore avoid re-stat'ing every disk file).
    fn invalidate_overlay_path(&mut self, path: &str) {
        self.file_index.invalidate_overlay_path(path);
        self.invalidate_semantic_path(path);
    }

    fn invalidate_semantic_path(&mut self, path: &str) {
        self.semantic_epoch = self.semantic_epoch.wrapping_add(1);
        let canonical = std::fs::canonicalize(path)
            .ok()
            .map(|path| path.to_string_lossy().replace('\\', "/"));
        let canonical = canonical.as_deref();
        let matches = |candidate: &str| candidate == path || canonical == Some(candidate);
        let depends_on_path = |deps: &std::collections::HashSet<String>| {
            deps.contains(path) || canonical.is_some_and(|canonical| deps.contains(canonical))
        };
        let stale_models: Vec<String> = self
            .models
            .iter()
            .filter(|(key, entry)| matches(key) || depends_on_path(&entry.deps))
            .map(|(key, _)| key.clone())
            .collect();
        let stale_targets: Vec<(String, CompilationTarget)> = self
            .target_models
            .iter()
            .filter(|((key, _), entry)| matches(key) || depends_on_path(&entry.deps))
            .map(|(key, _)| key.clone())
            .collect();
        let stale_full: Vec<(String, CompilationTarget)> = self
            .full_models
            .iter()
            .filter(|((key, _), entry)| matches(key) || depends_on_path(&entry.deps))
            .map(|(key, _)| key.clone())
            .collect();
        let stale_expanded: Vec<String> = self
            .expanded
            .iter()
            .filter(|(key, entry)| matches(key) || depends_on_path(&entry.deps))
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale_models.iter().chain(&stale_expanded) {
            if key != path {
                if let Some(doc) = self.docs.get_mut(key) {
                    doc.dependency_epoch = self.semantic_epoch;
                }
            }
        }
        for key in &stale_models {
            self.models.remove(key);
            self.index_caches.remove(key);
            self.disk_line_indexes.remove(key);
        }
        for key in &stale_targets {
            self.target_models.remove(key);
            self.index_caches.remove(&key.0);
        }
        for key in &stale_full {
            self.full_models.remove(key);
            self.index_caches.remove(&key.0);
        }
        for key in &stale_expanded {
            self.expanded.remove(key);
            self.index_caches.remove(key);
        }
        // An index cache may exist for a document whose model was not yet
        // built; it still belongs to the changed path.
        if !stale_models.iter().any(|key| key == path) {
            self.index_caches.remove(path);
        }
        self.disk_line_indexes.remove(path);
    }

    /// Clears every cached model (used when the compilation target changes).
    fn invalidate_all(&mut self) {
        self.semantic_epoch = self.semantic_epoch.wrapping_add(1);
        for doc in self.docs.values_mut() {
            doc.dependency_epoch = self.semantic_epoch;
        }
        self.models.clear();
        self.target_models.clear();
        self.full_models.clear();
        self.expanded.clear();
        self.index_caches.clear();
        self.disk_line_indexes.clear();
        self.file_index.invalidate_all();
    }

    fn next_revision(&mut self) -> u64 {
        self.next_revision = self.next_revision.wrapping_add(1);
        self.next_revision
    }
}

fn export_primary_path(entry: &ExportEntry) -> Option<&str> {
    match entry {
        ExportEntry::Simple(path) => Some(path.as_str()),
        ExportEntry::Layered { types, source } => types.as_deref().or(source.as_deref()),
    }
}

/// Whether any non-stdlib `.d.tsp` contract in the model declares a user
/// macro.
///
/// Macro bodies live in the backing `.tsp` implementation module, so a
/// contract-only model cannot expand or diagnose those macro invocations.
/// Only these models need the full implementation layer for regular editing.
fn contract_declares_user_macros(model: &SemanticModel) -> bool {
    let modules = model.modules();
    model.symbols().iter_symbols().any(|symbol| {
        if symbol.kind != SymbolKind::Macro {
            return false;
        }
        let module = modules.module(symbol.module);
        !module.is_stdlib && module.is_declaration_file
    })
}

fn wildcard_capture(pattern: &str, text: &str) -> Option<String> {
    let Some((prefix, suffix)) = pattern.split_once('*') else {
        return (pattern == text).then(String::new);
    };
    if text.len() < prefix.len() + suffix.len()
        || !text.starts_with(prefix)
        || !text.ends_with(suffix)
    {
        return None;
    }
    Some(text[prefix.len()..text.len() - suffix.len()].to_string())
}

pub(crate) fn is_manifest_path(path: &str) -> bool {
    Path::new(path).file_name().and_then(|name| name.to_str()) == Some("tsp.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cancelled_cold_discovery_is_not_cached() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tsp-lsp-workspace-discovery-cancel-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("module.tsp");
        std::fs::write(&path, "export function discovered(): Int { return 1 }\n").expect("source");
        let mut workspace = Workspace::new();
        workspace.set_roots(vec![dir.clone()]);
        let cancelled = Arc::new(AtomicBool::new(true));
        workspace.replace_cancellation(Some(Arc::clone(&cancelled)));
        assert!(workspace
            .workspace_symbol_summaries("", "discovered")
            .is_empty());
        assert!(workspace.file_index.files().is_none());
        cancelled.store(false, Ordering::Relaxed);
        workspace.replace_cancellation(None);
        let results = workspace.workspace_symbol_summaries("", "discovered");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].1.name, "discovered");
        std::fs::remove_dir_all(dir).ok();
    }
}
