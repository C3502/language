//! `textDocument/prepareRename` and `textDocument/rename`.
//!
//! Rename reuses the cross-module reference search, refuses standard-library
//! symbols, and validates that the replacement text is a single non-keyword
//! TSP identifier. Illegal replacement names surface as JSON-RPC `-32602`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Map, Value};
use tsp_diagnostics::SourceId;
use tsp_sema::{ScopeId, SymbolId, SymbolKind};
use tsp_syntax::token::{Keyword, TokenKind};

use crate::handlers::references;
use crate::handlers::{position_param, uri_param};
use crate::workspace::Workspace;

/// Handles `textDocument/prepareRename`.
pub fn prepare_rename(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    if workspace.is_desynchronized(uri) {
        return Value::Null;
    }
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(target) = references::target_at_cursor(workspace, uri, position) else {
        return Value::Null;
    };
    // The cursor spelling is allowed to be a keyword when it is an authored
    // member name (`class C { match() {} }`).  The parser represents those
    // names as identifiers in member/declaration spans even though the lexer
    // emits a keyword token.  Only the replacement name is required to be a
    // non-keyword identifier; stdlib members remain non-renameable.
    if target.group.is_stdlib {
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
    if workspace.is_desynchronized(uri) {
        return Err(
            "cannot rename a desynchronized document; apply a full-text sync first".to_string(),
        );
    }
    let Some(position) = position_param(params) else {
        return Ok(Value::Null);
    };
    let Some(search) = references::collect_references(workspace, uri, position, true) else {
        return Ok(Value::Null);
    };
    if search.target.is_stdlib {
        return Ok(Value::Null);
    }
    for entry in &search.entries {
        let affected_uri = workspace.uri_for_path(&entry.path, false);
        if workspace.is_desynchronized(&affected_uri) {
            return Err(format!(
                "cannot rename `{}`: affected document `{affected_uri}` is desynchronized",
                search.target.name
            ));
        }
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

        // Binding capture is a lexical-scope property, not a property of the
        // range spanned by references. Inspect the complete scope of the
        // renamed declaration, including code after its final occurrence.
        let lexical_targets: Vec<SymbolId> = targets
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    model.symbols().symbol(*id).kind,
                    tsp_sema::SymbolKind::Variable(_) | tsp_sema::SymbolKind::Parameter
                )
            })
            .collect();
        let Some(source) = model
            .sources()
            .try_get(
                model
                    .modules()
                    .iter()
                    .find(|module| module.path == path)
                    .map(|module| module.source_id)
                    .unwrap_or(SourceId(0)),
            )
            .map(|source| source.text())
        else {
            continue;
        };
        let mut scope_bounds = Vec::new();
        for target in &lexical_targets {
            let decl = model.symbols().symbol(*target).decl_span;
            if let Some(bounds) = lexical_scope_bounds(model, source, &path, decl) {
                if !scope_bounds.contains(&bounds) {
                    scope_bounds.push(bounds);
                }
            }
        }
        let source_id = model
            .modules()
            .iter()
            .find(|module| module.path == path)
            .map(|module| module.source_id)
            .unwrap_or(SourceId(0));
        let lexed = tsp_syntax::lex(source_id, source);
        let lexical_candidates: Vec<(SymbolId, (u32, u32))> = model
            .symbols()
            .iter_symbols()
            .filter(|symbol| {
                model.modules().module(symbol.module).path == path
                    && symbol.name == new_name
                    && is_value_binding(symbol.kind)
                    && is_lexical_binding(model, &scopes, symbol.id)
            })
            .filter_map(|symbol| {
                let bounds = symbol_lexical_scope_bounds(model, symbol.id)?;
                let nested = scope_bounds
                    .iter()
                    .any(|outer| is_strictly_nested(bounds, *outer));
                nested.then_some((symbol.id, bounds))
            })
            .collect();

        // A reference to the renamed binding inside a nested declaration of
        // `new_name` would resolve to that inner binding after the rename.
        // This is the reverse direction of capture detection: the source
        // currently says `old`, but the edit changes it to `new_name`.
        for token in &lexed.tokens {
            if token.kind != TokenKind::Ident
                || !lexical_candidates
                    .iter()
                    .any(|(_, bounds)| bounds.0 <= token.span.start && token.span.start < bounds.1)
            {
                continue;
            }
            let Some(symbol_id) = model.symbol_at(source_id, token.span.start) else {
                continue;
            };
            if targets.contains(&symbol_id) {
                return Err(format!(
                    "Cannot rename `{}` to `{new_name}` in `{path}`: a renamed reference would be captured and rebound by a nested declaration",
                    search.target.name
                ));
            }
        }

        for &(start, end) in &scope_bounds {
            for token in &lexed.tokens {
                if token.kind != TokenKind::Ident
                    || token.span.start < start
                    || token.span.start >= end
                    || source.get(token.span.start as usize..token.span.end as usize)
                        != Some(new_name)
                    || text_is_member_property(source, token.span.start)
                {
                    continue;
                }
                let Some(symbol_id) = model.symbol_at(source_id, token.span.start) else {
                    continue;
                };
                if targets.contains(&symbol_id) {
                    continue;
                }
                if !is_lexical_binding(model, &scopes, symbol_id) {
                    continue;
                }
                // A candidate declaration in a strictly nested lexical scope
                // already shadows this name and remains harmless. References
                // to a binding outside the renamed scope, however, would be
                // captured by the newly renamed declaration.
                if lexical_candidates
                    .iter()
                    .any(|(candidate, _)| *candidate == symbol_id)
                {
                    continue;
                }
                return Err(format!(
                    "Cannot rename `{}` to `{new_name}` in `{path}`: an existing reference to `{new_name}` in the renamed lexical scope would be captured and rebound",
                    search.target.name
                ));
            }
        }
    }
    Ok(())
}

/// Returns the byte range of the nearest lexical block (or function body)
/// that owns `decl`.
fn lexical_scope_bounds(
    model: &tsp_sema::SemanticModel,
    source: &str,
    path: &str,
    decl: tsp_diagnostics::Span,
) -> Option<(u32, u32)> {
    let lexed = tsp_syntax::lex(SourceId(0), source);
    let mut stack: Vec<u32> = Vec::new();
    let mut best: Option<(u32, u32)> = None;
    for token in &lexed.tokens {
        match token.kind {
            TokenKind::LeftBrace => stack.push(token.span.start),
            TokenKind::RightBrace => {
                if let Some(start) = stack.pop() {
                    if start <= decl.start && token.span.end >= decl.end {
                        let bound = (start, token.span.end);
                        if best.is_none_or(|current| bound.1 - bound.0 < current.1 - current.0) {
                            best = Some(bound);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if best.is_some() {
        return best;
    }
    // Parameters live in the function's braces; the brace scan finds those.
    // As a defensive fallback, use the sema module's syntax index for a
    // function whose declaration encloses the target.
    let module = model.modules().iter().find(|module| module.path == path)?;
    let index = crate::handlers::ast_index::ModuleIndex::build(&module.ast);
    index
        .decls
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                crate::handlers::ast_index::DeclKind::Function(_)
            ) && entry.full_span.start <= decl.start
                && entry.full_span.end >= decl.end
        })
        .map(|entry| (entry.full_span.start, entry.full_span.end))
        .min_by_key(|(start, end)| end - start)
        .or(Some((0, source.len() as u32)))
}

fn symbol_lexical_scope_bounds(
    model: &tsp_sema::SemanticModel,
    symbol: SymbolId,
) -> Option<(u32, u32)> {
    let module = model
        .modules()
        .module(model.symbols().symbol(symbol).module);
    let source = model.sources().try_get(module.source_id)?.text();
    lexical_scope_bounds(
        model,
        source,
        &module.path,
        model.symbols().symbol(symbol).decl_span,
    )
}

fn is_strictly_nested(inner: (u32, u32), outer: (u32, u32)) -> bool {
    inner != outer && inner.0 >= outer.0 && inner.1 <= outer.1
}

fn is_value_binding(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class
            | SymbolKind::Enum
            | SymbolKind::Function
            | SymbolKind::Macro
            | SymbolKind::Namespace
            | SymbolKind::Parameter
            | SymbolKind::Variable(_)
            | SymbolKind::Annotation
    )
}

fn is_lexical_binding(
    model: &tsp_sema::SemanticModel,
    scopes: &HashMap<SymbolId, Vec<ScopeId>>,
    symbol: SymbolId,
) -> bool {
    scopes.get(&symbol).into_iter().flatten().any(|scope_id| {
        matches!(
            model.symbols().scope(*scope_id).kind,
            tsp_sema::ScopeKind::Prelude
                | tsp_sema::ScopeKind::Module(_)
                | tsp_sema::ScopeKind::Function
                | tsp_sema::ScopeKind::Block
                | tsp_sema::ScopeKind::Catch
                | tsp_sema::ScopeKind::MatchArm
        )
    })
}

fn text_is_member_property(source: &str, start: u32) -> bool {
    source
        .get(..start as usize)
        .map(str::trim_end)
        .is_some_and(|before| before.ends_with('.') || before.ends_with("?."))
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
