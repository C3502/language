//! Open-document overlays, revisions, line indexes, and URI mappings.

use std::sync::Arc;

use crate::handlers::ast_index::ModuleIndexCache;
use crate::position::{path_to_uri, uri_to_path, LineIndex};

use super::{is_manifest_path, Workspace};

/// One open or virtual document tracked by the workspace.
pub struct Document {
    pub(super) text: Arc<str>,
    pub(super) line_index: Arc<LineIndex>,
    pub(super) revision: u64,
    pub(super) version: Option<i64>,
    pub(super) dependency_epoch: u64,
    pub(super) desynchronized: bool,
}

impl Workspace {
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
                dependency_epoch: 0,
                desynchronized: false,
            },
        );
        if is_manifest_path(&path) {
            self.invalidate_all();
        } else {
            self.invalidate_path(&path);
        }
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
        let existed = self.docs.contains_key(&path);
        if let Some(existing) = self.docs.get_mut(&path) {
            existing.text = Arc::from(text);
            existing.line_index = Arc::new(line_index);
            existing.revision = revision;
            if version.is_some() {
                existing.version = version;
            }
            existing.desynchronized = false;
        } else {
            self.docs.insert(
                path.clone(),
                Document {
                    text: Arc::from(text),
                    line_index: Arc::new(line_index),
                    revision,
                    version,
                    dependency_epoch: 0,
                    desynchronized: false,
                },
            );
        }
        if is_manifest_path(&path) {
            self.invalidate_all();
        } else if existed {
            self.invalidate_overlay_path(&path);
        } else {
            self.invalidate_path(&path);
        }
        self.aliases_by_path
            .entry(path)
            .or_default()
            .insert(uri.to_string());
        true
    }

    /// Closes an open document, falling back to disk for later analysis.
    pub fn close(&mut self, uri: &str) {
        let Some(path) = self.path_by_uri.get(uri).cloned() else {
            return;
        };
        self.path_by_uri.remove(uri);
        if let Some(aliases) = self.aliases_by_path.get_mut(&path) {
            aliases.remove(uri);
            if !aliases.is_empty() {
                let surviving = aliases
                    .iter()
                    .find(|uri| uri.starts_with("file://localhost/"))
                    .or_else(|| aliases.iter().next())
                    .cloned();
                if let Some(surviving) = surviving {
                    self.uri_by_path.insert(path, surviving);
                }
                return;
            }
        }
        self.uri_by_path.remove(&path);
        self.aliases_by_path.remove(&path);
        self.docs.remove(&path);
        if is_manifest_path(&path) {
            self.invalidate_all();
        } else {
            self.invalidate_path(&path);
        }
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
        self.path_by_uri.retain(|_, value| value != &path);
        self.aliases_by_path.remove(&path);
        self.uri_by_path.remove(&path);
        if is_manifest_path(&path) {
            self.invalidate_all();
        } else {
            self.invalidate_path(&path);
        }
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

    /// Returns a cached line index for a path. Open documents reuse the index
    /// owned by their buffer; unopened files are indexed once and evicted by
    /// the same dependency invalidation as semantic models.
    pub fn line_index_for_path(&mut self, path: &str) -> Option<Arc<LineIndex>> {
        if let Some(doc) = self.docs.get(path) {
            return Some(Arc::clone(&doc.line_index));
        }
        if let Some(index) = self.disk_line_indexes.get(path) {
            return Some(Arc::clone(index));
        }
        let source = std::fs::read_to_string(path).ok()?;
        let index = Arc::new(LineIndex::new(&source));
        self.disk_line_indexes
            .insert(path.to_string(), Arc::clone(&index));
        Some(index)
    }

    /// Returns the workspace revision of an open document.
    pub fn revision(&self, uri: &str) -> Option<u64> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).map(|doc| doc.revision)
    }

    /// Returns a revision for semantic-token caching that also changes when
    /// another module invalidates this document's semantic snapshot.
    pub(crate) fn semantic_revision(&self, uri: &str) -> Option<(u64, u64)> {
        let path = self.path_by_uri.get(uri)?;
        let doc = self.docs.get(path)?;
        // Only edits to this document or paths that are actual dependencies
        // of it should change its semantic-token revision.
        Some((doc.revision, doc.dependency_epoch))
    }

    /// Returns the LSP document version last reported for `uri`.
    pub fn version(&self, uri: &str) -> Option<i64> {
        let path = self.path_by_uri.get(uri)?;
        self.docs.get(path).and_then(|doc| doc.version)
    }

    pub(crate) fn is_desynchronized(&self, uri: &str) -> bool {
        self.path_by_uri
            .get(uri)
            .and_then(|path| self.docs.get(path))
            .is_some_and(|doc| doc.desynchronized)
    }

    pub(crate) fn is_desynchronized_path(&self, path: &str) -> bool {
        self.docs.get(path).is_some_and(|doc| doc.desynchronized)
    }

    pub(crate) fn mark_desynchronized(&mut self, uri: &str) {
        if let Some(path) = self.path_by_uri.get(uri) {
            if let Some(doc) = self.docs.get_mut(path) {
                doc.desynchronized = true;
            }
        }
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
        if is_manifest_path(&path) {
            self.invalidate_all();
        } else {
            self.invalidate_path(&path);
        }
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
    fn remember_uri(&mut self, uri: &str) {
        let path = uri_to_path(uri);
        self.aliases_by_path
            .entry(path.clone())
            .or_default()
            .insert(uri.to_string());
        self.path_by_uri.insert(uri.to_string(), path.clone());
        let surviving = self.aliases_by_path[&path]
            .iter()
            .find(|uri| uri.starts_with("file://localhost/"))
            .or_else(|| self.aliases_by_path[&path].iter().next())
            .cloned();
        if let Some(surviving) = surviving {
            self.uri_by_path.insert(path, surviving);
        }
    }
}
