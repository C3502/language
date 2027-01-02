//! Open-buffer and virtual-filesystem adapter used during semantic analysis.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tsp_sema::{DiskFs, ModuleSource};

use super::Document;

/// Module source that prefers open/virtual documents over disk.
pub struct OverlayFs<'a> {
    pub(super) docs: &'a HashMap<String, Document>,
    /// Optional synthetic file (`(path, text)`) injected for an analysis run.
    pub(super) synthetic: Option<(&'a str, &'a str)>,
    /// Optional on-disk standard-library directory read by `tsp-sema`.
    pub(super) stdlib_dir: Option<&'a Path>,
}

impl OverlayFs<'_> {
    fn document_text(&self, path: &str) -> Option<&str> {
        if let Some(text) = self.lookup_document(path) {
            return Some(text);
        }
        if let Some((synthetic_path, text)) = self.synthetic {
            if synthetic_path == path || normalize_path(synthetic_path) == normalize_path(path) {
                return Some(text);
            }
        }
        None
    }

    /// Looks up an open document by its literal path, its forward-slash form,
    /// or a canonical alias (for example a symlink or macOS `/var` path).
    fn lookup_document(&self, path: &str) -> Option<&str> {
        if let Some(doc) = self.docs.get(path) {
            return Some(doc.text.as_ref());
        }
        let normalized = normalize_path(path);
        if let Some(doc) = self.docs.get(&normalized) {
            return Some(doc.text.as_ref());
        }
        let file_name = Path::new(path).file_name()?;
        let has_same_name = self
            .docs
            .keys()
            .any(|doc_path| Path::new(doc_path).file_name() == Some(file_name));
        if !has_same_name {
            return None;
        }
        let canonical = canonical_path(path);
        if let Some(canonical) = &canonical {
            if let Some(doc) = self.docs.get(canonical) {
                return Some(doc.text.as_ref());
            }
        }
        self.docs.iter().find_map(|(doc_path, doc)| {
            (normalize_path(doc_path) == normalized
                || (Path::new(doc_path).file_name() == Some(file_name)
                    && canonical.as_ref().is_some_and(|canonical| {
                        canonical_path(doc_path).as_ref() == Some(canonical)
                    })))
            .then_some(doc.text.as_ref())
        })
    }
}

impl ModuleSource for OverlayFs<'_> {
    fn read_module(&self, path: &str) -> Option<String> {
        if let Some(text) = self.document_text(path) {
            return Some(text.to_string());
        }
        if let Some(specifier) = stdlib_specifiers_by_path().get(Path::new(path)) {
            if let Some((_, source)) = tsp_sema::stdlib::std_source(specifier) {
                return Some(source.to_string());
            }
        }
        DiskFs::new().read_module(path)
    }

    fn read_text(&self, path: &str) -> Option<String> {
        if let Some(text) = self.document_text(path) {
            return Some(text.to_string());
        }
        std::fs::read_to_string(path).ok()
    }

    fn stdlib_dir(&self) -> Option<&Path> {
        self.stdlib_dir
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        let mut children = BTreeSet::new();
        let mut exists = false;
        if let Ok(entries) = std::fs::read_dir(dir) {
            exists = true;
            for entry in entries.flatten() {
                children.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
        for path in self.docs.keys() {
            if let Some(child) = direct_child_name(dir, path) {
                children.insert(child);
            }
        }
        if let Some((path, _)) = self.synthetic {
            if let Some(child) = direct_child_name(dir, path) {
                children.insert(child);
            }
        }
        (exists || !children.is_empty()).then(|| children.into_iter().collect())
    }
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

fn canonical_path(path: &str) -> Option<String> {
    std::fs::canonicalize(path)
        .ok()
        .map(|path| normalize_path(&path.to_string_lossy()))
}

/// Returns the direct child name of `dir` on the way to `path`.
fn direct_child_name(dir: &str, path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let dir = dir.replace('\\', "/");
    let dir = dir.trim_end_matches('/');
    let rest = if dir.is_empty() {
        path.strip_prefix('/').unwrap_or(path.as_str())
    } else {
        path.strip_prefix(dir)?.strip_prefix('/')?
    };
    let child = rest.split('/').next().filter(|child| !child.is_empty())?;
    Some(child.to_string())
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
