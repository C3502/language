//! In-memory document overlays, cached semantic models, and module loading.
//!
//! [`Workspace`] stores open editor documents and virtual files by canonical
//! path. [`OverlayFs`] exposes those buffers to `tsp-sema` while falling back
//! to [`DiskFs`] for files that are not open, so unsaved edits participate in
//! analysis without duplicating any semantic logic.

use std::collections::HashMap;

use tsp_sema::{DiskFs, ModuleSource, SemanticModel};

use crate::position::{path_to_uri, uri_to_path};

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
#[derive(Default)]
pub struct Workspace {
    docs: HashMap<String, String>,
    path_by_uri: HashMap<String, String>,
    uri_by_path: HashMap<String, String>,
    models: HashMap<String, SemanticModel>,
}

impl Workspace {
    /// Creates an empty workspace.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an opened document and invalidates cached models.
    pub fn open(&mut self, uri: &str, text: &str) {
        self.remember_uri(uri);
        let path = uri_to_path(uri);
        self.docs.insert(path, text.to_string());
        self.invalidate();
    }

    /// Replaces the text of an already opened document.
    pub fn change(&mut self, uri: &str, text: &str) -> bool {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return false;
        };
        self.docs.insert(path, text.to_string());
        self.invalidate();
        true
    }

    /// Closes an open document, falling back to disk for later analysis.
    pub fn close(&mut self, uri: &str) {
        if let Some(path) = self.path_by_uri.get(uri) {
            self.docs.remove(path);
        }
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
        self.invalidate();
        removed
    }

    /// Returns the current in-memory text of `uri`.
    pub fn text(&self, uri: &str) -> Option<&str> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(String::as_str)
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
        path_to_uri(path, is_stdlib)
    }

    /// Returns the cached semantic model for `uri`, rebuilding on demand.
    pub fn analysis(&mut self, uri: &str) -> Option<&SemanticModel> {
        let path = self.path_by_uri.get(uri)?.clone();
        if !self.models.contains_key(&path) {
            let model = {
                let fs = OverlayFs { docs: &self.docs };
                SemanticModel::analyze_project(&path, &fs)
            };
            self.models.insert(path.clone(), model);
        }
        self.models.get(&path)
    }

    fn remember_uri(&mut self, uri: &str) {
        let path = uri_to_path(uri);
        self.path_by_uri.insert(uri.to_string(), path.clone());
        self.uri_by_path.insert(path, uri.to_string());
    }

    fn invalidate(&mut self) {
        self.models.clear();
    }
}
