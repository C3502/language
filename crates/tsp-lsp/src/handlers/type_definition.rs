//! `textDocument/typeDefinition`: jump to the declaration of the nominal type
//! of the symbol or expression under the cursor.
//!
//! When the cursor sits on a type reference (`type` alias, `class`,
//! `interface`, `enum`, or `namespace`), that declaration is returned
//! directly. Otherwise the inferred or annotated type from the semantic model
//! is normalized to its nominal declaration symbol.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::{LoadedModule, SemanticModel, SymbolId, SymbolKind};

use crate::handlers::{position_param, uri_param};
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Handles `textDocument/typeDefinition`.
pub fn type_definition(workspace: &mut Workspace, params: &Value) -> Value {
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
    let resolved = {
        let Some(model) = workspace.analysis(uri) else {
            return Value::Null;
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return Value::Null;
        };
        resolve_target(model, module, &text, &line_index, offset)
    };
    let Some((target_path, is_stdlib, range)) = resolved else {
        return Value::Null;
    };
    json!({
        "uri": workspace.uri_for_path(&target_path, is_stdlib),
        "range": range.to_json(),
    })
}

fn resolve_target(
    model: &SemanticModel,
    module: &LoadedModule,
    text: &str,
    line_index: &LineIndex,
    offset: u32,
) -> Option<(String, bool, crate::position::Range)> {
    let symbol = type_symbol_at(model, module.source_id, offset)?;
    let info = model.symbols().symbol(symbol);
    if info.is_synthetic || info.decl_span.is_empty() {
        return None;
    }
    let target_module = model.modules().module(info.module);
    let range = if target_module.source_id == module.source_id {
        line_index.span_range(text, info.decl_span)
    } else {
        let source = model.sources().try_get(target_module.source_id)?;
        let target_text = source.text();
        LineIndex::new(target_text).span_range(target_text, info.decl_span)
    };
    Some((target_module.path.clone(), target_module.is_stdlib, range))
}

/// Resolves the nominal type declaration symbol at `offset`.
fn type_symbol_at(
    model: &SemanticModel,
    source_id: tsp_diagnostics::SourceId,
    offset: u32,
) -> Option<SymbolId> {
    if let Some(symbol) = model.symbol_at(source_id, offset) {
        let info = model.symbols().symbol(symbol);
        if is_type_declaration(info.kind) {
            return Some(symbol);
        }
    }
    let ty = model.type_at(source_id, offset)?;
    nominal_symbol(model, ty, 0)
}

fn is_type_declaration(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class
            | SymbolKind::Interface
            | SymbolKind::Enum
            | SymbolKind::TypeAlias
            | SymbolKind::TypeBlock
            | SymbolKind::Namespace
            | SymbolKind::TypeParameter
    )
}

fn nominal_symbol(model: &SemanticModel, ty: TypeId, depth: u32) -> Option<SymbolId> {
    if depth > 8 {
        return None;
    }
    match model.types().get(ty) {
        Type::Nominal { symbol, .. }
        | Type::ConstructorOf(symbol)
        | Type::Namespace(symbol)
        | Type::TypeParam { symbol, .. } => Some(*symbol),
        Type::Union(members) | Type::Intersection(members) => members
            .iter()
            .find_map(|member| nominal_symbol(model, *member, depth + 1)),
        Type::Callable(callable) => nominal_symbol(model, callable.return_type, depth + 1),
        Type::Error
        | Type::Unknown
        | Type::Never
        | Type::Void
        | Type::Null
        | Type::Undefined
        | Type::This
        | Type::Literal(_)
        | Type::Tuple { .. }
        | Type::OverloadSet(_)
        | Type::EffectRow(_) => None,
    }
}
