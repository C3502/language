//! In-memory document overlays, cached semantic models, and module loading.
//!
//! [`Workspace`] stores open editor documents and virtual files by canonical
//! path. [`OverlayFs`] exposes those buffers to `tsp-sema` while falling back
//! to [`DiskFs`] for files that are not open, so unsaved edits participate in
//! analysis without duplicating any semantic logic.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use tsp_ir::ExpandedModel;
use tsp_sema::{CompilationTarget, DiskFs, ModuleSource, SemanticModel};

use crate::handlers::ast_index::ModuleIndexCache;
use crate::position::{path_to_uri, uri_to_path, LineIndex};

/// Module source that prefers open/virtual documents over disk.
pub struct OverlayFs<'a> {
    docs: &'a HashMap<String, Document>,
}

impl ModuleSource for OverlayFs<'_> {
    fn read_module(&self, path: &str) -> Option<String> {
        if let Some(doc) = self.docs.get(path) {
            return Some(doc.text.to_string());
        }
        if let Some(specifier) = stdlib_specifiers_by_path().get(Path::new(path)) {
            if let Some((_, source)) = tsp_sema::stdlib::std_source(specifier) {
                return Some(source.to_string());
            }
        }
        DiskFs::new().read_module(path)
    }
}

/// Reverse map from embedded stdlib module paths to their specifiers.
///
/// Built once so every [`OverlayFs::read_module`] lookup is `O(1)` instead of
/// linearly scanning `all_std_specifiers()`.
fn stdlib_specifiers_by_path() -> &'static HashMap<PathBuf, &'static str> {
    static MAP: OnceLock<HashMap<PathBuf, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::with_capacity(tsp_sema::stdlib::all_std_specifiers().len());
        for &specifier in tsp_sema::stdlib::all_std_specifiers() {
            if let Some((std_path, _)) = tsp_sema::stdlib::std_source(specifier) {
                map.insert(PathBuf::from(std_path), specifier);
            }
        }
        map
    })
}

/// One open or virtual document tracked by the workspace.
struct Document {
    text: Arc<str>,
    line_index: Arc<LineIndex>,
    revision: u64,
    version: Option<i64>,
}

/// A cached semantic model together with the module paths it depends on.
struct CachedModel {
    model: SemanticModel,
    deps: HashSet<String>,
}

/// A cached expanded model together with its module dependency closure.
struct CachedExpanded {
    expanded: Option<ExpandedModel>,
    deps: HashSet<String>,
}

/// White-box cache statistics used by focused workspace tests.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub models: usize,
    pub target_models: usize,
    pub expanded: usize,
    pub index_caches: usize,
}

/// Owns open documents, URI mappings, and cached semantic snapshots.
pub struct Workspace {
    docs: HashMap<String, Document>,
    path_by_uri: HashMap<String, String>,
    uri_by_path: HashMap<String, String>,
    models: HashMap<String, CachedModel>,
    target_models: HashMap<(String, CompilationTarget), CachedModel>,
    expanded: HashMap<String, CachedExpanded>,
    index_caches: HashMap<String, Arc<ModuleIndexCache>>,
    roots: Vec<PathBuf>,
    next_revision: u64,
    stdlib_dir: Option<PathBuf>,
    target: CompilationTarget,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            docs: HashMap::new(),
            path_by_uri: HashMap::new(),
            uri_by_path: HashMap::new(),
            models: HashMap::new(),
            target_models: HashMap::new(),
            expanded: HashMap::new(),
            index_caches: HashMap::new(),
            roots: Vec::new(),
            next_revision: 0,
            stdlib_dir: None,
            target: CompilationTarget::host(),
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
        self.stdlib_dir = stdlib_dir.map(crate::stdlib::normalize_dir);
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
    pub(crate) fn discover_workspace_files(&self, current_path: &str) -> Vec<String> {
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
        discover_tsp_files(&roots, &excluded, current_path)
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
        let mut files = discover_tsp_files(std::slice::from_ref(&root), &excluded, from_file);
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
        }
    }

    /// Returns the URIs of all currently open documents.
    pub fn open_uris(&self) -> Vec<String> {
        let mut uris: Vec<String> = self
            .docs
            .keys()
            .filter_map(|path| self.uri_by_path.get(path).cloned())
            .collect();
        uris.sort();
        uris.dedup();
        uris
    }

    /// Records an opened document and invalidates dependent cached models.
    pub fn open(&mut self, uri: &str, text: &str) {
        self.open_with_version(uri, text, None);
    }

    /// Records an opened document with its LSP version.
    pub fn open_with_version(&mut self, uri: &str, text: &str, version: Option<i64>) {
        self.remember_uri(uri);
        let path = uri_to_path(uri);
        let revision = self.next_revision();
        self.docs.insert(
            path.clone(),
            Document {
                text: Arc::from(text),
                line_index: Arc::new(LineIndex::new(text)),
                revision,
                version,
            },
        );
        self.invalidate_path(&path);
    }

    /// Replaces the text of an already opened document.
    pub fn change(&mut self, uri: &str, text: &str) -> bool {
        self.change_with_version(uri, text, None)
    }

    /// Replaces an open document's text and records its LSP version.
    pub fn change_with_version(&mut self, uri: &str, text: &str, version: Option<i64>) -> bool {
        self.change_with_line_index(uri, text, LineIndex::new(text), version)
    }

    /// Replaces an open document's text with an already-built line index.
    ///
    /// The incremental `didChange` handler splices edits into a scratch
    /// buffer and keeps its `LineIndex` current between sequential edits, so
    /// it can hand the finished index over instead of rebuilding it again.
    pub fn change_with_line_index(
        &mut self,
        uri: &str,
        text: &str,
        line_index: LineIndex,
        version: Option<i64>,
    ) -> bool {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return false;
        };
        let revision = self.next_revision();
        if let Some(existing) = self.docs.get_mut(&path) {
            existing.text = Arc::from(text);
            existing.line_index = Arc::new(line_index);
            existing.revision = revision;
            if version.is_some() {
                existing.version = version;
            }
        } else {
            self.docs.insert(
                path.clone(),
                Document {
                    text: Arc::from(text),
                    line_index: Arc::new(line_index),
                    revision,
                    version,
                },
            );
        }
        self.invalidate_path(&path);
        true
    }

    /// Closes an open document, falling back to disk for later analysis.
    pub fn close(&mut self, uri: &str) {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return;
        };
        self.docs.remove(&path);
        self.invalidate_path(&path);
    }

    /// Stores a virtual file buffer used by browser clients.
    pub fn set_virtual(&mut self, uri: &str, source: &str) -> bool {
        self.open(uri, source);
        true
    }

    /// Removes a virtual file buffer. Returns whether one was present.
    pub fn remove_virtual(&mut self, uri: &str) -> bool {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return false;
        };
        let removed = self.docs.remove(&path).is_some();
        self.invalidate_path(&path);
        removed
    }

    /// Returns the current in-memory text of `uri`.
    pub fn text(&self, uri: &str) -> Option<&str> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| doc.text.as_ref())
    }

    /// Returns a cheap shared handle to the current in-memory text.
    pub fn text_arc(&self, uri: &str) -> Option<Arc<str>> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| Arc::clone(&doc.text))
    }

    /// Returns the cached line index for an open document.
    pub fn line_index(&self, uri: &str) -> Option<&LineIndex> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| doc.line_index.as_ref())
    }

    /// Returns a cheap shared handle to the cached line index.
    pub fn line_index_arc(&self, uri: &str) -> Option<Arc<LineIndex>> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| Arc::clone(&doc.line_index))
    }

    /// Returns the workspace revision of an open document.
    pub fn revision(&self, uri: &str) -> Option<u64> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| doc.revision)
    }

    /// Returns the LSP document version last reported for `uri`.
    pub fn version(&self, uri: &str) -> Option<i64> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).and_then(|doc| doc.version)
    }

    /// Returns the shared request-scoped module index cache for `uri`.
    ///
    /// The cache is evicted together with the cached semantic model of the
    /// document so repeated hover/definition/references/semantic-token
    /// requests reuse previously built syntax indexes instead of rebuilding
    /// them from scratch.
    pub fn index_cache(&mut self, uri: &str) -> Arc<ModuleIndexCache> {
        let path = self
            .path_by_uri
            .get(uri)
            .cloned()
            .unwrap_or_else(|| uri_to_path(uri));
        Arc::clone(
            self.index_caches
                .entry(path)
                .or_insert_with(|| Arc::new(ModuleIndexCache::new())),
        )
    }

    /// Returns the canonical module path of `uri`.
    pub fn path(&self, uri: &str) -> Option<&str> {
        self.path_by_uri.get(uri).map(String::as_str)
    }

    /// Evicts cached snapshots that depend on the module behind `uri`.
    ///
    /// Used for `workspace/didChangeWatchedFiles`, where the URI may refer to
    /// a file that is neither open nor previously resolved by the workspace.
    pub fn invalidate_uri(&mut self, uri: &str) {
        let path = self
            .path_by_uri
            .get(uri)
            .cloned()
            .unwrap_or_else(|| uri_to_path(uri));
        self.invalidate_path(&path);
    }

    /// Resolves the document URI for a module path.
    pub fn uri_for_path(&self, path: &str, is_stdlib: bool) -> String {
        if let Some(uri) = self.uri_by_path.get(path) {
            return uri.clone();
        }
        if is_stdlib {
            if let Some(dir) = &self.stdlib_dir {
                let candidate = dir.join(path);
                if candidate.is_file() {
                    let normalized = std::fs::canonicalize(&candidate).unwrap_or(candidate);
                    return path_to_uri(&normalized.to_string_lossy(), false);
                }
            }
        }
        path_to_uri(path, is_stdlib)
    }

    /// Returns the cached semantic model for `uri`, rebuilding on demand.
    pub fn analysis(&mut self, uri: &str) -> Option<&SemanticModel> {
        let path = self.path_by_uri.get(uri)?.clone();
        if !self.models.contains_key(&path) {
            let model = {
                let fs = OverlayFs { docs: &self.docs };
                SemanticModel::analyze_project_with_target(&path, &fs, self.target)
            };
            let deps = model_dependencies(&model);
            self.models
                .insert(path.clone(), CachedModel { model, deps });
        }
        self.models.get(&path).map(|entry| &entry.model)
    }

    /// Returns a semantic model for `uri` analyzed for `target`.
    ///
    /// The active target reuses [`Self::analysis`]; other targets are
    /// analyzed lazily and cached separately so navigation inside
    /// conditionally inactive code can resolve against that region's target.
    pub fn analysis_for_target(
        &mut self,
        uri: &str,
        target: CompilationTarget,
    ) -> Option<&SemanticModel> {
        if target == self.target {
            return self.analysis(uri);
        }
        let path = self.path_by_uri.get(uri)?.clone();
        let key = (path.clone(), target);
        if !self.target_models.contains_key(&key) {
            let model = {
                let fs = OverlayFs { docs: &self.docs };
                SemanticModel::analyze_project_with_target(&path, &fs, target)
            };
            let deps = model_dependencies(&model);
            self.target_models
                .insert(key.clone(), CachedModel { model, deps });
        }
        self.target_models.get(&key).map(|entry| &entry.model)
    }

    /// Analyzes `uri` and returns the raw model together with its expanded
    /// model, when the module declares user macros.
    ///
    /// Both snapshots are cached and evicted together by dependency-closure
    /// invalidation. Modules without user macros cache `None`, so expansion
    /// costs nothing for ordinary code.
    pub fn analysis_with_expanded(
        &mut self,
        uri: &str,
    ) -> Option<(&SemanticModel, Option<&ExpandedModel>)> {
        let path = self.path_by_uri.get(uri)?.clone();
        if !self.models.contains_key(&path) {
            let model = {
                let fs = OverlayFs { docs: &self.docs };
                SemanticModel::analyze_project_with_target(&path, &fs, self.target)
            };
            let deps = model_dependencies(&model);
            self.models
                .insert(path.clone(), CachedModel { model, deps });
        }
        if !self.expanded.contains_key(&path) {
            let expanded = self.models.get(&path).and_then(|entry| {
                tsp_ir::has_user_macros(&entry.model).then(|| tsp_ir::expand_model(&entry.model))
            });
            let deps = expanded
                .as_ref()
                .map(|expanded| model_dependencies(&expanded.model))
                .unwrap_or_default();
            self.expanded
                .insert(path.clone(), CachedExpanded { expanded, deps });
        }
        let model = self.models.get(&path)?;
        let expanded = self
            .expanded
            .get(&path)
            .and_then(|entry| entry.expanded.as_ref());
        Some((&model.model, expanded))
    }

    /// Returns the cached expanded model for `uri`, computing it on demand.
    pub fn expanded_analysis(&mut self, uri: &str) -> Option<&ExpandedModel> {
        self.analysis_with_expanded(uri)?.1
    }

    /// Analyzes `path` as the entry module without populating the model cache.
    ///
    /// Reference collection re-analyzes each non-stdlib module with itself as
    /// the entry so the semantic model's `NodeId`-keyed reference maps reflect
    /// that module rather than whatever entry the caller opened.
    pub(crate) fn analyze_module(&self, path: &str) -> SemanticModel {
        let fs = OverlayFs { docs: &self.docs };
        SemanticModel::analyze_project_with_target(path, &fs, self.target)
    }

    /// Evicts every cached snapshot that transitively depends on `path`.
    fn invalidate_path(&mut self, path: &str) {
        let stale_models: Vec<String> = self
            .models
            .iter()
            .filter(|(key, entry)| key.as_str() == path || entry.deps.contains(path))
            .map(|(key, _)| key.clone())
            .collect();
        let stale_targets: Vec<(String, CompilationTarget)> = self
            .target_models
            .iter()
            .filter(|((key, _), entry)| key == path || entry.deps.contains(path))
            .map(|(key, _)| key.clone())
            .collect();
        let stale_expanded: Vec<String> = self
            .expanded
            .iter()
            .filter(|(key, entry)| key.as_str() == path || entry.deps.contains(path))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &stale_models {
            self.models.remove(key);
            self.index_caches.remove(key);
        }
        for key in &stale_targets {
            self.target_models.remove(key);
            self.index_caches.remove(&key.0);
        }
        for key in &stale_expanded {
            self.expanded.remove(key);
        }
        // An index cache may exist for a document whose model was not yet
        // built; it still belongs to the changed path.
        if !stale_models.iter().any(|key| key == path) {
            self.index_caches.remove(path);
        }
    }

    /// Clears every cached model (used when the compilation target changes).
    fn invalidate_all(&mut self) {
        self.models.clear();
        self.target_models.clear();
        self.expanded.clear();
        self.index_caches.clear();
    }

    fn next_revision(&mut self) -> u64 {
        self.next_revision = self.next_revision.wrapping_add(1);
        self.next_revision
    }

    fn remember_uri(&mut self, uri: &str) {
        let path = uri_to_path(uri);
        self.path_by_uri.insert(uri.to_string(), path.clone());
        self.uri_by_path.insert(path, uri.to_string());
    }
}

fn model_dependencies(model: &SemanticModel) -> HashSet<String> {
    model
        .modules()
        .iter()
        .map(|module| module.path.clone())
        .collect()
}

/// Directory names skipped by the bounded workspace walk.
const SCAN_SKIPPED_DIRS: &[&str] = &[".git", "node_modules", "target", "dist"];
/// Maximum directory nesting explored by the bounded workspace walk.
const SCAN_MAX_DEPTH: usize = 10;
/// Maximum number of files inspected before the walk stops.
const SCAN_MAX_FILES: usize = 2000;

/// Walks `roots` for `.tsp` files with depth and count bounds.
///
/// `excluded` holds canonical file paths to skip (open documents or the
/// standard-library tree); `current_path` is also skipped. Directory symlinks
/// are never followed, and common dependency/build directories are ignored.
pub(crate) fn discover_tsp_files(
    roots: &[PathBuf],
    excluded: &[PathBuf],
    current_path: &str,
) -> Vec<String> {
    let mut files = Vec::new();
    let mut inspected = 0usize;
    for root in roots {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !root.is_dir() {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if inspected >= SCAN_MAX_FILES {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if inspected >= SCAN_MAX_FILES {
                    break;
                }
                let file_type = match entry.file_type() {
                    Ok(file_type) => file_type,
                    Err(_) => continue,
                };
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    if depth < SCAN_MAX_DEPTH
                        && !SCAN_SKIPPED_DIRS.contains(&name.as_ref())
                        && !excluded.iter().any(|skip| path.starts_with(skip))
                    {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                inspected += 1;
                if !file_type.is_file() || !is_tsp_path(&path) {
                    continue;
                }
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                let text = canonical.to_string_lossy().into_owned();
                if text == current_path || excluded.iter().any(|skip| skip == &canonical) {
                    continue;
                }
                files.push(text);
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

fn is_tsp_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".tsp"))
}

fn relative_module_path(base_dir: &Path, target: &str) -> Option<String> {
    let target = Path::new(target);
    let stripped = target.to_str().and_then(|path| {
        path.strip_suffix(".d.tsp")
            .or_else(|| path.strip_suffix(".tsp"))
    })?;
    let target = Path::new(stripped);
    let base_parts: Vec<_> = base_dir.components().collect();
    let target_parts: Vec<_> = target.components().collect();
    if target_parts.is_empty() {
        return None;
    }
    let mut common = 0;
    while common < base_parts.len()
        && common + 1 < target_parts.len()
        && base_parts[common] == target_parts[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..base_parts.len() {
        parts.push("..".to_string());
    }
    for part in &target_parts[common..] {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    let joined = parts.join("/");
    if joined.starts_with('.') {
        Some(joined)
    } else {
        Some(format!("./{joined}"))
    }
}
