//! In-memory document overlays, cached semantic models, and module loading.
//!
//! [`Workspace`] stores open editor documents and virtual files by canonical
//! path. [`OverlayFs`] exposes those buffers to `tsp-sema` while falling back
//! to [`DiskFs`] for files that are not open, so unsaved edits participate in
//! analysis without duplicating any semantic logic.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tsp_ir::ExpandedModel;
use tsp_sema::{CompilationTarget, DiskFs, ModuleSource, SemanticModel};

use crate::position::{path_to_uri, uri_to_path, LineIndex};

/// Module source that prefers open/virtual documents over disk.
pub struct OverlayFs<'a> {
    docs: &'a HashMap<String, String>,
}

impl ModuleSource for OverlayFs<'_> {
    fn read_module(&self, path: &str) -> Option<String> {
        if let Some(text) = self.docs.get(path) {
            return Some(text.clone());
        }
        for specifier in tsp_sema::stdlib::all_std_specifiers() {
            if let Some((std_path, source)) = tsp_sema::stdlib::std_source(specifier) {
                if std_path == path {
                    return Some(source.to_string());
                }
            }
        }
        DiskFs::new().read_module(path)
    }
}

/// Owns open documents, URI mappings, and cached semantic snapshots.
pub struct Workspace {
    docs: HashMap<String, String>,
    path_by_uri: HashMap<String, String>,
    uri_by_path: HashMap<String, String>,
    line_indexes: HashMap<String, LineIndex>,
    models: HashMap<String, SemanticModel>,
    target_models: HashMap<(String, CompilationTarget), SemanticModel>,
    expanded: HashMap<String, Option<ExpandedModel>>,
    stdlib_dir: Option<PathBuf>,
    target: CompilationTarget,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            docs: HashMap::new(),
            path_by_uri: HashMap::new(),
            uri_by_path: HashMap::new(),
            line_indexes: HashMap::new(),
            models: HashMap::new(),
            target_models: HashMap::new(),
            expanded: HashMap::new(),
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

    /// Returns the compilation target used for conditional compilation.
    pub fn target(&self) -> CompilationTarget {
        self.target
    }

    /// Updates the compilation target, invalidating cached semantic models.
    pub fn set_target(&mut self, target: CompilationTarget) {
        if self.target != target {
            self.target = target;
            self.invalidate();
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

    /// Records an opened document and invalidates cached models.
    pub fn open(&mut self, uri: &str, text: &str) {
        self.remember_uri(uri);
        let path = uri_to_path(uri);
        self.docs.insert(path, text.to_string());
        self.line_indexes
            .insert(uri.to_string(), LineIndex::new(text));
        self.invalidate();
    }

    /// Replaces the text of an already opened document.
    pub fn change(&mut self, uri: &str, text: &str) -> bool {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return false;
        };
        self.docs.insert(path, text.to_string());
        self.line_indexes
            .insert(uri.to_string(), LineIndex::new(text));
        self.invalidate();
        true
    }

    /// Closes an open document, falling back to disk for later analysis.
    pub fn close(&mut self, uri: &str) {
        if let Some(path) = self.path_by_uri.get(uri) {
            self.docs.remove(path);
        }
        self.line_indexes.remove(uri);
        self.invalidate();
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
        self.line_indexes.remove(uri);
        self.invalidate();
        removed
    }

    /// Returns the current in-memory text of `uri`.
    pub fn text(&self, uri: &str) -> Option<&str> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(String::as_str)
    }

    /// Returns the cached line index for an open document.
    pub fn line_index(&self, uri: &str) -> Option<&LineIndex> {
        self.line_indexes.get(uri)
    }

    /// Returns the canonical module path of `uri`.
    pub fn path(&self, uri: &str) -> Option<&str> {
        self.path_by_uri.get(uri).map(String::as_str)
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
            self.models.insert(path.clone(), model);
        }
        self.models.get(&path)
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
            self.target_models.insert(key.clone(), model);
        }
        self.target_models.get(&key)
    }

    /// Analyzes `uri` and returns the raw model together with its expanded
    /// model, when the module declares user macros.
    ///
    /// Both snapshots are cached and cleared together by [`Self::invalidate`].
    /// Modules without user macros cache `None`, so expansion costs nothing
    /// for ordinary code.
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
            self.models.insert(path.clone(), model);
        }
        if !self.expanded.contains_key(&path) {
            let expanded = self
                .models
                .get(&path)
                .and_then(|raw| tsp_ir::has_user_macros(raw).then(|| tsp_ir::expand_model(raw)));
            self.expanded.insert(path.clone(), expanded);
        }
        let model = self.models.get(&path)?;
        let expanded = self.expanded.get(&path).and_then(Option::as_ref);
        Some((model, expanded))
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

    fn remember_uri(&mut self, uri: &str) {
        let path = uri_to_path(uri);
        self.path_by_uri.insert(uri.to_string(), path.clone());
        self.uri_by_path.insert(path, uri.to_string());
    }

    fn invalidate(&mut self) {
        self.models.clear();
        self.target_models.clear();
        self.expanded.clear();
    }
}
