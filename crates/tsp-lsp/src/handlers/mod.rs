//! LSP request handlers, split by feature area.

pub mod ast_index;
pub mod code_action;
pub mod completion;
pub(crate) mod cursor_target;
pub mod diagnostics;
pub mod folding;
pub mod format;
pub mod highlight;
pub mod hover;
pub(crate) mod import_candidates;
pub mod inlay_hint;
pub mod jsdoc;
pub mod macro_symbols;
pub mod members;
pub mod navigation;
pub mod references;
pub mod rename;
pub mod selection;
pub(crate) mod semantic_position;
pub mod semantic_tokens;
pub mod signature_help;
pub mod symbols;
pub mod type_definition;
pub mod unused;
pub mod workspace_symbol;

use serde_json::Value;

use crate::position::Position;

/// Extracts `params.textDocument.uri`.
pub fn uri_param(params: &Value) -> Option<&str> {
    params.pointer("/textDocument/uri").and_then(Value::as_str)
}

/// Extracts `params.position`.
pub fn position_param(params: &Value) -> Option<Position> {
    params.get("position").and_then(Position::from_json)
}
