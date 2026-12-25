//! Completion handler: annotation/macro names after `@`, member access after
//! `.`/`?.` (with an optional typed prefix), and lexical scope completion.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::SourceId;
use tsp_ir::ExpandedModel;
use tsp_sema::ty::TypeId;
use tsp_sema::{ModuleId, SemanticModel, SymbolKind};

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::members::{self, is_word_byte};
use crate::handlers::{macro_symbols, position_param, uri_param};
use crate::position::LineIndex;
use crate::workspace::Workspace;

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
    let cache = workspace.index_cache(uri);

    let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
        return completion_list(Vec::new());
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return completion_list(Vec::new());
    };
    let source_id = module.source_id;

    if macro_symbols::annotation_completion_prefix(&text, offset).is_some() {
        return completion_list(annotation_completions(model, &cache, module.id));
    }

    if let Some(expression_offset) = member_access_offset(&text, offset) {
        let Some(ty) = receiver_type(model, module.id, source_id, &text, expression_offset) else {
            return completion_list(Vec::new());
        };
        let items = model
            .members_of_type(ty)
            .into_iter()
            .map(|member| {
                let kind = if member.is_method { 2 } else { 5 };
                json!({
                    "label": member.name,
                    "kind": kind,
                    "detail": model.display_type(member.ty),
                })
            })
            .collect();
        return completion_list(items);
    }

    completion_list(lexical_completions(model, expanded, &path, module.id))
}

/// Resolves the type of the receiver expression before a `.`.
///
/// A simple identifier receiver is resolved through the semantic model or the
/// module scope first so `Console.` and `Console.in|` both find namespace
/// members; complex expressions fall back to the model's expression types.
fn receiver_type(
    model: &SemanticModel,
    module: ModuleId,
    source_id: SourceId,
    text: &str,
    expression_offset: u32,
) -> Option<TypeId> {
    if let Some(ty) = receiver_symbol_type(model, module, source_id, text, expression_offset) {
        return Some(ty);
    }
    model.type_at(source_id, expression_offset)
}

fn receiver_symbol_type(
    model: &SemanticModel,
    module: ModuleId,
    source_id: SourceId,
    text: &str,
    expression_offset: u32,
) -> Option<TypeId> {
    let bytes = text.as_bytes();
    let end = (expression_offset as usize).checked_add(1)?;
    if end > bytes.len() || !is_word_byte(bytes[end - 1]) {
        return None;
    }
    let mut start = end - 1;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start > 0 && bytes[start - 1] == b'.' {
        return None;
    }
    let word = &text[start..end];
    let symbol = model.symbol_at(source_id, start as u32).or_else(|| {
        let scope = model.analysis().module_scopes.get(&module).copied()?;
        model
            .symbols()
            .lookup_value(scope, word)
            .or_else(|| model.symbols().lookup_type(scope, word))
    })?;
    model.type_of_symbol(symbol)
}

fn completion_list(items: Vec<Value>) -> Value {
    json!({
        "isIncomplete": false,
        "items": items,
    })
}

fn annotation_completions(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    module: ModuleId,
) -> Vec<Value> {
    macro_symbols::visible_annotations(model, module)
        .into_iter()
        .map(|symbol_id| {
            let symbol = model.symbols().symbol(symbol_id);
            let mut item = json!({
                "label": symbol.name,
                "kind": completion_kind(symbol.kind),
                "insertText": symbol.name,
            });
            if let Some(target) = members::resolve_symbol_cached(model, cache, symbol_id, None) {
                item["detail"] = json!(target.signature);
            }
            item
        })
        .collect()
}

/// Returns the byte offset of the expression before a trailing `.` or `?.`,
/// allowing a partially typed member prefix after the dot.
fn member_access_offset(text: &str, offset: u32) -> Option<u32> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    while start < cursor && !text.is_char_boundary(start) {
        start += 1;
    }
    let trimmed = text.get(..start)?.trim_end_matches(char::is_whitespace);
    let before_dot = trimmed.strip_suffix('.')?;
    let before_dot = before_dot.trim_end_matches(char::is_whitespace);
    let before_dot = before_dot.strip_suffix('?').unwrap_or(before_dot);
    let (index, _) = before_dot.char_indices().last()?;
    Some(index as u32)
}

fn lexical_completions(
    model: &SemanticModel,
    expanded: Option<&ExpandedModel>,
    path: &str,
    module: ModuleId,
) -> Vec<Value> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for symbol_id in model.visible_symbols_in_module(module) {
        let symbol = model.symbols().symbol(symbol_id);
        if !seen.insert(symbol.name.clone()) {
            continue;
        }
        let mut item = json!({
            "label": symbol.name,
            "kind": completion_kind(symbol.kind),
        });
        if let Some(ty) = model.type_of_symbol(symbol_id) {
            item["detail"] = json!(model.display_type(ty));
        }
        items.push(item);
    }

    if let Some(expanded) = expanded {
        if let Some(expanded_module) = expanded
            .model
            .modules()
            .iter()
            .find(|module| module.path == path)
        {
            for symbol in expanded.model.symbols().iter_symbols() {
                if symbol.module != expanded_module.id || !seen.insert(symbol.name.clone()) {
                    continue;
                }
                let mut item = json!({
                    "label": symbol.name,
                    "kind": completion_kind(symbol.kind),
                });
                if let Some(ty) = expanded.model.type_of_symbol(symbol.id) {
                    item["detail"] = json!(expanded.model.display_type(ty));
                }
                items.push(item);
            }
        }
    }

    for &name in tsp_sema::stdlib::PRELUDE_NAMES {
        if seen.insert(name.to_string()) {
            items.push(json!({
                "label": name,
                "kind": 7,
            }));
        }
    }

    for &keyword in KEYWORDS {
        items.push(json!({
            "label": keyword,
            "kind": 14,
        }));
    }

    items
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
