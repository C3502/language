//! `textDocument/prepareRename` and `textDocument/rename`.
//!
//! Rename reuses the cross-module reference search, refuses standard-library
//! symbols, and validates that the replacement text is a single non-keyword
//! TSP identifier. Illegal replacement names surface as JSON-RPC `-32602`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Map, Value};
use tsp_diagnostics::SourceId;
use tsp_sema::{ScopeId, SymbolId};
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
    if workspace.is_cancelled() {
        return Err("rename cancelled".to_string());
    }
    if new_name != search.target.name {
        validate_conflicts(workspace, &search, new_name)?;
    }

    let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for entry in search.entries {
        if workspace.is_cancelled() {
            return Err("rename cancelled".to_string());
        }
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

fn validate_conflicts(
    workspace: &mut Workspace,
    search: &references::ReferenceSearch,
    new_name: &str,
) -> Result<(), String> {
    let paths: HashSet<String> = search.entries.iter().map(|e| e.path.clone()).collect();
    for path in paths {
        let Some(model) = workspace.analysis_for_path(&path) else {
            continue;
        };
        let targets: HashSet<SymbolId> = model
            .symbols()
            .iter_symbols()
            .filter(|symbol| {
                model.modules().module(symbol.module).path == search.target.path
                    && search.target.contains(symbol.decl_span)
            })
            .map(|symbol| symbol.id)
            .collect();
        let mut scopes: HashMap<SymbolId, Vec<ScopeId>> = HashMap::new();
        for scope in model.symbols().iter_scopes() {
            for symbol in scope
                .value_bindings
                .values()
                .chain(scope.type_bindings.values())
            {
                scopes.entry(*symbol).or_default().push(scope.id);
            }
        }
        for target in &targets {
            for scope_id in scopes.get(target).into_iter().flatten() {
                let scope = model.symbols().scope(*scope_id);
                let conflict = scope
                    .value_bindings
                    .get(new_name)
                    .or_else(|| scope.type_bindings.get(new_name))
                    .copied();
                if conflict.is_some_and(|symbol| !targets.contains(&symbol)) {
                    return Err(format!(
                        "Cannot rename `{}` to `{new_name}` in `{path}`: a declaration named `{new_name}` already exists in the same scope",
                        search.target.name
                    ));
                }
            }
        }

        // A local rename can introduce a new binding that captures an outer
        // binding at an existing use site.  We do not reject a merely
        // shadowing declaration (which is often intentional), but do reject
        // when the outer `new_name` symbol is actually referenced in the
        // lexical span covered by this rename's references.
        let mut target_bounds: Option<(u32, u32)> = None;
        for entry in search.entries.iter().filter(|entry| entry.path == path) {
            let bounds = target_bounds.get_or_insert((entry.start, entry.end));
            bounds.0 = bounds.0.min(entry.start);
            bounds.1 = bounds.1.max(entry.end);
        }
        if let Some((start, end)) = target_bounds {
            for (span, symbol_id) in &model.analysis().span_refs {
                if span.start < start || span.end > end {
                    continue;
                }
                let symbol = model.symbols().symbol(*symbol_id);
                if symbol.name != new_name || targets.contains(symbol_id) {
                    continue;
                }
                let Some(module) = model
                    .modules()
                    .iter()
                    .find(|module| module.source_id == span.source)
                else {
                    continue;
                };
                if module.path == path {
                    return Err(format!(
                        "Cannot rename `{}` to `{new_name}` in `{path}`: the new name would capture an existing binding used in the renamed scope",
                        search.target.name
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Returns whether `name` lexes as one non-keyword TSP identifier.
pub(crate) fn is_valid_identifier(name: &str) -> bool {
    if name.is_empty() || Keyword::parse(name).is_some() {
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
