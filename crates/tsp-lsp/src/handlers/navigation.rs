//! Hover and go-to-definition handlers backed by [`SemanticModel`].

use serde_json::{json, Value};
use tsp_diagnostics::SourceId;
use tsp_sema::{SemanticModel, SymbolKind};

use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// Handles `textDocument/hover`.
pub fn hover(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Value::Null;
    };
    let text = workspace.text(uri).unwrap_or_default().to_string();
    let index = LineIndex::new(&text);
    let offset = index.offset(&text, position);

    let markdown = {
        let Some(model) = workspace.analysis(uri) else {
            return Value::Null;
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return Value::Null;
        };
        hover_markdown(model, module.source_id, offset)
    };
    let Some(markdown) = markdown else {
        return Value::Null;
    };

    json!({
        "contents": {
            "kind": "markdown",
            "value": markdown,
        },
        "range": word_range(&text, offset).to_json(),
    })
}

/// Handles `textDocument/definition`.
pub fn definition(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Value::Null;
    };
    let text = workspace.text(uri).unwrap_or_default().to_string();
    let index = LineIndex::new(&text);
    let offset = index.offset(&text, position);

    let (target_path, is_stdlib, range) = {
        let Some(model) = workspace.analysis(uri) else {
            return Value::Null;
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return Value::Null;
        };
        let Some(symbol) = model.symbol_at(module.source_id, offset) else {
            return Value::Null;
        };
        let span = model.definition_span(symbol);
        let Some(source) = model.sources().try_get(span.source) else {
            return Value::Null;
        };
        let is_stdlib = model
            .modules()
            .iter()
            .any(|module| module.source_id == span.source && module.is_stdlib);
        let source_index = LineIndex::new(source.text());
        let range = source_index.span_range(source.text(), span);
        (source.path().to_string(), is_stdlib, range)
    };

    let target_uri = workspace.uri_for_path(&target_path, is_stdlib);
    json!({
        "uri": target_uri,
        "range": range.to_json(),
    })
}

fn hover_markdown(model: &SemanticModel, source_id: SourceId, offset: u32) -> Option<String> {
    if let Some(symbol_id) = model.symbol_at(source_id, offset) {
        let symbol = model.symbols().symbol(symbol_id);
        let mut signature = format!("({}) {}", symbol_label(symbol.kind), symbol.name);
        if needs_type_annotation(symbol.kind) {
            if let Some(ty) = model.type_of_symbol(symbol_id) {
                signature.push_str(": ");
                signature.push_str(&model.display_type(ty));
            }
        }
        return Some(format!("```tsp\n{signature}\n```"));
    }
    let ty = model.type_at(source_id, offset)?;
    Some(format!("```tsp\n{}\n```", model.display_type(ty)))
}

fn needs_type_annotation(kind: SymbolKind) -> bool {
    !matches!(
        kind,
        SymbolKind::Class
            | SymbolKind::Interface
            | SymbolKind::Enum
            | SymbolKind::Namespace
            | SymbolKind::TypeAlias
            | SymbolKind::TypeBlock
            | SymbolKind::Annotation
            | SymbolKind::Macro
    )
}

fn symbol_label(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Class => "class",
        SymbolKind::Interface => "interface",
        SymbolKind::Enum => "enum",
        SymbolKind::EnumMember => "enum member",
        SymbolKind::TypeAlias => "type alias",
        SymbolKind::TypeBlock => "type",
        SymbolKind::Function => "function",
        SymbolKind::Variable(_) => "variable",
        SymbolKind::Parameter => "parameter",
        SymbolKind::TypeParameter => "type parameter",
        SymbolKind::Namespace => "namespace",
        SymbolKind::Annotation => "annotation",
        SymbolKind::Macro => "macro",
    }
}

fn word_range(text: &str, offset: u32) -> Range {
    let bytes = text.as_bytes();
    let mut start = (offset as usize).min(bytes.len());
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = (offset as usize).min(bytes.len());
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    while start < bytes.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    LineIndex::new(text).range(text, start as u32, end as u32)
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}
