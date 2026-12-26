//! `textDocument/references` across non-stdlib modules and open documents.
//!
//! Symbol identity is canonicalized to a declaration path plus byte spans so
//! locations remain comparable across separate semantic snapshots. Each
//! scanned module is analyzed with itself as the entry module because the
//! semantic model's `NodeId`-keyed reference maps give priority to the entry.

mod target;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::Span;
use tsp_sema::{LoadedModule, SemanticModel};

use crate::handlers::ast_index::{ModuleIndex, ModuleIndexCache};
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, ResolvedDecl, ResolvedMemberTarget};
use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

use target::{identifier_span_at, resolve_target_group};

/// Canonical identity of a rename or reference target declaration group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetGroup {
    pub(crate) path: String,
    pub(crate) name: String,
    /// Declaration name spans `(start, end)` in `path`, including all
    /// overloads of a function or method.
    pub(crate) spans: Vec<(u32, u32)>,
    pub(crate) is_stdlib: bool,
}

impl TargetGroup {
    pub(crate) fn contains(&self, span: Span) -> bool {
        self.spans
            .iter()
            .any(|&(start, end)| start == span.start && end == span.end)
    }

    fn add(&mut self, span: Span) {
        if !self.contains(span) {
            self.spans.push((span.start, span.end));
        }
    }
}

/// Cursor target details used by `prepareRename` and `rename`.
#[derive(Clone, Debug)]
pub(crate) struct CursorTarget {
    pub(crate) group: TargetGroup,
    pub(crate) cursor_range: Range,
    pub(crate) cursor_name: String,
}

/// One deduplicated reference location in byte and LSP coordinates.
#[derive(Clone, Debug)]
pub(crate) struct RefEntry {
    pub(crate) path: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) range: Range,
}

/// Result of a workspace-wide reference search.
#[derive(Clone, Debug)]
pub(crate) struct ReferenceSearch {
    pub(crate) target: TargetGroup,
    pub(crate) entries: Vec<RefEntry>,
}

/// Handles `textDocument/references`.
pub fn references(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let include_declaration = params
        .pointer("/context/includeDeclaration")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let Some(search) = collect_references(workspace, uri, position, include_declaration) else {
        return Value::Null;
    };
    let mut locations: Vec<(String, Range)> = search
        .entries
        .iter()
        .map(|entry| (workspace.uri_for_path(&entry.path, false), entry.range))
        .collect();
    locations.sort_by(|(uri_a, range_a), (uri_b, range_b)| {
        (
            uri_a.as_str(),
            range_a.start.line,
            range_a.start.character,
            range_a.end.line,
            range_a.end.character,
        )
            .cmp(&(
                uri_b.as_str(),
                range_b.start.line,
                range_b.start.character,
                range_b.end.line,
                range_b.end.character,
            ))
    });
    locations.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);
    let locations: Vec<Value> = locations
        .into_iter()
        .map(|(uri, range)| json!({ "uri": uri, "range": range.to_json() }))
        .collect();
    json!(locations)
}

/// Resolves the renameable target at `position` in `uri`.
pub(crate) fn target_at_cursor(
    workspace: &mut Workspace,
    uri: &str,
    position: Position,
) -> Option<CursorTarget> {
    let text = workspace.text_arc(uri)?;
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);
    let cache = workspace.index_cache(uri);
    let model = workspace.analysis(uri)?;
    let entry_id = model.modules().entry;
    let module = model.modules().module(entry_id);
    let source_id = module.source_id;
    let index = cache.get(source_id, &module.ast);
    let cursor_span = identifier_span_at(model, &index, source_id, offset).or_else(|| {
        macro_symbols::annotation_at(&text, source_id, offset)
            .map(|annotation| annotation.name_span)
    })?;
    let cursor_name = text
        .get(cursor_span.start as usize..cursor_span.end as usize)?
        .to_string();
    let group = resolve_target_group(model, &cache, module, &index, source_id, &text, offset)?;
    Some(CursorTarget {
        group,
        cursor_range: line_index.span_range(&text, cursor_span),
        cursor_name,
    })
}

/// Collects every non-stdlib reference to the target under the cursor.
pub(crate) fn collect_references(
    workspace: &mut Workspace,
    uri: &str,
    position: Position,
    include_declaration: bool,
) -> Option<ReferenceSearch> {
    let target = target_at_cursor(workspace, uri, position)?.group;
    let current_path = workspace.path(uri)?.to_string();
    let mut entries = Vec::new();
    let mut paths: BTreeSet<String> = BTreeSet::new();
    let cache = workspace.index_cache(uri);
    let line_index = workspace.line_index_arc(uri)?;

    {
        let model = workspace.analysis(uri)?;
        let module = model.modules().module(model.modules().entry);
        let index = cache.get(module.source_id, &module.ast);
        ModuleCollector {
            model,
            cache: &cache,
            line_index: &line_index,
            target: &target,
            include_declaration,
        }
        .collect(module, &index, &mut entries);
        for module in model.modules().iter() {
            if !module.is_stdlib && module.path != current_path {
                paths.insert(module.path.clone());
            }
        }
    }

    for open_uri in workspace.open_uris() {
        if open_uri == uri {
            continue;
        }
        let Some(path) = workspace.path(&open_uri).map(str::to_string) else {
            continue;
        };
        if path == current_path || paths_under_stdlib(workspace, &path) {
            continue;
        }
        paths.insert(path);
    }

    for path in workspace.discover_workspace_files(&current_path) {
        if path != current_path && !paths_under_stdlib(workspace, &path) {
            paths.insert(path);
        }
    }

    for path in paths {
        if workspace.is_cancelled() {
            break;
        }
        if workspace.is_desynchronized_path(&path) {
            return None;
        }
        if paths_under_stdlib(workspace, &path) {
            continue;
        }
        if !workspace.is_open_path(&path) {
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            if !source.contains(&target.name) {
                continue;
            }
        }
        let Some(line_index) = workspace.line_index_for_path(&path) else {
            continue;
        };
        let cache = workspace.index_cache_for_path(&path);
        let Some(model) = workspace.analysis_for_path(&path) else {
            continue;
        };
        let module = model.modules().module(model.modules().entry);
        if module.is_stdlib || module.path != path {
            continue;
        }
        let index = cache.get(module.source_id, &module.ast);
        ModuleCollector {
            model,
            cache: &cache,
            line_index: &line_index,
            target: &target,
            include_declaration,
        }
        .collect(module, &index, &mut entries);
    }

    entries.sort_by(|left, right| {
        (left.path.as_str(), left.start, left.end).cmp(&(
            right.path.as_str(),
            right.start,
            right.end,
        ))
    });
    entries.dedup_by(|left, right| {
        left.path == right.path && left.start == right.start && left.end == right.end
    });
    Some(ReferenceSearch { target, entries })
}

/// Collects references to the target under the cursor in its own module only.
///
/// `documentHighlight` does not need workspace-wide analysis, so this skips
/// opening and re-analyzing every discovered module.
pub(crate) fn collect_references_in_file(
    workspace: &mut Workspace,
    uri: &str,
    position: Position,
    include_declaration: bool,
) -> Option<ReferenceSearch> {
    let target = target_at_cursor(workspace, uri, position)?.group;
    let current_path = workspace.path(uri)?.to_string();
    let cache = workspace.index_cache(uri);
    let line_index = workspace.line_index_arc(uri)?;
    let mut entries = Vec::new();
    {
        let model = workspace.analysis(uri)?;
        let module = model.modules().module(model.modules().entry);
        if module.path != current_path {
            return None;
        }
        let index = cache.get(module.source_id, &module.ast);
        ModuleCollector {
            model,
            cache: &cache,
            line_index: &line_index,
            target: &target,
            include_declaration,
        }
        .collect(module, &index, &mut entries);
    }
    entries.sort_by(|left, right| {
        (left.path.as_str(), left.start, left.end).cmp(&(
            right.path.as_str(),
            right.start,
            right.end,
        ))
    });
    entries.dedup_by(|left, right| {
        left.path == right.path && left.start == right.start && left.end == right.end
    });
    Some(ReferenceSearch { target, entries })
}

fn paths_under_stdlib(workspace: &Workspace, path: &str) -> bool {
    workspace
        .stdlib_dir()
        .is_some_and(|dir| Path::new(path).starts_with(dir))
}

fn unquote(source: &str) -> &str {
    source.trim_matches(|ch| ch == '"' || ch == '\'')
}

fn span_text(source: &str, span: Span) -> &str {
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or("")
}

fn symbol_matches(model: &SemanticModel, symbol: tsp_sema::SymbolId, target: &TargetGroup) -> bool {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    module.path == target.path && target.contains(info.decl_span)
}

fn resolved_matches(
    model: &SemanticModel,
    decl: &ResolvedMemberTarget,
    target: &TargetGroup,
) -> bool {
    let Some(source) = model.sources().try_get(decl.source_id) else {
        return false;
    };
    source.path() == target.path && target.contains(decl.name_span)
}

fn resolved_decl_matches(model: &SemanticModel, decl: &ResolvedDecl, target: &TargetGroup) -> bool {
    let Some(source) = model.sources().try_get(decl.source_id) else {
        return false;
    };
    source.path() == target.path && target.contains(decl.name_span)
}

struct ModuleCollector<'a> {
    model: &'a SemanticModel,
    cache: &'a ModuleIndexCache,
    line_index: &'a LineIndex,
    target: &'a TargetGroup,
    include_declaration: bool,
}

impl ModuleCollector<'_> {
    fn collect<'a>(&self, module: &LoadedModule, index: &ModuleIndex<'a>, out: &mut Vec<RefEntry>) {
        let Some(source) = self
            .model
            .sources()
            .try_get(module.source_id)
            .map(|s| s.text())
        else {
            return;
        };
        let model = self.model;
        let cache = self.cache;
        let line_index = self.line_index;
        let target = self.target;
        let include_declaration = self.include_declaration;
        let mut push = |span: Span| {
            if span.is_empty() || span.source != module.source_id {
                return;
            }
            out.push(RefEntry {
                path: module.path.clone(),
                start: span.start,
                end: span.end,
                range: line_index.span_range(source, span),
            });
        };

        if include_declaration && !module.is_stdlib && module.path == target.path {
            for entry in &index.decls {
                if target.contains(entry.name_span) {
                    push(entry.name_span);
                }
            }
        }

        for site in &index.ref_sites {
            if span_text(source, site.span) != target.name {
                continue;
            }
            let symbol = model
                .analysis()
                .value_refs
                .get(&(module.id, site.node))
                .or_else(|| model.analysis().type_refs.get(&(module.id, site.node)))
                .copied();
            if symbol.is_some_and(|symbol| symbol_matches(model, symbol, target)) {
                push(site.span);
            }
        }

        for site in &index.members {
            if site.property.name != target.name {
                continue;
            }
            if let Some(decl) = members::resolve_member_target(
                model,
                cache,
                index,
                module.id,
                site.property.span.start,
            ) {
                if resolved_matches(model, &decl, target) {
                    push(site.property.span);
                }
            }
        }

        for site in &index.imports {
            if site.specifier.name.name != target.name {
                continue;
            }
            if let Some(decl) = members::resolve_import_binding_cached(
                model,
                cache,
                module.id,
                unquote(site.source),
                &site.specifier.name.name,
            ) {
                if resolved_decl_matches(model, &decl, target) {
                    push(site.specifier.name.span);
                }
            }
        }

        for (span, symbol) in &model.analysis().span_refs {
            if span.source != module.source_id || span_text(source, *span) != target.name {
                continue;
            }
            if index.decls.iter().any(|entry| entry.name_span == *span) {
                continue;
            }
            if symbol_matches(model, *symbol, target) {
                push(*span);
            }
        }
    }
}
