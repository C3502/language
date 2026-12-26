//! Completion handler: module specifier paths inside `import ... from "..."`,
//! annotation/macro names after `@`, member access after `.`/`?.` (with an
//! optional typed prefix), and lexical scope completion.
//!
//! Every candidate is filtered by the identifier prefix at the cursor
//! (case-insensitive) and carries an explicit `textEdit` replacing that
//! prefix. Lexical completion additionally offers auto-import candidates for
//! exported workspace and standard-library symbols that are not yet visible,
//! attaching the import statement through `additionalTextEdits`.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};
use tsp_ir::ExpandedModel;
use tsp_sema::{ModuleId, SemanticModel, SymbolKind};

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::members;

mod auto_import;
mod member;
mod path;

use crate::handlers::{macro_symbols, position_param, uri_param};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;
use auto_import::{auto_import_completions, AutoImportRequest};
use member::{member_access_offset, receiver_type};
use path::{is_word_char, module_specifier_completions, word_prefix};

const KEYWORDS: &[&str] = &[
    "abstract",
    "annotation",
    "as",
    "async",
    "await",
    "break",
    "catch",
    "class",
    "const",
    "constructor",
    "continue",
    "declare",
    "default",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "global",
    "if",
    "implements",
    "import",
    "in",
    "infer",
    "instanceof",
    "interface",
    "let",
    "macro",
    "match",
    "namespace",
    "never",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "quote",
    "readonly",
    "return",
    "set",
    "static",
    "super",
    "this",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "unknown",
    "using",
    "void",
    "while",
    "yield",
];

/// Handles `textDocument/completion`.
pub fn completion(workspace: &mut Workspace, params: &Value) -> Value {
    if workspace.is_cancelled() {
        return completion_list(Vec::new());
    }
    let Some(uri) = uri_param(params) else {
        return completion_list(Vec::new());
    };
    let Some(position) = position_param(params) else {
        return completion_list(Vec::new());
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return completion_list(Vec::new());
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);

    if let Some(items) = module_specifier_completions(workspace, &path, &text, &line_index, offset)
    {
        return completion_list(items);
    }

    let cache = workspace.index_cache(uri);
    let cancellation = workspace.cancellation_flag();
    let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
        return completion_list(Vec::new());
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return completion_list(Vec::new());
    };
    let source_id = module.source_id;
    let module_id = module.id;
    let ast = Arc::clone(&module.ast);

    if let Some(prefix) = macro_symbols::annotation_completion_prefix(&text, offset) {
        let prefix_start = offset.saturating_sub(prefix.len() as u32);
        let range = line_index.range(&text, prefix_start, offset);
        let prefix_lower = prefix.to_lowercase();
        let items: Vec<Value> =
            annotation_completions(model, &cache, module_id, &prefix_lower, range)
                .into_iter()
                .collect();
        return completion_list(items);
    }

    if let Some(expression_offset) = member_access_offset(&text, offset) {
        let Some(ty) = receiver_type(model, module_id, source_id, &text, expression_offset) else {
            return completion_list(Vec::new());
        };
        let (prefix_start, prefix) = word_prefix(&text, offset);
        let range = line_index.range(&text, prefix_start, offset);
        let prefix_lower = prefix.to_lowercase();
        let items = model
            .members_of_type(ty)
            .into_iter()
            .filter(|member| matches_prefix(&member.name, &prefix_lower))
            .map(|member| {
                let kind = if member.is_method { 2 } else { 5 };
                with_text_edit(
                    json!({
                        "label": member.name,
                        "kind": kind,
                        "detail": model.display_type(member.ty),
                    }),
                    &member.name,
                    range,
                )
            })
            .collect();
        return completion_list(items);
    }

    let (prefix_start, prefix) = word_prefix(&text, offset);
    let prefix_lower = prefix.to_lowercase();
    let range = line_index.range(&text, prefix_start, offset);
    let (mut items, mut visible) = lexical_completions(
        model,
        expanded,
        &path,
        module_id,
        &prefix_lower,
        range,
        cancellation.as_ref(),
    );

    if !prefix.is_empty() {
        if workspace.is_cancelled() {
            return completion_list(Vec::new());
        }
        auto_import_completions(AutoImportRequest {
            workspace,
            uri,
            path: &path,
            text: &text,
            line_index: &line_index,
            ast: &ast,
            prefix_lower: &prefix_lower,
            range,
            visible: &mut visible,
            items: &mut items,
        });
    }
    completion_list(items)
}

fn completion_list(items: Vec<Value>) -> Value {
    json!({
        "isIncomplete": false,
        "items": items,
    })
}

fn matches_prefix(label: &str, prefix_lower: &str) -> bool {
    prefix_lower.is_empty() || label.to_lowercase().starts_with(prefix_lower)
}

/// Names allocated by the macro expander for hygienic locals and import
/// aliases are compiler implementation details. They must never become
/// insertable completion labels; ordinary macro-generated declarations keep
/// their user-visible names and remain available.
pub(super) fn is_synthetic_hygiene_name(name: &str) -> bool {
    name.starts_with("__tsp_hyg_") || name.starts_with("__tsp_macro_ref_")
}

fn with_text_edit(mut item: Value, label: &str, range: Range) -> Value {
    item["textEdit"] = json!({
        "range": range.to_json(),
        "newText": label,
    });
    item
}

fn annotation_completions(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    module: ModuleId,
    prefix_lower: &str,
    range: Range,
) -> Vec<Value> {
    macro_symbols::visible_annotations(model, module)
        .into_iter()
        .filter_map(|symbol_id| {
            let symbol = model.symbols().symbol(symbol_id);
            if !matches_prefix(&symbol.name, prefix_lower) {
                return None;
            }
            let mut item = json!({
                "label": symbol.name,
                "kind": completion_kind(symbol.kind),
            });
            if let Some(target) = members::resolve_symbol_cached(model, cache, symbol_id, None) {
                item["detail"] = json!(target.signature);
            }
            Some(with_text_edit(item, &symbol.name, range))
        })
        .collect()
}

fn lexical_completions(
    model: &SemanticModel,
    expanded: Option<&ExpandedModel>,
    path: &str,
    module: ModuleId,
    prefix_lower: &str,
    range: Range,
    cancellation: Option<&Arc<std::sync::atomic::AtomicBool>>,
) -> (Vec<Value>, HashSet<String>) {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for symbol_id in model.visible_symbols_in_module(module) {
        if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return (Vec::new(), HashSet::new());
        }
        let symbol = model.symbols().symbol(symbol_id);
        if !seen.insert(symbol.name.clone()) || !matches_prefix(&symbol.name, prefix_lower) {
            continue;
        }
        let mut item = json!({
            "label": symbol.name,
            "kind": completion_kind(symbol.kind),
        });
        if let Some(ty) = model.type_of_symbol(symbol_id) {
            item["detail"] = json!(model.display_type(ty));
        }
        items.push(with_text_edit(item, &symbol.name, range));
    }

    if let Some(expanded) = expanded {
        if let Some(expanded_module) = expanded
            .model
            .modules()
            .iter()
            .find(|module| module.path == path)
        {
            for symbol in expanded.model.symbols().iter_symbols() {
                if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                {
                    return (Vec::new(), HashSet::new());
                }
                if symbol.module != expanded_module.id {
                    continue;
                }
                if is_synthetic_hygiene_name(&symbol.name) {
                    continue;
                }
                if !seen.insert(symbol.name.clone()) || !matches_prefix(&symbol.name, prefix_lower)
                {
                    continue;
                }
                let mut item = json!({
                    "label": symbol.name,
                    "kind": completion_kind(symbol.kind),
                });
                if let Some(ty) = expanded.model.type_of_symbol(symbol.id) {
                    item["detail"] = json!(expanded.model.display_type(ty));
                }
                items.push(with_text_edit(item, &symbol.name, range));
            }
        }
    }

    for &name in tsp_sema::stdlib::PRELUDE_NAMES {
        if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return (Vec::new(), HashSet::new());
        }
        if !seen.insert(name.to_string()) {
            continue;
        }
        if matches_prefix(name, prefix_lower) {
            items.push(with_text_edit(
                json!({
                    "label": name,
                    "kind": 7,
                }),
                name,
                range,
            ));
        }
    }

    for &keyword in KEYWORDS {
        if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return (Vec::new(), HashSet::new());
        }
        if matches_prefix(keyword, prefix_lower) {
            items.push(with_text_edit(
                json!({
                    "label": keyword,
                    "kind": 14,
                }),
                keyword,
                range,
            ));
        }
    }

    (items, seen)
}

fn completion_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Class => 7,
        SymbolKind::Interface => 8,
        SymbolKind::Enum => 13,
        SymbolKind::EnumMember => 20,
        SymbolKind::Function => 3,
        SymbolKind::Namespace => 9,
        SymbolKind::TypeAlias | SymbolKind::TypeBlock | SymbolKind::TypeParameter => 25,
        SymbolKind::Variable(_) | SymbolKind::Parameter => 6,
        SymbolKind::Annotation | SymbolKind::Macro => 3,
    }
}
