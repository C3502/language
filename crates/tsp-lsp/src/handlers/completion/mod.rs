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
use tsp_sema::{MemberKind, ModuleId, SemanticModel, SymbolKind};

use crate::handlers::ast_index::{span_contains, ModuleIndexCache};
use crate::handlers::members;
use crate::handlers::semantic_position::{
    is_synthetic_hygiene_name, QueryDocument, SemanticPosition,
};

mod auto_import;
mod context;
mod path;

use crate::handlers::{macro_symbols, position_param, uri_param};
use crate::position::Range;
use crate::workspace::Workspace;
use auto_import::{auto_import_completions, AutoImportMode, AutoImportRequest};
use context::CompletionContext;
use path::{module_specifier_completions, word_prefix};

const TOP_LEVEL_KEYWORDS: &[&str] = &[
    "abstract",
    "annotation",
    "async",
    "await",
    "class",
    "const",
    "declare",
    "do",
    "enum",
    "export",
    "false",
    "for",
    "function",
    "if",
    "import",
    "interface",
    "let",
    "macro",
    "match",
    "namespace",
    "new",
    "null",
    "quote",
    "super",
    "this",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "using",
    "while",
    "yield",
];

const BLOCK_KEYWORDS: &[&str] = &[
    "async",
    "await",
    "break",
    "class",
    "const",
    "continue",
    "do",
    "enum",
    "false",
    "for",
    "function",
    "if",
    "interface",
    "let",
    "match",
    "new",
    "null",
    "quote",
    "return",
    "super",
    "this",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "using",
    "while",
    "yield",
];

const CLASS_MEMBER_KEYWORDS: &[&str] = &[
    "abstract",
    "async",
    "constructor",
    "get",
    "private",
    "protected",
    "public",
    "readonly",
    "set",
    "static",
];

const INTERFACE_MEMBER_KEYWORDS: &[&str] = &["get", "readonly", "set"];

const EXPRESSION_KEYWORDS: &[&str] = &[
    "async",
    "await",
    "false",
    "function",
    "match",
    "new",
    "null",
    "quote",
    "super",
    "this",
    "true",
    "typeof",
    "undefined",
    "yield",
];

const SORT_TYPE_PARAMETER: u8 = 0;
const SORT_MODULE_LOCAL: u8 = 1;
const SORT_MODULE_STDLIB: u8 = 2;
const SORT_KEYWORD: u8 = 3;
const SORT_AUTO_IMPORT_WORKSPACE: u8 = 4;
const SORT_AUTO_IMPORT_STDLIB: u8 = 5;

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
    let Some(document) = QueryDocument::open(workspace, uri) else {
        return completion_list(Vec::new());
    };
    let QueryDocument {
        path,
        text,
        lines,
        cache,
    } = &document;
    let offset = document.offset(position);

    let completion_context = context::classify(text, offset);
    match completion_context {
        CompletionContext::Suppressed => return completion_list(Vec::new()),
        CompletionContext::ModuleSpecifier => {
            if let Some(items) = module_specifier_completions(workspace, path, text, lines, offset)
            {
                return completion_list(items);
            }
        }
        _ => {}
    }

    let cancellation = workspace.cancellation_flag();
    let Some(models) = workspace.editor_models(uri) else {
        return completion_list(Vec::new());
    };
    let Some(semantic) = SemanticPosition::new(&document, models) else {
        return completion_list(Vec::new());
    };
    if completion_context == CompletionContext::Annotation {
        let Some(prefix) = macro_symbols::annotation_completion_prefix(text, offset) else {
            return completion_list(Vec::new());
        };
        let prefix_start = offset.saturating_sub(prefix.len() as u32);
        let range = document.range(prefix_start..offset);
        let prefix_lower = prefix.to_lowercase();
        let items = annotation_completions(
            semantic.raw_model(),
            cache,
            semantic.raw_module.id,
            &prefix_lower,
            range,
        );
        return completion_list(items);
    }

    let (prefix_start, prefix) = word_prefix(text, offset);
    let prefix_lower = prefix.to_lowercase();
    let range = document.range(prefix_start..offset);
    if completion_context == CompletionContext::QualifiedTypeName {
        let items = qualified_completions(&semantic, text, offset, &prefix_lower, range, true)
            .unwrap_or_default();
        return completion_list(items);
    }
    if completion_context == CompletionContext::ImportExportSpecifiers {
        let items = import_export_completions(
            semantic.raw_model(),
            semantic.raw_module.id,
            text,
            offset,
            &prefix_lower,
            range,
        )
        .unwrap_or_default();
        return completion_list(items);
    }
    if completion_context == CompletionContext::MemberAccess {
        if let Some(Some(member)) = semantic.member_completion(offset) {
            let items = member
                .model
                .members_of_type(member.ty)
                .into_iter()
                .filter(|item| {
                    !is_synthetic_hygiene_name(&item.name)
                        && matches_prefix(&item.name, &prefix_lower)
                })
                .map(|item| member_completion_item(member.model, cache, &item, range))
                .collect();
            return completion_list(items);
        }
        let items = qualified_completions(&semantic, text, offset, &prefix_lower, range, false)
            .unwrap_or_default();
        return completion_list(items);
    }
    if completion_context == CompletionContext::BareTypePosition {
        let (mut items, mut visible) = type_completions(&semantic, offset, &prefix_lower, range);
        if !prefix.is_empty() {
            let ast = Arc::clone(&semantic.raw_module.ast);
            if workspace.is_cancelled() {
                return completion_list(Vec::new());
            }
            auto_import_completions(AutoImportRequest {
                workspace,
                uri,
                path,
                text,
                line_index: lines,
                ast: &ast,
                prefix_lower: &prefix_lower,
                range,
                mode: AutoImportMode::Types,
                visible: &mut visible,
                items: &mut items,
            });
        }
        return completion_list(items);
    }
    if completion_context == CompletionContext::AnnotationArgument {
        let (mut items, mut visible) = lexical_completions(
            &semantic,
            &prefix_lower,
            range,
            completion_context,
            cancellation.as_ref(),
        );
        let (type_items, _) = type_completions(&semantic, offset, &prefix_lower, range);
        for item in type_items {
            let Some(label) = item["label"].as_str() else {
                continue;
            };
            if visible.insert(label.to_string()) {
                items.push(item);
            }
        }
        if !prefix.is_empty() {
            let ast = Arc::clone(&semantic.raw_module.ast);
            if workspace.is_cancelled() {
                return completion_list(Vec::new());
            }
            auto_import_completions(AutoImportRequest {
                workspace,
                uri,
                path,
                text,
                line_index: lines,
                ast: &ast,
                prefix_lower: &prefix_lower,
                range,
                mode: AutoImportMode::Both,
                visible: &mut visible,
                items: &mut items,
            });
        }
        return completion_list(items);
    }
    let (mut items, mut visible) = lexical_completions(
        &semantic,
        &prefix_lower,
        range,
        completion_context,
        cancellation.as_ref(),
    );

    if !prefix.is_empty()
        && matches!(
            completion_context,
            CompletionContext::Expression
                | CompletionContext::TopLevelStatement
                | CompletionContext::BlockStatement
        )
    {
        let ast = Arc::clone(&semantic.raw_module.ast);
        if workspace.is_cancelled() {
            return completion_list(Vec::new());
        }
        auto_import_completions(AutoImportRequest {
            workspace,
            uri,
            path,
            text,
            line_index: lines,
            ast: &ast,
            prefix_lower: &prefix_lower,
            range,
            mode: AutoImportMode::Values,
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

fn with_text_edit(mut item: Value, label: &str, range: Range) -> Value {
    item["textEdit"] = json!({
        "range": range.to_json(),
        "newText": label,
    });
    item
}

pub(super) fn with_sort_text(mut item: Value, tier: u8, label: &str) -> Value {
    item["sortText"] = json!(format!("{tier}_{label}"));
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
    semantic: &SemanticPosition<'_>,
    prefix_lower: &str,
    range: Range,
    completion_context: CompletionContext,
    cancellation: Option<&Arc<std::sync::atomic::AtomicBool>>,
) -> (Vec<Value>, HashSet<String>) {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    let include_values = matches!(
        completion_context,
        CompletionContext::Expression
            | CompletionContext::TopLevelStatement
            | CompletionContext::BlockStatement
            | CompletionContext::AnnotationArgument
    );
    if include_values {
        let (active_model, active_module) = semantic.active_model_and_module();
        let ordinary = active_model
            .visible_symbols_in_module(active_module)
            .into_iter()
            .map(|symbol| (active_model, symbol));
        let generated = semantic
            .generated_symbols()
            .into_iter()
            .flat_map(|(model, symbols)| symbols.map(move |symbol| (model, symbol)));
        for (model, symbol_id) in ordinary.chain(generated) {
            if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
                return (Vec::new(), HashSet::new());
            }
            let symbol = model.symbols().symbol(symbol_id);
            if semantic.is_synthetic_generated(model, symbol_id)
                || !is_value_symbol(symbol.kind)
                || !seen.insert(symbol.name.clone())
                || !matches_prefix(&symbol.name, prefix_lower)
            {
                continue;
            }
            let mut item = json!({
                "label": symbol.name,
                "kind": completion_kind(symbol.kind),
            });
            if symbol.kind == SymbolKind::Function {
                if let Some(target) =
                    members::resolve_symbol_cached(model, &semantic.document.cache, symbol_id, None)
                {
                    item["detail"] = json!(target.signature);
                }
            } else if let Some(ty) = model.type_of_symbol(symbol_id) {
                item["detail"] = json!(model.display_type(ty));
            }
            let tier = if model.modules().module(symbol.module).is_stdlib {
                SORT_MODULE_STDLIB
            } else {
                SORT_MODULE_LOCAL
            };
            items.push(with_sort_text(
                with_text_edit(item, &symbol.name, range),
                tier,
                &symbol.name,
            ));
        }

        for &name in tsp_sema::stdlib::PRELUDE_NAMES {
            if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
                return (Vec::new(), HashSet::new());
            }
            if !seen.insert(name.to_string()) {
                continue;
            }
            if matches_prefix(name, prefix_lower) {
                items.push(with_sort_text(
                    with_text_edit(json!({ "label": name, "kind": 7 }), name, range),
                    SORT_MODULE_STDLIB,
                    name,
                ));
            }
        }
    }

    let keywords = match completion_context {
        CompletionContext::Expression => EXPRESSION_KEYWORDS,
        CompletionContext::TopLevelStatement => TOP_LEVEL_KEYWORDS,
        CompletionContext::BlockStatement => BLOCK_KEYWORDS,
        CompletionContext::ClassMember => CLASS_MEMBER_KEYWORDS,
        CompletionContext::InterfaceMember => INTERFACE_MEMBER_KEYWORDS,
        _ => &[],
    };
    for &keyword in keywords {
        if cancellation.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return (Vec::new(), HashSet::new());
        }
        if matches_prefix(keyword, prefix_lower) {
            items.push(with_sort_text(
                with_text_edit(
                    json!({
                        "label": keyword,
                        "kind": 14,
                    }),
                    keyword,
                    range,
                ),
                SORT_KEYWORD,
                keyword,
            ));
        }
    }

    (items, seen)
}

fn is_value_symbol(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Variable(_)
            | SymbolKind::Parameter
            | SymbolKind::Function
            | SymbolKind::Class
            | SymbolKind::Enum
            | SymbolKind::EnumMember
            | SymbolKind::Namespace
    )
}

fn completion_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Class => 7,
        SymbolKind::Interface => 8,
        SymbolKind::Effect => 8,
        SymbolKind::Enum => 13,
        SymbolKind::EnumMember => 20,
        SymbolKind::Function => 3,
        SymbolKind::Namespace => 9,
        SymbolKind::TypeAlias | SymbolKind::TypeBlock | SymbolKind::TypeParameter => 25,
        SymbolKind::Variable(_) | SymbolKind::Parameter => 6,
        SymbolKind::Annotation | SymbolKind::Macro => 3,
    }
}

/// Maps a member descriptor onto an LSP `CompletionItemKind`.
///
/// Class and interface instance members keep the familiar method/field icons,
/// while namespace and module members use the icon of their declaration
/// symbol (class, interface, namespace, enum, function, variable, ...).
fn member_completion_kind(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
) -> u32 {
    if members::is_nominal_member_symbol(model, cache, item.symbol) {
        return match item.kind {
            MemberKind::Method => 2,
            MemberKind::Property => 5,
            MemberKind::EnumMember => 20,
        };
    }
    match model.symbols().symbol(item.symbol).kind {
        SymbolKind::Class => 7,
        SymbolKind::Interface => 8,
        SymbolKind::Effect => 8,
        SymbolKind::Namespace => 9,
        SymbolKind::Enum => 13,
        SymbolKind::EnumMember => 20,
        SymbolKind::Function => 3,
        SymbolKind::Variable(_) | SymbolKind::Parameter => 5,
        SymbolKind::TypeAlias | SymbolKind::TypeBlock | SymbolKind::TypeParameter => 25,
        SymbolKind::Annotation | SymbolKind::Macro => 3,
    }
}

fn member_completion_item(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
    range: Range,
) -> Value {
    let (detail, documentation) = members::member_completion_fields(model, cache, item);
    let mut value = json!({
        "label": item.name,
        "kind": member_completion_kind(model, cache, item),
        "detail": detail,
    });
    if let Some(documentation) = documentation {
        value["documentation"] = json!({
            "kind": "markdown",
            "value": documentation,
        });
    }
    with_text_edit(value, &item.name, range)
}

fn qualified_completions(
    semantic: &SemanticPosition<'_>,
    text: &str,
    offset: u32,
    prefix_lower: &str,
    range: Range,
    type_only: bool,
) -> Option<Vec<Value>> {
    let model = semantic.raw_model();
    let module = semantic.raw_module.id;
    let cache = &semantic.document.cache;
    let (prefix_start, _) = word_prefix(text, offset);
    let mut end = prefix_start as usize;
    let bytes = text.as_bytes();
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    if bytes.get(end.wrapping_sub(1)) == Some(&b'?') {
        end -= 1;
    }
    if bytes.get(end.wrapping_sub(1)) != Some(&b'.') {
        return None;
    }
    end -= 1;
    let mut parts = Vec::new();
    loop {
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        let finish = end;
        while end > 0 && (bytes[end - 1].is_ascii_alphanumeric() || bytes[end - 1] == b'_') {
            end -= 1;
        }
        if finish == end {
            break;
        }
        parts.push(text.get(end..finish)?.to_string());
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        if bytes.get(end.wrapping_sub(1)) != Some(&b'.') {
            break;
        }
        end -= 1;
    }
    parts.reverse();
    if parts.is_empty() {
        let before = &text[..prefix_start as usize];
        let scrutinee = before
            .rsplit_once("match (")
            .and_then(|(_, tail)| tail.split(')').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())?;
        parts = scrutinee.split('.').map(str::to_owned).collect();
        if parts.len() > 1 {
            parts.pop();
        }
    }
    let first = parts.first()?;
    let mut owners: Vec<_> = if first == "this" || first == "super" {
        let before = &text[..prefix_start as usize];
        let name = if *first == "this" {
            before
                .rsplit_once("class ")
                .and_then(|(_, tail)| tail.split_whitespace().next())
        } else {
            before
                .rsplit_once("extends ")
                .and_then(|(_, tail)| tail.split_whitespace().next())
        };
        name.into_iter()
            .flat_map(|name| {
                model
                    .visible_symbols_in_module(module)
                    .into_iter()
                    .filter(move |id| model.symbols().symbol(*id).name == name)
            })
            .collect()
    } else {
        model
            .visible_symbols_in_module(module)
            .into_iter()
            .filter(|id| model.symbols().symbol(*id).name == *first)
            .collect()
    };
    owners.sort_unstable();
    owners.dedup();
    for part in &parts[1..] {
        owners = owners
            .into_iter()
            .filter_map(|owner| model.symbols().lookup_member_in_namespace(owner, part))
            .collect();
    }
    if owners.is_empty() {
        return None;
    }

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for owner in owners {
        let symbol = model.symbols().symbol(owner);
        if let Some(scope_id) = symbol.namespace_scope {
            let scope = model.symbols().scope(scope_id);
            for member in scope
                .value_bindings
                .values()
                .chain(scope.type_bindings.values())
                .copied()
            {
                push_symbol_completion(
                    model,
                    member,
                    prefix_lower,
                    range,
                    type_only,
                    &mut seen,
                    &mut items,
                );
            }
        }
        if !type_only {
            if let Some(ty) = model.type_of_symbol(owner) {
                for member in model.members_of_type(ty) {
                    if seen.insert(member.name.clone())
                        && matches_prefix(&member.name, prefix_lower)
                    {
                        items.push(member_completion_item(model, cache, &member, range));
                    }
                }
            }
        }
    }
    Some(items)
}

fn push_symbol_completion(
    model: &SemanticModel,
    id: tsp_sema::SymbolId,
    prefix_lower: &str,
    range: Range,
    type_only: bool,
    seen: &mut HashSet<String>,
    items: &mut Vec<Value>,
) {
    let symbol = model.symbols().symbol(id);
    let usable_type = matches!(
        symbol.kind,
        SymbolKind::Class
            | SymbolKind::Interface
            | SymbolKind::Effect
            | SymbolKind::Enum
            | SymbolKind::TypeAlias
            | SymbolKind::TypeBlock
            | SymbolKind::TypeParameter
            | SymbolKind::Namespace
    );
    if type_only && !usable_type {
        return;
    }
    if !seen.insert(symbol.name.clone()) || !matches_prefix(&symbol.name, prefix_lower) {
        return;
    }
    let mut item = json!({
        "label": symbol.name,
        "kind": completion_kind(symbol.kind),
    });
    if let Some(ty) = model.type_of_symbol(id) {
        item["detail"] = json!(model.display_type(ty));
    }
    let tier = if model.modules().module(symbol.module).is_stdlib {
        SORT_MODULE_STDLIB
    } else {
        SORT_MODULE_LOCAL
    };
    items.push(with_sort_text(
        with_text_edit(item, &symbol.name, range),
        tier,
        &symbol.name,
    ));
}

fn type_completions(
    semantic: &SemanticPosition<'_>,
    offset: u32,
    prefix_lower: &str,
    range: Range,
) -> (Vec<Value>, HashSet<String>) {
    let (model, module_id) = semantic.active_model_and_module();
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let document_end = semantic.document.text.len() as u32;
    for scope in &semantic.raw_index.type_parameter_scopes {
        let at_document_end = offset == scope.span.end && offset == document_end;
        if scope.span.source != semantic.raw_module.source_id
            || !(span_contains(scope.span, offset) || at_document_end)
        {
            continue;
        }
        for param in scope.params {
            if param.name.span.start > offset {
                continue;
            }
            let name = &param.name.name;
            if seen.insert(name.clone()) && matches_prefix(name, prefix_lower) {
                items.push(with_sort_text(
                    with_text_edit(
                        json!({
                            "label": name,
                            "kind": 25,
                            "detail": "type parameter",
                        }),
                        name,
                        range,
                    ),
                    SORT_TYPE_PARAMETER,
                    name,
                ));
            }
        }
    }
    for id in model.visible_symbols_in_module(module_id) {
        if semantic.is_synthetic_generated(model, id) {
            continue;
        }
        push_symbol_completion(model, id, prefix_lower, range, true, &mut seen, &mut items);
    }
    for name in [
        "void",
        "never",
        "unknown",
        "null",
        "undefined",
        "readonly",
        "typeof",
        "keyof",
        "this",
    ] {
        if seen.insert(name.to_string()) && matches_prefix(name, prefix_lower) {
            items.push(with_sort_text(
                with_text_edit(json!({ "label": name, "kind": 14 }), name, range),
                SORT_KEYWORD,
                name,
            ));
        }
    }
    (items, seen)
}

fn import_export_completions(
    model: &SemanticModel,
    module: ModuleId,
    text: &str,
    offset: u32,
    prefix_lower: &str,
    range: Range,
) -> Option<Vec<Value>> {
    let before = &text[..offset as usize];
    let statement_start = before.rfind(';').map_or(0, |i| i + 1);
    let statement_end = text[statement_start..]
        .find(';')
        .map_or(text.len(), |i| statement_start + i);
    let statement = &text[statement_start..statement_end];
    let from = statement.find("from")?;
    let rest = &statement[from + 4..];
    let quote = rest.find(['"', '\''])?;
    let quote_char = rest.as_bytes()[quote] as char;
    let end = rest[quote + 1..]
        .find(quote_char)
        .map(|i| quote + 1 + i)
        .unwrap_or(rest.len());
    let specifier = &rest[quote + 1..end];
    let target = model.modules().resolve_specifier(module, specifier)?;
    let exports = model.symbols().module_exports(target)?;
    let mut items = Vec::new();
    for (name, export) in &exports.named {
        if !matches_prefix(name, prefix_lower) {
            continue;
        }
        let kind = export
            .ty
            .map(|id| completion_kind(model.symbols().symbol(id).kind))
            .or_else(|| {
                export
                    .value
                    .map(|id| completion_kind(model.symbols().symbol(id).kind))
            })
            .unwrap_or(6);
        items.push(with_text_edit(
            json!({ "label": name, "kind": kind }),
            name,
            range,
        ));
    }
    Some(items)
}
