//! `workspace/symbol` search across open documents and workspace files.
//!
//! Open documents reuse the workspace's cached semantic models. Unopened
//! `.tsp` files discovered under the workspace roots are analyzed on demand
//! with the bounded disk walk that also backs cross-file references. Matches
//! are case-insensitive substring comparisons on declared symbol names.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};
use tsp_diagnostics::SourceId;
use tsp_sema::{SemanticModel, SymbolKind};
use tsp_syntax::ast::VariableKind;

use crate::handlers::ast_index::{DeclKind, ModuleIndexCache};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// Maximum number of symbols returned for one query.
const MAX_RESULTS: usize = 512;

struct SymbolEntry {
    name: String,
    kind: u32,
    path: String,
    is_stdlib: bool,
    range: Range,
}

/// Handles `workspace/symbol`.
pub fn workspace_symbol(workspace: &mut Workspace, params: &Value) -> Value {
    if workspace.is_cancelled() {
        return json!([]);
    }
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let cancellation = workspace.cancellation_flag();
    let open_uris = workspace.open_uris();
    let mut open_paths: HashSet<String> = HashSet::new();
    for uri in &open_uris {
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return json!([]);
        }
        if let Some(path) = workspace.path(uri) {
            open_paths.insert(path.to_string());
        }
    }

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for uri in &open_uris {
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return json!([]);
        }
        if let Some(model) = workspace.analysis(uri) {
            collect_model_symbols(
                model,
                &query,
                &mut entries,
                &mut seen,
                cancellation.as_ref(),
            );
        }
    }

    let fallback_path = open_paths.iter().next().cloned().unwrap_or_default();
    let mut lightweight_line_indexes: HashMap<String, (String, LineIndex)> = HashMap::new();
    for (path, symbol) in workspace.workspace_symbol_summaries(&fallback_path, &query) {
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return json!([]);
        }
        let key = (path.clone(), symbol.full_span.start, symbol.full_span.end);
        if !seen.insert(key) {
            continue;
        }
        let (source, line_index) =
            lightweight_line_indexes
                .entry(path.clone())
                .or_insert_with(|| {
                    let source = std::fs::read_to_string(&path).unwrap_or_default();
                    let index = LineIndex::new(&source);
                    (source, index)
                });
        entries.push(SymbolEntry {
            name: symbol.name,
            kind: symbol.kind,
            path,
            is_stdlib: false,
            range: line_index.span_range(source, symbol.full_span),
        });
    }

    entries.sort_by(|left, right| {
        (
            left.name.as_str(),
            left.path.as_str(),
            left.range.start.line,
        )
            .cmp(&(
                right.name.as_str(),
                right.path.as_str(),
                right.range.start.line,
            ))
    });
    entries.truncate(MAX_RESULTS);
    let symbols: Vec<Value> = entries
        .into_iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "kind": entry.kind,
                "location": {
                    "uri": workspace.uri_for_path(&entry.path, entry.is_stdlib),
                    "range": entry.range.to_json(),
                },
            })
        })
        .collect();
    Value::Array(symbols)
}

fn collect_model_symbols(
    model: &SemanticModel,
    query_lower: &str,
    out: &mut Vec<SymbolEntry>,
    seen: &mut HashSet<(String, u32, u32)>,
    cancellation: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
) {
    let mut line_indexes: HashMap<SourceId, LineIndex> = HashMap::new();
    let indexes = ModuleIndexCache::new();
    for info in model.symbols().iter_symbols() {
        if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return;
        }
        if info.decl_span.is_empty() {
            continue;
        }
        if !query_lower.is_empty() && !info.name.to_lowercase().contains(query_lower) {
            continue;
        }
        let module = model.modules().module(info.module);
        if module.is_stdlib {
            continue;
        }
        let Some(source) = model.sources().try_get(module.source_id) else {
            continue;
        };
        let text = source.text();
        let index = indexes.get(module.source_id, &module.ast);
        if !include_symbol(info, &index) {
            continue;
        }
        let key = (
            module.path.clone(),
            info.decl_span.start,
            info.decl_span.end,
        );
        if !seen.insert(key) {
            continue;
        }
        let line_index = line_indexes
            .entry(module.source_id)
            .or_insert_with(|| LineIndex::new(text));
        let range = line_index.span_range(text, info.decl_span);
        out.push(SymbolEntry {
            name: info.name.clone(),
            kind: semantic_kind(info.kind),
            path: module.path.clone(),
            is_stdlib: module.is_stdlib,
            range,
        });
    }
}

fn include_symbol(
    info: &tsp_sema::Symbol,
    index: &crate::handlers::ast_index::ModuleIndex<'_>,
) -> bool {
    match info.kind {
        SymbolKind::Parameter | SymbolKind::TypeParameter => false,
        SymbolKind::Variable(_) => {
            if info.is_exported {
                return true;
            }
            index.decl_by_span(info.decl_span).is_some_and(|entry| {
                matches!(
                    entry.kind,
                    DeclKind::Variable {
                        is_top_level: true,
                        ..
                    }
                )
            })
        }
        _ => true,
    }
}

fn semantic_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Class => 5,
        SymbolKind::Interface => 11,
        SymbolKind::Effect => 11,
        SymbolKind::Enum => 10,
        SymbolKind::EnumMember => 22,
        SymbolKind::TypeAlias | SymbolKind::TypeBlock | SymbolKind::TypeParameter => 26,
        SymbolKind::Function => 12,
        SymbolKind::Namespace => 3,
        SymbolKind::Variable(VariableKind::Const) => 14,
        SymbolKind::Variable(_) | SymbolKind::Parameter => 13,
        SymbolKind::Annotation | SymbolKind::Macro => 12,
    }
}
