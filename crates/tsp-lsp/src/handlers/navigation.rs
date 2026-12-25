//! Go-to-definition and hover entry points.
//!
//! Definition resolution covers module specifier strings, imported bindings,
//! member accesses (including inherited and standard-library members), and
//! plain symbol references. Hover rendering lives in [`super::hover`].

use serde_json::{json, Value};
use tsp_sema::SemanticModel;

use crate::handlers::ast_index::ModuleIndex;
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, ResolvedDecl};
use crate::handlers::{hover, position_param, uri_param};
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

/// Handles `textDocument/hover`.
pub fn hover(workspace: &mut Workspace, params: &Value) -> Value {
    hover::hover(workspace, params)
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
    let line_index = LineIndex::new(&text);
    let offset = line_index.offset(&text, position);

    let target = {
        let Some(model) = workspace.analysis(uri) else {
            return Value::Null;
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return Value::Null;
        };
        let index = ModuleIndex::build(&module.ast);
        if let Some((specifier, _)) = index.module_specifier_at(offset) {
            module_location(model, module.id, specifier)
        } else if let Some(target) = members::resolve_member(model, &index, module.id, offset) {
            decl_location(model, &target)
        } else if let Some(target) =
            members::resolve_declaration_at(model, &index, module.source_id, offset)
        {
            decl_location(model, &target)
        } else if let Some(annotation) =
            macro_symbols::annotation_at(&text, module.source_id, offset)
        {
            macro_symbols::annotation_symbol(model, module.id, annotation.name)
                .and_then(|symbol| members::resolve_symbol(model, symbol, None))
                .and_then(|target| decl_location(model, &target))
        } else if let Some(symbol) =
            members::symbol_at_checked(model, &index, module.source_id, &text, offset)
        {
            members::resolve_symbol(model, symbol, None)
                .and_then(|target| decl_location(model, &target))
        } else if let Some(site) = index.import_specifier_at(offset) {
            let specifier = unquote(site.source);
            members::resolve_import_binding(model, module.id, specifier, &site.specifier.name.name)
                .and_then(|target| decl_location(model, &target))
        } else {
            None
        }
    };

    let Some((target_path, is_stdlib, range)) = target else {
        return Value::Null;
    };
    let target_uri = workspace.uri_for_path(&target_path, is_stdlib);
    json!({
        "uri": target_uri,
        "range": range.to_json(),
    })
}

fn module_location(
    model: &SemanticModel,
    module_id: tsp_sema::ModuleId,
    specifier: &str,
) -> Option<(String, bool, Range)> {
    let target = model
        .modules()
        .resolve_specifier(module_id, unquote(specifier))?;
    let module = model.modules().module(target);
    Some((
        module.path.clone(),
        module.is_stdlib,
        Range::new(Position::new(0, 0), Position::new(0, 0)),
    ))
}

fn decl_location(model: &SemanticModel, target: &ResolvedDecl) -> Option<(String, bool, Range)> {
    let source = model.sources().try_get(target.source_id)?;
    let is_stdlib = model
        .modules()
        .iter()
        .any(|module| module.source_id == target.source_id && module.is_stdlib);
    let line_index = LineIndex::new(source.text());
    let range = line_index.span_range(source.text(), target.name_span);
    Some((source.path().to_string(), is_stdlib, range))
}

fn unquote(source: &str) -> &str {
    source.trim_matches(|ch| ch == '"' || ch == '\'')
}
