//! AST-lifetime owner and per-document cache for syntax indexes.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use tsp_diagnostics::SourceId;
use tsp_syntax::ast::SourceFile;

use super::ModuleIndex;

/// Owned wrapper around a [`ModuleIndex`] that keeps the parsed
/// [`SourceFile`] it borrows from alive for as long as the index exists.
pub struct OwnedModuleIndex {
    // Drop order matters: `index` borrows from `_ast` and drops first.
    index: ModuleIndex<'static>,
    _ast: Arc<SourceFile>,
}

impl OwnedModuleIndex {
    fn build(ast: Arc<SourceFile>) -> Self {
        // SAFETY: `_ast` owns the `Arc<SourceFile>` allocation for the whole
        // lifetime of the returned value. The allocation is immutable and
        // address-stable, and the `index` field is dropped before `_ast`, so
        // every reference stored in `index` stays valid while it is alive.
        let source: &'static SourceFile = unsafe { &*Arc::as_ptr(&ast) };
        Self {
            index: ModuleIndex::build(source),
            _ast: ast,
        }
    }
}

impl Deref for OwnedModuleIndex {
    type Target = ModuleIndex<'static>;

    fn deref(&self) -> &Self::Target {
        &self.index
    }
}

/// Cache of syntax indexes keyed by the identity of the parsed AST.
///
/// A cache can be shared across requests (the workspace keeps one per open
/// document) because entries are keyed by the `Arc<SourceFile>` allocation
/// pointer and own a cloned `Arc` keep-alive. Rebuilding a semantic model
/// produces fresh allocations, so stale entries are never reused by mistake.
pub struct ModuleIndexCache {
    entries: Mutex<HashMap<usize, Arc<OwnedModuleIndex>>>,
}

impl Default for ModuleIndexCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleIndexCache {
    /// Creates an empty index cache.
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Returns the cached index for `ast`, building it once per AST.
    pub fn get(&self, _source_id: SourceId, ast: &Arc<SourceFile>) -> Arc<OwnedModuleIndex> {
        let key = Arc::as_ptr(ast) as usize;
        {
            let entries = self
                .entries
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(index) = entries.get(&key) {
                return Arc::clone(index);
            }
        }
        let index = Arc::new(OwnedModuleIndex::build(Arc::clone(ast)));
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(key, Arc::clone(&index));
        index
    }

    /// Returns the number of cached indexes.
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    /// Returns whether the cache contains no indexes.
    pub fn is_empty(&self) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }
}
