//! Go-to-definition and hover entry points.
//!
//! Definition resolution covers module specifier strings, imported bindings,
//! member accesses (including inherited and standard-library members), and
//! plain symbol references. Hover rendering lives in [`super::hover`].

use serde_json::{json, Value};
use tsp_sema::CompilationTarget;

use crate::handlers::ast_index::span_contains;
use crate::handlers::semantic_position::{
    unquote, DefinitionLocation, EditorModels, QueryDocument, SemanticPosition,
};
use crate::handlers::{hover, position_param, uri_param};
use crate::position::{Position, Range};
use crate::workspace::Workspace;

/// Handles `textDocument/hover`.
pub fn hover(workspace: &mut Workspace, params: &Value) -> Value {
    hover::hover(workspace, params)
}

/// Handles `textDocument/definition`.
pub fn definition(workspace: &mut Workspace, params: &Value) -> Value {
    let (Some(uri), Some(position)) = (uri_param(params), position_param(params)) else {
        return Value::Null;
    };
    let Some(document) = QueryDocument::open(workspace, uri) else {
        return Value::Null;
    };
    let offset = document.offset(position);
    let (resolved, fallback_target) = {
        let Some(semantic) = workspace
            .editor_models(uri)
            .and_then(|models| SemanticPosition::new(&document, models))
        else {
            return Value::Null;
        };
        let fallback_target = inactive_target_at(&semantic.raw_module.inactive_regions, offset);
        (definition_at(&semantic, offset), fallback_target)
    };
    let resolved = resolved.or_else(|| {
        let model = workspace.analysis_for_target(uri, fallback_target?)?;
        let semantic = SemanticPosition::new(&document, EditorModels::raw_only(model))?;
        definition_at(&semantic, offset)
    });
    let Some((target, origin_range)) = resolved else {
        return Value::Null;
    };
    let target_uri = workspace.uri_for_path(&target.path, target.is_stdlib);
    let target_range = target.range.to_json();
    if let Some(origin_range) = origin_range {
        return json!([{
            "originSelectionRange": origin_range.to_json(),
            "targetUri": target_uri,
            "targetRange": target_range,
            "targetSelectionRange": target_range,
        }]);
    }
    json!({ "uri": target_uri, "range": target_range })
}

fn definition_at(
    semantic: &SemanticPosition<'_>,
    offset: u32,
) -> Option<(DefinitionLocation, Option<Range>)> {
    if let Some((specifier, span)) = semantic.raw_index.module_specifier_at(offset) {
        let graph = semantic.raw_model().modules();
        let module =
            graph.module(graph.resolve_specifier(semantic.raw_module.id, unquote(specifier))?);
        let location = DefinitionLocation {
            path: module.path.clone(),
            is_stdlib: module.is_stdlib,
            range: Range::new(Position::new(0, 0), Position::new(0, 0)),
        };
        return Some((
            location,
            Some(semantic.document.range(span.start..span.end)),
        ));
    }
    let entity = semantic.resolve(offset)?;
    Some((semantic.definition(&entity)?, None))
}

/// Returns the representative target of the innermost inactive region that
/// contains `offset`, preferring the innermost satisfiable region.
pub(crate) fn inactive_target_at(
    regions: &[tsp_sema::InactiveRegion],
    offset: u32,
) -> Option<CompilationTarget> {
    let mut containing: Vec<&tsp_sema::InactiveRegion> = regions
        .iter()
        .filter(|region| span_contains(region.span, offset))
        .collect();
    containing.sort_by_key(|region| region.span.len());
    containing
        .into_iter()
        .find_map(|region| region.active_target)
}
