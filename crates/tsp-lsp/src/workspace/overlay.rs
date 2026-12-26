//! Open-buffer and virtual-filesystem adapter used during semantic analysis.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tsp_sema::{DiskFs, ModuleSource};

use super::Document;

/// Module source that prefers open/virtual documents over disk.
pub struct OverlayFs<'a> {
    pub(super) docs: &'a HashMap<String, Document>,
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
