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
use tsp_diagnostics::SourceId;
use tsp_ir::ExpandedModel;
use tsp_sema::ty::TypeId;
use tsp_sema::{ModuleId, SemanticModel, SymbolKind};
use tsp_syntax::ast::SourceFile;

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::code_action::{self, Slot};
use crate::handlers::members::{self, is_word_byte};
use crate::handlers::{macro_symbols, position_param, uri_param};
use crate::position::{LineIndex, Range};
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

    if let Some(items) = module_specifier_completions(workspace, &path, &text, &line_index, offset)
    {
        return completion_list(items);
    }

    let cache = workspace.index_cache(uri);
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
        return completion_list(annotation_completions(
            model,
            &cache,
            module_id,
            &prefix_lower,
            range,
        ));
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
    let (mut items, mut visible) =
        lexical_completions(model, expanded, &path, module_id, &prefix_lower, range);

    if !prefix.is_empty() {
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

/// Offers standard-library specifiers and relative `.tsp` modules when the
/// cursor sits inside the string literal of `import ... from "..."`.
fn module_specifier_completions(
    workspace: &Workspace,
    path: &str,
    text: &str,
    line_index: &LineIndex,
    offset: u32,
) -> Option<Vec<Value>> {
    let (replace_start, replace_end, prefix) = module_specifier_at(text, offset)?;
    let range = line_index.range(text, replace_start as u32, replace_end as u32);
    let prefix_lower = prefix.to_lowercase();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for &specifier in tsp_sema::stdlib::all_std_specifiers() {
        if matches_prefix(specifier, &prefix_lower) && seen.insert(specifier.to_string()) {
            items.push(with_text_edit(
                json!({
                    "label": specifier,
                    "kind": 9,
                    "detail": "standard library",
                }),
                specifier,
                range,
            ));
        }
    }
    for relative in workspace.relative_module_paths(path) {
        if matches_prefix(&relative, &prefix_lower) && seen.insert(relative.clone()) {
            items.push(with_text_edit(
                json!({
                    "label": relative,
                    "kind": 17,
                    "detail": "relative module",
                }),
                &relative,
                range,
            ));
        }
    }
    Some(items)
}

/// Detects a module specifier string following `from` and returns the string
/// content range plus the typed prefix before the cursor.
fn module_specifier_at(text: &str, offset: u32) -> Option<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let mut open = None;
    let mut index = cursor;
    while index > 0 {
        index -= 1;
        let byte = bytes[index];
        if byte == b'\n' || byte == b'\r' {
            return None;
        }
        if byte != b'"' && byte != b'\'' {
            continue;
        }
        let mut backslashes = 0usize;
        let mut before = index;
        while before > 0 && bytes[before - 1] == b'\\' {
            backslashes += 1;
            before -= 1;
        }
        if backslashes % 2 == 0 {
            open = Some((index, byte));
            break;
        }
    }
    let (open, quote) = open?;

    let before_quote = text.get(..open)?.trim_end();
    let after_from = before_quote.strip_suffix("from")?;
    if after_from.chars().next_back().is_some_and(is_word_char) {
        return None;
    }
    let statement_start = before_quote.rfind(';').map_or(0, |semicolon| semicolon + 1);
    let statement = text.get(statement_start..before_quote.len())?;
    if !contains_word(statement, "import") && !contains_word(statement, "export") {
        return None;
    }

    let mut escaped = false;
    let mut close = cursor;
    while close < bytes.len() {
        let byte = bytes[close];
        if byte == b'\n' || byte == b'\r' {
            break;
        }
        if escaped {
            escaped = false;
            close += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            close += 1;
            continue;
        }
        if byte == quote {
            break;
        }
        close += 1;
    }
    let prefix = text.get(open + 1..cursor)?;
    Some((open + 1, close, prefix))
}

fn contains_word(haystack: &str, word: &str) -> bool {
    haystack.match_indices(word).any(|(start, _)| {
        let before = haystack[..start].chars().next_back();
        let after = haystack[start + word.len()..].chars().next();
        before.is_none_or(|ch| !is_word_char(ch)) && after.is_none_or(|ch| !is_word_char(ch))
    })
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Returns the identifier-prefix start and slice ending at `offset`.
fn word_prefix(text: &str, offset: u32) -> (u32, &str) {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    while start < cursor && !text.is_char_boundary(start) {
        start += 1;
    }
    (start as u32, &text[start..cursor])
}

fn matches_prefix(label: &str, prefix_lower: &str) -> bool {
    prefix_lower.is_empty() || label.to_lowercase().starts_with(prefix_lower)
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
    prefix_lower: &str,
    range: Range,
) -> (Vec<Value>, HashSet<String>) {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for symbol_id in model.visible_symbols_in_module(module) {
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
                if symbol.module != expanded_module.id {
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

/// Inputs for appending auto-import completion items.
struct AutoImportRequest<'a> {
    workspace: &'a mut Workspace,
    uri: &'a str,
    path: &'a str,
    text: &'a str,
    line_index: &'a LineIndex,
    ast: &'a SourceFile,
    prefix_lower: &'a str,
    range: Range,
    visible: &'a mut HashSet<String>,
    items: &'a mut Vec<Value>,
}

fn auto_import_completions(request: AutoImportRequest<'_>) {
    let AutoImportRequest {
        workspace,
        uri,
        path,
        text,
        line_index,
        ast,
        prefix_lower,
        range,
        visible,
        items,
    } = request;
    for (name, candidates) in code_action::stdlib_exports() {
        if visible.contains(name) || !matches_prefix(name, prefix_lower) {
            continue;
        }
        for candidate in candidates {
            let slot = if candidate.value {
                Slot::Value
            } else {
                Slot::Type
            };
            let Some((edit_range, new_text)) = code_action::build_import_edit(
                &ast.items,
                text,
                line_index,
                name,
                candidate.specifier,
                slot,
            ) else {
                continue;
            };
            visible.insert(name.clone());
            items.push(auto_import_item(
                name,
                candidate.specifier,
                candidate.value,
                candidate.ty,
                range,
                edit_range,
                &new_text,
            ));
            break;
        }
    }

    for candidate in code_action::workspace_candidates(workspace, uri, path) {
        if candidate.path == path {
            continue;
        }
        let Some(specifier) = code_action::relative_specifier(path, &candidate.path) else {
            continue;
        };
        for (name, &(has_value, has_ty)) in &candidate.exports {
            if visible.contains(name) || !matches_prefix(name, prefix_lower) {
                continue;
            }
            let slot = if has_value { Slot::Value } else { Slot::Type };
            let Some((edit_range, new_text)) = code_action::build_import_edit(
                &ast.items, text, line_index, name, &specifier, slot,
            ) else {
                continue;
            };
            visible.insert(name.clone());
            items.push(auto_import_item(
                name, &specifier, has_value, has_ty, range, edit_range, &new_text,
            ));
        }
    }
}

fn auto_import_item(
    name: &str,
    specifier: &str,
    has_value: bool,
    has_ty: bool,
    replace_range: Range,
    import_range: Range,
    import_text: &str,
) -> Value {
    let kind = if has_value && !has_ty {
        3
    } else if has_ty && !has_value {
        7
    } else {
        6
    };
    with_text_edit(
        json!({
            "label": name,
            "kind": kind,
            "detail": format!("from \"{specifier}\""),
            "additionalTextEdits": [{
                "range": import_range.to_json(),
                "newText": import_text,
            }],
        }),
        name,
        replace_range,
    )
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
