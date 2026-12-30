//! `textDocument/inlayHint` with inferred variable type hints and call
//! parameter-name hints.
//!
//! Type hints are emitted after unannotated `const`/`let` identifiers whose
//! inferred type is known. Literal types are widened to their prelude names
//! (`Int`, `Float`, `String`, `Boolean`) so literals do not leak into hints.
//! Parameter-name hints are placed before each non-spread call argument using
//! the overload selected by the semantic model.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_macro::ExpandedModel;
use tsp_sema::ty::{LiteralTypeValue, Type, TypeId};
use tsp_sema::{ModuleId, SemanticModel};
use tsp_syntax::ast::{BindingPattern, ExprKind, VariableKind};

use crate::handlers::ast_index::{DeclKind, ModuleIndex, ModuleIndexCache};
use crate::handlers::{signature_help, uri_param};
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

/// LSP `InlayHintKind` values.
const KIND_TYPE: u32 = 1;
const KIND_PARAMETER: u32 = 2;

/// Handles `textDocument/inlayHint`.
pub fn inlay_hint(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let requested_range = range_param(params);
    let requested_bytes = requested_range.map(|range| {
        (
            line_index.offset(&text, range.start),
            line_index.offset(&text, range.end),
        )
    });
    let cache = workspace.index_cache(uri);

    let mut hints: Vec<(Position, Value)> = Vec::new();
    {
        let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
            return json!([]);
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return json!([]);
        };
        let index = cache.get(module.source_id, &module.ast);

        collect_type_hints(
            model,
            &index,
            module.source_id,
            &text,
            &line_index,
            requested_bytes,
            &mut hints,
        );
        collect_parameter_hints(ParameterHintRequest {
            model,
            expanded,
            cache: &cache,
            index: &index,
            module_id: module.id,
            path: &path,
            text: &text,
            line_index: &line_index,
            requested_bytes,
            hints: &mut hints,
        });
    }

    if let Some(range) = requested_range {
        hints.retain(|(position, _)| {
            position_key(*position) >= position_key(range.start)
                && position_key(*position) <= position_key(range.end)
        });
    }
    hints.sort_by_key(|(position, hint)| {
        (
            position.line,
            position.character,
            hint["label"].as_str().unwrap_or("").to_string(),
        )
    });
    hints.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);
    Value::Array(hints.into_iter().map(|(_, hint)| hint).collect())
}

fn collect_type_hints(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: tsp_diagnostics::SourceId,
    text: &str,
    line_index: &LineIndex,
    requested_bytes: Option<(u32, u32)>,
    hints: &mut Vec<(Position, Value)>,
) {
    for entry in &index.decls {
        let DeclKind::Variable {
            kind, ty, pattern, ..
        } = &entry.kind
        else {
            continue;
        };
        if ty.is_some()
            || !matches!(*kind, VariableKind::Const | VariableKind::Let)
            || !matches!(pattern, BindingPattern::Ident { .. })
        {
            continue;
        }
        if requested_bytes
            .is_some_and(|(start, end)| entry.name_span.end < start || entry.name_span.end > end)
        {
            continue;
        }
        let Some(ty) = model.type_at(source_id, entry.name_span.start) else {
            continue;
        };
        let Some(label) = type_hint_label(model, ty) else {
            continue;
        };
        let position = line_index.position(text, entry.name_span.end);
        hints.push((
            position,
            json!({
                "position": position.to_json(),
                "label": label,
                "kind": KIND_TYPE,
                "paddingLeft": false,
                "paddingRight": false,
            }),
        ));
    }
}

/// Inputs for collecting parameter-name hints across one module.
struct ParameterHintRequest<'a, 'index> {
    model: &'a SemanticModel,
    expanded: Option<&'a ExpandedModel>,
    cache: &'a ModuleIndexCache,
    index: &'a ModuleIndex<'index>,
    module_id: ModuleId,
    path: &'a str,
    text: &'a str,
    line_index: &'a LineIndex,
    requested_bytes: Option<(u32, u32)>,
    hints: &'a mut Vec<(Position, Value)>,
}

fn collect_parameter_hints(request: ParameterHintRequest<'_, '_>) {
    let ParameterHintRequest {
        model,
        expanded,
        cache,
        index,
        module_id,
        path,
        text,
        line_index,
        requested_bytes,
        hints,
    } = request;
    for site in &index.calls {
        if requested_bytes
            .is_some_and(|(start, end)| site.call.span.end < start || site.call.span.start > end)
        {
            continue;
        }
        let ExprKind::Call { args, .. } = &site.call.kind else {
            continue;
        };
        if args.is_empty() {
            continue;
        }
        let Some(parameters) =
            signature_help::call_parameter_names(signature_help::CallParameterRequest {
                model,
                cache,
                index,
                module_id,
                call: site.call,
                arg_count: args.len(),
                expanded,
                path,
                text,
            })
        else {
            continue;
        };
        for (arg_index, argument) in args.iter().enumerate() {
            if argument.is_spread {
                continue;
            }
            let name = parameters
                .names
                .get(arg_index)
                .filter(|name| !name.is_empty())
                .or_else(|| {
                    parameters
                        .variadic
                        .then(|| parameters.names.last())
                        .flatten()
                        .filter(|name| !name.is_empty())
                });
            let Some(name) = name else {
                continue;
            };
            // Match the editor convention used by TypeScript-like inlay
            // hints: `add(left)` already communicates the parameter name and
            // should not become `left: left`.
            if matches!(
                &argument.expr.kind,
                ExprKind::Ident(identifier) if identifier.name == *name
            ) {
                continue;
            }
            let position = line_index.position(text, argument.span.start);
            hints.push((
                position,
                json!({
                    "position": position.to_json(),
                    "label": format!("{name}:"),
                    "kind": KIND_PARAMETER,
                    "paddingRight": true,
                }),
            ));
        }
    }
}

fn type_hint_label(model: &SemanticModel, ty: TypeId) -> Option<String> {
    let label = match model.types().get(ty) {
        Type::Error | Type::Unknown | Type::Never | Type::Void => return None,
        Type::Literal(LiteralTypeValue::Int(_)) => "Int".to_string(),
        Type::Literal(LiteralTypeValue::FloatBits(_)) => "Float".to_string(),
        Type::Literal(LiteralTypeValue::String(_)) => "String".to_string(),
        Type::Literal(LiteralTypeValue::Bool(_)) => "Boolean".to_string(),
        _ => {
            let display = model.display_type(ty);
            if display.is_empty()
                || display.eq_ignore_ascii_case("unknown")
                || display.eq_ignore_ascii_case("error")
            {
                return None;
            }
            display
        }
    };
    Some(format!(": {label}"))
}

fn range_param(params: &Value) -> Option<Range> {
    let range = params.get("range")?;
    let start = Position::from_json(range.get("start")?)?;
    let end = Position::from_json(range.get("end")?)?;
    Some(Range::new(start, end))
}

fn position_key(position: Position) -> (u32, u32) {
    (position.line, position.character)
}
