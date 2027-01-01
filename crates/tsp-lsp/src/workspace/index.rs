//! Revision-keyed lightweight syntax summaries for unopened workspace files.
//!
//! Semantic analysis is intentionally absent here.  Export completion and
//! workspace-symbol search only need top-level declaration syntax, so parsing
//! and indexing once per file is enough until its metadata changes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use tsp_diagnostics::SourceId;
use tsp_syntax::ast::{
    BindingPattern, Declaration, ExportKind, ExportModifier, ModuleItem, SourceFile, StmtKind,
    VariableKind,
};

use crate::handlers::ast_index::{DeclEntry, DeclKind, ModuleIndex};

/// A lightweight summary of one exported name.
#[derive(Clone, Debug)]
pub struct ExportedSymbolSummary {
    pub name: String,
    pub has_value: bool,
    pub has_type: bool,
}

/// A lightweight summary of a workspace symbol declaration.
#[derive(Clone, Debug)]
pub struct WorkspaceSymbolSummary {
    pub name: String,
    pub kind: u32,
    pub full_span: tsp_diagnostics::Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fingerprint {
    modified: Option<SystemTime>,
    len: u64,
}

struct IndexEntry {
    fingerprint: Fingerprint,
    exports: Vec<ExportedSymbolSummary>,
    symbols: Vec<WorkspaceSymbolSummary>,
}

/// Per-workspace cache keyed by canonical path and file metadata.
#[derive(Default)]
pub(super) struct WorkspaceIndex {
    files: Option<Vec<String>>,
    entries: HashMap<String, IndexEntry>,
    generation: u64,
    entries_generation: Option<u64>,
    metadata_calls: usize,
}

impl WorkspaceIndex {
    pub(super) fn invalidate_path(&mut self, path: &str) {
        self.generation = self.generation.wrapping_add(1);
        self.entries_generation = None;
        self.entries.remove(path);
        // A watcher may report creation of a path that the previous bounded
        // walk never saw. Rediscovery is lazy and only happens on the next
        // interactive workspace query.
        self.files = None;
    }

    /// Invalidates summaries for an already-open overlay without forcing a
    /// fresh disk walk.  Overlay edits cannot add/remove unopened workspace
    /// members, so the discovered file list remains valid.
    pub(super) fn invalidate_overlay_path(&mut self, path: &str) {
        // The overlay path is excluded from lightweight disk summaries. Its
        // text changing therefore does not make any unopened entry stale.
        self.entries.remove(path);
    }

    pub(super) fn invalidate_all(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries_generation = None;
        self.files = None;
        self.entries.clear();
    }

    pub(super) fn cached_file_count(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn replace_files(&mut self, files: Vec<String>) {
        self.files = Some(files);
    }

    pub(super) fn files(&self) -> Option<&[String]> {
        self.files.as_deref()
    }

    fn ensure_entries<'a>(
        &mut self,
        paths: impl Iterator<Item = &'a str>,
        excluded: &HashSet<String>,
        cancelled: &impl Fn() -> bool,
    ) {
        if self.entries_generation == Some(self.generation) {
            return;
        }
        let mut present = HashSet::new();
        for path in paths {
            if cancelled() {
                return;
            }
            if excluded.contains(path) || !path.ends_with(".tsp") {
                continue;
            }
            present.insert(path.to_string());
            self.metadata_calls = self.metadata_calls.saturating_add(1);
            let Ok(metadata) = fs::metadata(path) else {
                self.entries.remove(path);
                continue;
            };
            let fingerprint = Fingerprint {
                modified: metadata.modified().ok(),
                len: metadata.len(),
            };
            if self
                .entries
                .get(path)
                .is_some_and(|entry| entry.fingerprint == fingerprint)
            {
                continue;
            }
            let Ok(source) = fs::read_to_string(path) else {
                self.entries.remove(path);
                continue;
            };
            let parsed = parse_lightweight(path, &source);
            self.entries.insert(
                path.to_string(),
                IndexEntry {
                    fingerprint,
                    exports: exports(&parsed.file),
                    symbols: symbols(&parsed.file),
                },
            );
        }
        self.entries.retain(|path, _| present.contains(path));
        self.entries_generation = Some(self.generation);
    }

    #[cfg(test)]
    fn metadata_calls(&self) -> usize {
        self.metadata_calls
    }

    pub(super) fn exports(
        &mut self,
        paths: &[String],
        excluded: &HashSet<String>,
        prefix_lower: &str,
        cancelled: &impl Fn() -> bool,
    ) -> Vec<(String, Vec<ExportedSymbolSummary>)> {
        self.ensure_entries(paths.iter().map(String::as_str), excluded, cancelled);
        if cancelled() {
            return Vec::new();
        }
        paths
            .iter()
            .filter(|path| !excluded.contains(*path))
            .filter_map(|path| {
                let entry = self.entries.get(path)?;
                let matching: Vec<_> = entry
                    .exports
                    .iter()
                    .filter(|export| {
                        prefix_lower.is_empty()
                            || export.name.to_lowercase().starts_with(prefix_lower)
                    })
                    .cloned()
                    .collect();
                (!matching.is_empty()).then(|| (path.clone(), matching))
            })
            .collect()
    }

    pub(super) fn symbols(
        &mut self,
        paths: &[String],
        excluded: &HashSet<String>,
        query_lower: &str,
        cancelled: &impl Fn() -> bool,
    ) -> Vec<(String, WorkspaceSymbolSummary)> {
        self.ensure_entries(paths.iter().map(String::as_str), excluded, cancelled);
        if cancelled() {
            return Vec::new();
        }
        let mut result = Vec::new();
        for path in paths {
            if excluded.contains(path) {
                continue;
            }
            let Some(entry) = self.entries.get(path) else {
                continue;
            };
            result.extend(
                entry
                    .symbols
                    .iter()
                    .filter(|symbol| {
                        query_lower.is_empty() || symbol.name.to_lowercase().contains(query_lower)
                    })
                    .map(|symbol| (path.clone(), symbol.clone())),
            );
        }
        result
    }
}

fn parse_lightweight(path: &str, source: &str) -> tsp_syntax::ParseResult {
    if Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".d.tsp"))
    {
        tsp_syntax::parse_declaration(SourceId(0), source)
    } else {
        tsp_syntax::parse(SourceId(0), source)
    }
}

fn exports(file: &SourceFile) -> Vec<ExportedSymbolSummary> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let index = ModuleIndex::build(file);
    for item in &file.items {
        if let ModuleItem::Export(declaration) = item {
            if let ExportKind::Named(specifiers, _) = &declaration.kind {
                for specifier in specifiers {
                    let exported = specifier
                        .alias
                        .as_ref()
                        .unwrap_or(&specifier.name)
                        .name
                        .clone();
                    let local = &specifier.name.name;
                    let flags = declaration_flags(&index, local).unwrap_or((true, true));
                    push_export(
                        &mut result,
                        &mut seen,
                        exported,
                        if specifier.is_type_only {
                            (false, flags.1)
                        } else {
                            flags
                        },
                    );
                }
            }
            continue;
        }
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        match &statement.kind {
            StmtKind::Variable(variable) if variable.is_export => {
                for_each_binding_ident(&variable.pattern, &mut |name| {
                    push_export(&mut result, &mut seen, name, (true, variable.ty.is_some()));
                });
            }
            StmtKind::TypeAlias(alias) if alias.is_export => {
                push_export(
                    &mut result,
                    &mut seen,
                    alias.name.name.clone(),
                    (false, true),
                );
            }
            StmtKind::Decl(declaration) => {
                collect_declaration_export(declaration, &mut result, &mut seen)
            }
            _ => {}
        }
    }
    result
}

fn collect_declaration_export(
    declaration: &Declaration,
    result: &mut Vec<ExportedSymbolSummary>,
    seen: &mut HashSet<String>,
) {
    let (exported, name, flags) = match declaration {
        Declaration::Class(value) => (
            value.export != ExportModifier::None,
            value.name.as_ref().map(|name| name.name.clone()),
            (true, true),
        ),
        Declaration::Interface(value) => (
            value.is_export,
            Some(value.name.name.clone()),
            (false, true),
        ),
        Declaration::Effect(value) => (
            value.is_export,
            Some(value.name.name.clone()),
            (false, true),
        ),
        Declaration::Enum(value) => (value.is_export, Some(value.name.name.clone()), (true, true)),
        Declaration::TypeBlock(value) => (
            value.is_export,
            Some(value.name.name.clone()),
            (false, true),
        ),
        Declaration::Function(value) => (
            value.export != ExportModifier::None,
            value.name.as_ref().map(|name| name.name.clone()),
            (true, false),
        ),
        Declaration::Namespace(value) => (
            value.is_export,
            value.name.parts.last().map(|name| name.name.clone()),
            (true, true),
        ),
        Declaration::Annotation(value) => (
            value.is_export,
            Some(value.name.name.clone()),
            (true, false),
        ),
        Declaration::Macro(value) => (
            value.is_export,
            Some(value.name.name.clone()),
            (true, false),
        ),
        Declaration::DeclareGlobal(_) => (false, None, (false, false)),
    };
    if let (true, Some(name)) = (exported, name) {
        push_export(result, seen, name, flags);
    }
}

fn declaration_flags(index: &ModuleIndex<'_>, name: &str) -> Option<(bool, bool)> {
    index.decls.iter().find_map(|entry| {
        if entry.name != name || !entry.owner.is_none() {
            return None;
        }
        Some(match entry.kind {
            DeclKind::Class(_) | DeclKind::Enum(_) | DeclKind::Namespace(_) => (true, true),
            DeclKind::Interface(_)
            | DeclKind::Effect(_)
            | DeclKind::TypeAlias(_)
            | DeclKind::TypeBlock(_) => (false, true),
            DeclKind::Function(_)
            | DeclKind::Variable { .. }
            | DeclKind::Annotation(_)
            | DeclKind::Macro(_) => (true, false),
            _ => return None,
        })
    })
}

fn push_export(
    result: &mut Vec<ExportedSymbolSummary>,
    seen: &mut HashSet<String>,
    name: String,
    (has_value, has_type): (bool, bool),
) {
    if !seen.insert(name.clone()) || (!has_value && !has_type) {
        return;
    }
    result.push(ExportedSymbolSummary {
        name,
        has_value,
        has_type,
    });
}

fn for_each_binding_ident(pattern: &BindingPattern, visit: &mut impl FnMut(String)) {
    match pattern {
        BindingPattern::Ident { name, .. } => visit(name.name.clone()),
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                for_each_binding_ident(element, visit);
            }
            if let Some(rest) = rest {
                for_each_binding_ident(rest, visit);
            }
        }
    }
}

fn symbols(file: &SourceFile) -> Vec<WorkspaceSymbolSummary> {
    let index = ModuleIndex::build(file);
    index
        .decls
        .iter()
        .filter_map(|entry| symbol_summary(entry))
        .collect()
}

fn symbol_summary(entry: &DeclEntry<'_>) -> Option<WorkspaceSymbolSummary> {
    let kind = match &entry.kind {
        DeclKind::Parameter { .. }
        | DeclKind::PatternBinding { .. }
        | DeclKind::TypeParameter { .. } => return None,
        DeclKind::Variable {
            kind: VariableKind::Const,
            ..
        } => 14,
        DeclKind::Variable { .. } => 13,
        DeclKind::Class(_) => 5,
        DeclKind::Interface(_) | DeclKind::Effect(_) => 11,
        DeclKind::EffectOperation { .. } | DeclKind::ResumeBinding => 6,
        DeclKind::Enum(_) => 10,
        DeclKind::EnumMember { .. } => 22,
        DeclKind::TypeAlias(_) | DeclKind::TypeBlock(_) => 26,
        DeclKind::Function(_) | DeclKind::Annotation(_) | DeclKind::Macro(_) => 12,
        DeclKind::Namespace(_) => 3,
        DeclKind::ClassMember { .. } | DeclKind::InterfaceMember { .. } => 6,
    };
    Some(WorkspaceSymbolSummary {
        name: entry.name.clone(),
        kind,
        full_span: entry.name_span,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn clean_snapshot_skips_metadata_until_invalidated() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tsp-lsp-index-cache-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("mod.tsp");
        std::fs::write(&path, "export function alpha(): Int { return 1 }\n").expect("source");
        let path = path.to_string_lossy().to_string();
        let mut index = WorkspaceIndex::default();
        let paths = vec![path.clone()];
        let excluded = HashSet::new();
        let never_cancelled = || false;

        let _ = index.exports(&paths, &excluded, "", &never_cancelled);
        let first = index.metadata_calls();
        assert_eq!(first, 1);
        let _ = index.exports(&paths, &excluded, "", &never_cancelled);
        assert_eq!(index.metadata_calls(), first);

        std::fs::write(&path, "export function beta(): Int { return 2 }\n")
            .expect("updated source");
        index.invalidate_path(&path);
        let refreshed = index.exports(&paths, &excluded, "beta", &never_cancelled);
        assert_eq!(refreshed.len(), 1);
        assert_eq!(index.metadata_calls(), first + 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn overlay_invalidation_does_not_restat_unopened_files() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tsp-lsp-overlay-index-cache-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("directory");
        let disk = dir.join("disk.tsp");
        let overlay = dir.join("open.tsp");
        std::fs::write(&disk, "export function disk(): Int { return 1 }\n").expect("source");
        let disk = disk.to_string_lossy().to_string();
        let overlay = overlay.to_string_lossy().to_string();
        let mut index = WorkspaceIndex::default();
        let paths = vec![disk.clone()];
        let excluded = HashSet::from([overlay.clone()]);
        let never_cancelled = || false;
        assert_eq!(
            index.exports(&paths, &excluded, "", &never_cancelled).len(),
            1
        );
        let first = index.metadata_calls();
        index.invalidate_overlay_path(&overlay);
        assert_eq!(
            index.exports(&paths, &excluded, "", &never_cancelled).len(),
            1
        );
        assert_eq!(index.metadata_calls(), first);
        std::fs::remove_dir_all(dir).ok();
    }
}
