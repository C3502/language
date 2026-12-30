//! Go-to-definition, go-to-implementation, and hover entry points.
//!
//! Definition follows the two-layer contract from `language-design.md`:
//! consumers land on a `.d.tsp` declaration, while a second definition request
//! on that declaration follows its `ImplementationLink` to the backing `.tsp`.
//! The `textDocument/implementation` entry point skips the contract layer.
//!
//! Regular editor models are contract-only: they never load the `.tsp`
//! implementations behind `.d.tsp` contracts. Layer-one navigation therefore
//! uses the cached editor model directly, and only the layer-two queries
//! (definition inside a `.d.tsp` and `textDocument/implementation`) ask the
//! workspace for an on-demand full-implementation model.

use serde_json::{json, Value};
use tsp_diagnostics::Span;
use tsp_sema::{CompilationTarget, ImplementationLink, SemanticModel};

use crate::handlers::ast_index::span_contains;
use crate::handlers::semantic_position::{
    unquote, DefinitionLocation, EditorModels, Entity, EntityKind, QueryDocument, SemanticPosition,
};
use crate::handlers::{hover, position_param, uri_param};
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

#[derive(Clone, Copy)]
struct DeclarationSite {
    start: u32,
    end: u32,
}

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
    let declaration_path = document.path.ends_with(".d.tsp");

    let (resolved, layer_two, declaration_candidate, declaration_site) = {
        let Some(semantic) = workspace
            .editor_models(uri)
            .and_then(|models| SemanticPosition::new(&document, models))
        else {
            return Value::Null;
        };
        let fallback_target = inactive_target_at(&semantic.raw_module.inactive_regions, offset);
        let entity = semantic.resolve(offset);
        let exact_decl_span = semantic
            .raw_index
            .decl_at(offset)
            .map(|entry| entry.name_span);
        let layer_two = declaration_path
            .then(|| {
                exact_decl_span
                    .and_then(|span| implementation_location(semantic.raw_model(), span))
                    .or_else(|| {
                        entity
                            .as_ref()
                            .and_then(|entity| layer_two_location(entity))
                    })
            })
            .flatten();
        let declaration_candidate = declaration_path
            && (exact_decl_span.is_some()
                || entity
                    .as_ref()
                    .is_some_and(|entity| matches!(entity.kind, EntityKind::Declaration)));
        let declaration_site = declaration_path
            .then(|| {
                exact_decl_span.map(DeclarationSite::from).or_else(|| {
                    entity
                        .as_ref()
                        .and_then(|entity| declaration_site(&document, entity))
                })
            })
            .flatten();
        let resolved = definition_at(&semantic, offset).or_else(|| {
            let model = workspace.analysis_for_target(uri, fallback_target?)?;
            let semantic = SemanticPosition::new(&document, EditorModels::raw_only(model))?;
            definition_at(&semantic, offset)
        });
        (resolved, layer_two, declaration_candidate, declaration_site)
    };

    // The editor model is contract-only, so the second hop resolves its
    // `ImplementationLink` through the on-demand full-implementation model.
    let layer_two = layer_two.or_else(|| {
        declaration_candidate
            .then(|| full_layer_two_location(workspace, uri, &document, offset))
            .flatten()
    });
    if let Some(target) = layer_two {
        return location_response(workspace, target);
    }
    if let Some(site) = declaration_site {
        if let Some(target) = full_link_location(workspace, uri, &document.path, site) {
            return location_response(workspace, target);
        }
    }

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

/// Handles `textDocument/implementation`.
///
/// Unlike definition, implementation skips the `.d.tsp` contract layer. The
/// result is the linked `.tsp` declaration when a link exists, the ordinary
/// definition when that definition is already an implementation, and null
/// for a pure external contract.
pub fn implementation(workspace: &mut Workspace, params: &Value) -> Value {
    let (Some(uri), Some(position)) = (uri_param(params), position_param(params)) else {
        return Value::Null;
    };
    let Some(document) = QueryDocument::open(workspace, uri) else {
        return Value::Null;
    };
    let offset = document.offset(position);
    let declaration_path = document.path.ends_with(".d.tsp");

    let (direct_link, definition, declaration_site) = {
        let Some(semantic) = workspace
            .editor_models(uri)
            .and_then(|models| SemanticPosition::new(&document, models))
        else {
            return Value::Null;
        };
        let entity = semantic.resolve(offset);
        let exact_decl_span = declaration_path
            .then(|| {
                semantic
                    .raw_index
                    .decl_at(offset)
                    .map(|entry| entry.name_span)
            })
            .flatten();
        let direct_link = exact_decl_span
            .and_then(|span| implementation_location(semantic.raw_model(), span))
            .or_else(|| {
                entity.as_ref().and_then(|entity| {
                    implementation_location(entity.model, entity.target.name_span)
                })
            });
        let definition = definition_at(&semantic, offset).map(|(target, _)| target);
        let declaration_site = declaration_path
            .then(|| {
                exact_decl_span.map(DeclarationSite::from).or_else(|| {
                    entity
                        .as_ref()
                        .and_then(|entity| declaration_site(&document, entity))
                })
            })
            .flatten();
        (direct_link, definition, declaration_site)
    };

    // `textDocument/implementation` always skips the contract layer, so the
    // contract-only editor model cannot answer it: ask for the full
    // implementation model on demand.
    let direct_link = direct_link
        .or_else(|| full_direct_link_location(workspace, uri, &document, offset, declaration_path));
    if let Some(target) = direct_link {
        return location_response(workspace, target);
    }
    if let Some(site) = declaration_site {
        if let Some(target) = full_link_location(workspace, uri, &document.path, site) {
            return location_response(workspace, target);
        }
    }

    // A definition that already points at source code is the final layer.
    // A remaining declaration-file target is a pure external contract.
    definition
        .filter(|target| !target.path.ends_with(".d.tsp"))
        .map_or(Value::Null, |target| location_response(workspace, target))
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

fn layer_two_location(entity: &Entity<'_>) -> Option<DefinitionLocation> {
    if !matches!(entity.kind, EntityKind::Declaration) {
        return None;
    }
    implementation_location(entity.model, entity.target.name_span)
}

fn declaration_site(document: &QueryDocument, entity: &Entity<'_>) -> Option<DeclarationSite> {
    if !matches!(entity.kind, EntityKind::Declaration) {
        return None;
    }
    let span = entity.target.name_span;
    let source = entity.model.sources().try_get(span.source)?;
    (source.path() == document.path).then_some(DeclarationSite::from(span))
}

impl From<Span> for DeclarationSite {
    fn from(span: Span) -> Self {
        Self {
            start: span.start,
            end: span.end,
        }
    }
}

fn implementation_location(model: &SemanticModel, span: Span) -> Option<DefinitionLocation> {
    let link = implementation_link(model, span)?;
    link_location(model, link)
}

fn implementation_link(model: &SemanticModel, span: Span) -> Option<&ImplementationLink> {
    model.implementation_for_span(span).or_else(|| {
        model
            .symbol_at_exact_span(span)
            .and_then(|symbol| model.implementation_for_symbol(symbol))
            // Overloads share one symbol but have distinct declaration spans.
            // Do not let `implementation_for_symbol` turn an unlinked
            // overload into its sibling's implementation.
            .filter(|link| {
                link.decl_span.source == span.source
                    && link.decl_span.start <= span.start
                    && span.end <= link.decl_span.end
            })
    })
}

fn link_location(model: &SemanticModel, link: &ImplementationLink) -> Option<DefinitionLocation> {
    let module = model.modules().module(link.target_module);
    let source = model.sources().try_get(link.target_span.source)?;
    let text = source.text();
    let range = LineIndex::new(text).range(text, link.target_span.start, link.target_span.end);
    Some(DefinitionLocation {
        path: module.path.clone(),
        is_stdlib: module.is_stdlib,
        range,
    })
}

/// Resolves the second hop for a declaration inside a `.d.tsp` file through
/// the on-demand full-implementation model.
fn full_layer_two_location(
    workspace: &mut Workspace,
    uri: &str,
    document: &QueryDocument,
    offset: u32,
) -> Option<DefinitionLocation> {
    let model = workspace.full_implementation_model(uri)?;
    let semantic = SemanticPosition::new(document, EditorModels::raw_only(model))?;
    let exact_decl_span = semantic
        .raw_index
        .decl_at(offset)
        .map(|entry| entry.name_span);
    exact_decl_span
        .and_then(|span| implementation_location(semantic.raw_model(), span))
        .or_else(|| {
            semantic
                .resolve(offset)
                .as_ref()
                .and_then(layer_two_location)
        })
}

/// Resolves the implementation link under the cursor through the on-demand
/// full-implementation model.
fn full_direct_link_location(
    workspace: &mut Workspace,
    uri: &str,
    document: &QueryDocument,
    offset: u32,
    declaration_path: bool,
) -> Option<DefinitionLocation> {
    let model = workspace.full_implementation_model(uri)?;
    let semantic = SemanticPosition::new(document, EditorModels::raw_only(model))?;
    let exact_decl_span = declaration_path
        .then(|| {
            semantic
                .raw_index
                .decl_at(offset)
                .map(|entry| entry.name_span)
        })
        .flatten();
    exact_decl_span
        .and_then(|span| implementation_location(semantic.raw_model(), span))
        .or_else(|| {
            semantic
                .resolve(offset)
                .as_ref()
                .and_then(|entity| implementation_location(entity.model, entity.target.name_span))
        })
}

fn full_link_location(
    workspace: &mut Workspace,
    uri: &str,
    path: &str,
    site: DeclarationSite,
) -> Option<DefinitionLocation> {
    let model = workspace.full_implementation_model(uri)?;
    let module = model.modules().module_by_path(path)?;
    implementation_location(model, Span::new(module.source_id, site.start, site.end))
}

fn location_response(workspace: &Workspace, target: DefinitionLocation) -> Value {
    json!({
        "uri": workspace.uri_for_path(&target.path, target.is_stdlib),
        "range": target.range.to_json(),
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
