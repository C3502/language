//! Go-to-definition and hover entry points.
//!
//! Definition resolution covers module specifier strings, imported bindings,
//! member accesses (including inherited and standard-library members), and
//! plain symbol references. Hover rendering lives in [`super::hover`].

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::SourceId;
use tsp_sema::{CompilationTarget, SemanticModel};

use crate::handlers::ast_index::{span_contains, ModuleIndexCache};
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
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);
    let cache = workspace.index_cache(uri);

    let (resolved, fallback_target) = {
        let Some(model) = workspace.analysis(uri) else {
            return Value::Null;
        };
        let fallback_target = model
            .modules()
            .iter()
            .find(|module| module.path == path)
            .and_then(|module| inactive_target_at(&module.inactive_regions, offset));
        let resolved = definition_in(model, &path, &text, &line_index, offset, &cache);
        (resolved, fallback_target)
    };
    let resolved = resolved.or_else(|| {
        let target = fallback_target?;
        let model = workspace.analysis_for_target(uri, target)?;
        definition_in(model, &path, &text, &line_index, offset, &cache)
    });
    let Some(target) = resolved else {
        return Value::Null;
    };
    let target_uri = workspace.uri_for_path(&target.path, target.is_stdlib);
    let target_range = target.range.to_json();
    if let Some(origin_range) = target.origin_range {
        return json!([{
            "originSelectionRange": origin_range.to_json(),
            "targetUri": target_uri,
            "targetRange": target_range.clone(),
            "targetSelectionRange": target_range,
        }]);
    }
    json!({
        "uri": target_uri,
        "range": target_range,
    })
}

/// A resolved definition target in a module.
struct DefinitionTarget {
    path: String,
    is_stdlib: bool,
    range: Range,
    origin_range: Option<Range>,
}

/// Resolves the definition under `offset` using one semantic model.
fn definition_in(
    model: &SemanticModel,
    path: &str,
    text: &str,
    line_index: &LineIndex,
    offset: u32,
    cache: &ModuleIndexCache,
) -> Option<DefinitionTarget> {
    let module = model.modules().iter().find(|module| module.path == path)?;
    let index = cache.get(module.source_id, &module.ast);
    if let Some((specifier, specifier_span)) = index.module_specifier_at(offset) {
        let (path, is_stdlib, range) = module_location(model, module.id, specifier)?;
        return Some(DefinitionTarget {
            path,
            is_stdlib,
            range,
            origin_range: Some(line_index.span_range(text, specifier_span)),
        });
    }
    let resolved: Option<(String, bool, Range)> = if index.this_span_at(offset).is_some() {
        index
            .enclosing_owner_at(offset)
            .and_then(|owner| {
                members::resolve_declaration_at(
                    model,
                    &index,
                    module.source_id,
                    owner.name_span.start,
                )
            })
            .and_then(|target| decl_location(model, &target, module.source_id, line_index))
    } else if index.super_span_at(offset).is_some() {
        index
            .enclosing_owner_at(offset)
            .and_then(|owner| owner.extends_span())
            .and_then(|extends| model.symbol_at(module.source_id, extends.start))
            .and_then(|symbol| members::resolve_symbol_cached(model, cache, symbol, None))
            .and_then(|target| decl_location(model, &target, module.source_id, line_index))
    } else if let Some(target) =
        members::resolve_member_cached(model, cache, &index, module.id, offset)
    {
        decl_location(model, &target, module.source_id, line_index)
    } else if let Some(target) =
        members::resolve_declaration_at(model, &index, module.source_id, offset)
    {
        decl_location(model, &target, module.source_id, line_index)
    } else if let Some(annotation) = macro_symbols::annotation_at(text, module.source_id, offset) {
        macro_symbols::annotation_symbol(model, module.id, annotation.name)
            .and_then(|symbol| members::resolve_symbol_cached(model, cache, symbol, None))
            .and_then(|target| decl_location(model, &target, module.source_id, line_index))
    } else if let Some(symbol) =
        members::symbol_at_checked(model, &index, module.source_id, text, offset)
    {
        members::resolve_symbol_cached(model, cache, symbol, None)
            .and_then(|target| decl_location(model, &target, module.source_id, line_index))
    } else if let Some(site) = index.import_specifier_at(offset) {
        let specifier = unquote(site.source);
        members::resolve_import_binding_cached(
            model,
            cache,
            module.id,
            specifier,
            &site.specifier.name.name,
        )
        .and_then(|target| decl_location(model, &target, module.source_id, line_index))
    } else {
        None
    };
    let (path, is_stdlib, range) = resolved?;
    Some(DefinitionTarget {
        path,
        is_stdlib,
        range,
        origin_range: None,
    })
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

fn decl_location(
    model: &SemanticModel,
    target: &ResolvedDecl,
    current_source_id: SourceId,
    current_line_index: &LineIndex,
) -> Option<(String, bool, Range)> {
    let source = model.sources().try_get(target.source_id)?;
    let is_stdlib = model
        .modules()
        .iter()
        .any(|module| module.source_id == target.source_id && module.is_stdlib);
    let range = if target.source_id == current_source_id {
        current_line_index.span_range(source.text(), target.name_span)
    } else {
        LineIndex::new(source.text()).span_range(source.text(), target.name_span)
    };
    Some((source.path().to_string(), is_stdlib, range))
}

fn unquote(source: &str) -> &str {
    source.trim_matches(|ch| ch == '"' || ch == '\'')
}
