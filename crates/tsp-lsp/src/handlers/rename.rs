//! `textDocument/prepareRename` and `textDocument/rename`.
//!
//! Rename reuses the cross-module reference search, refuses standard-library
//! symbols, and validates that the replacement text is a single non-keyword
//! TSP identifier. Illegal replacement names surface as JSON-RPC `-32602`.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};
use tsp_diagnostics::SourceId;
use tsp_syntax::token::{Keyword, TokenKind};

use crate::handlers::references;
use crate::handlers::{position_param, uri_param};
use crate::workspace::Workspace;

/// Handles `textDocument/prepareRename`.
pub fn prepare_rename(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(target) = references::target_at_cursor(workspace, uri, position) else {
        return Value::Null;
    };
    if target.group.is_stdlib || !is_valid_identifier(&target.cursor_name) {
        return Value::Null;
    }
    json!({
        "range": target.cursor_range.to_json(),
        "placeholder": target.cursor_name,
    })
}

/// Handles `textDocument/rename`, returning `Err` for an invalid new name.
pub fn rename(workspace: &mut Workspace, params: &Value) -> Result<Value, String> {
    rename_with_document_changes(workspace, params, false)
}

/// Handles `textDocument/rename`, emitting `documentChanges` when the client
/// advertises support for versioned workspace edits and `changes` otherwise.
pub fn rename_with_document_changes(
    workspace: &mut Workspace,
    params: &Value,
    document_changes: bool,
) -> Result<Value, String> {
    let Some(new_name) = params.get("newName").and_then(Value::as_str) else {
        return Err("missing `newName`".to_string());
    };
    if !is_valid_identifier(new_name) {
        return Err(format!("`{new_name}` is not a valid TSP identifier"));
    }
    let Some(uri) = uri_param(params) else {
        return Ok(Value::Null);
    };
    let Some(position) = position_param(params) else {
        return Ok(Value::Null);
    };
    let Some(search) = references::collect_references(workspace, uri, position, true) else {
        return Ok(Value::Null);
    };
    if search.target.is_stdlib {
        return Ok(Value::Null);
    }

    let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for entry in search.entries {
        let uri = workspace.uri_for_path(&entry.path, false);
        grouped.entry(uri).or_default().push(json!({
            "range": entry.range.to_json(),
            "newText": new_name,
        }));
    }
    if document_changes {
        let changes: Vec<Value> = grouped
            .into_iter()
            .map(|(uri, edits)| {
                let version = workspace.version(&uri);
                json!({
                    "textDocument": {
                        "uri": uri,
                        "version": version,
                    },
                    "edits": edits,
                })
            })
            .collect();
        return Ok(json!({ "documentChanges": changes }));
    }
    let mut changes = Map::new();
    for (uri, edits) in grouped {
        changes.insert(uri, Value::Array(edits));
    }
    Ok(json!({ "changes": Value::Object(changes) }))
}

/// Returns whether `name` lexes as one non-keyword TSP identifier.
pub(crate) fn is_valid_identifier(name: &str) -> bool {
    if name.is_empty() || Keyword::from_str(name).is_some() {
        return false;
    }
    let lexed = tsp_syntax::lex(SourceId(0), name);
    if lexed.diagnostics.has_errors() || lexed.tokens.len() != 2 {
        return false;
    }
    let token = lexed.tokens[0];
    token.kind == TokenKind::Ident
        && token.span.start == 0
        && token.span.end == name.len() as u32
        && lexed.tokens[1].kind == TokenKind::Eof
}
