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

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::members;
use crate::handlers::semantic_position::{
    is_synthetic_hygiene_name, QueryDocument, SemanticPosition,
};

mod auto_import;
mod path;

use crate::handlers::{macro_symbols, position_param, uri_param};
use crate::position::Range;
use crate::workspace::Workspace;
use auto_import::{auto_import_completions, AutoImportRequest};
use path::{module_specifier_completions, word_prefix};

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

    if let Some(items) = module_specifier_completions(workspace, path, text, lines, offset) {
        return completion_list(items);
    }

    let cancellation = workspace.cancellation_flag();
    let Some(models) = workspace.editor_models(uri) else {
        return completion_list(Vec::new());
    };
    let Some(semantic) = SemanticPosition::new(&document, models) else {
        return completion_list(Vec::new());
    };

    if let Some(prefix) = macro_symbols::annotation_completion_prefix(text, offset) {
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
    if let Some(member) = semantic.member_completion(offset) {
        let Some(member) = member else {
            return completion_list(Vec::new());
        };
        let items = member
            .model
            .members_of_type(member.ty)
            .into_iter()
            .filter(|item| {
                !is_synthetic_hygiene_name(&item.name) && matches_prefix(&item.name, &prefix_lower)
            })
            .map(|item| {
                let kind = match item.kind {
                    MemberKind::Method => 2,
                    MemberKind::Property => 5,
                    MemberKind::EnumMember => 20,
                };
                with_text_edit(
                    json!({
                        "label": item.name,
                        "kind": kind,
                        "detail": members::member_detail(member.model, &item),
                    }),
                    &item.name,
                    range,
                )
            })
            .collect();
        return completion_list(items);
    }

    let (mut items, mut visible) =
        lexical_completions(&semantic, &prefix_lower, range, cancellation.as_ref());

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
    cancellation: Option<&Arc<std::sync::atomic::AtomicBool>>,
) -> (Vec<Value>, HashSet<String>) {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    let model = semantic.raw_model();
    let ordinary = model
        .visible_symbols_in_module(semantic.raw_module.id)
        .into_iter()
        .map(|symbol| (model, symbol));
    let generated = semantic
        .generated_symbols()
        .into_iter()
        .flat_map(|(model, symbols)| symbols.map(move |symbol| (model, symbol)));
    for (model, symbol_id) in ordinary.chain(generated) {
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
