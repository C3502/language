//! `textDocument/documentLink` for import/export module specifiers.
//!
//! Each module specifier recorded by the syntax index is resolved through the
//! semantic module graph. Relative modules become `file://` links and standard
//! library modules resolve to their local disk path when a standard-library
//! directory is configured.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::handlers::uri_param;
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Handles `textDocument/documentLink`.
pub fn document_link(workspace: &mut Workspace, params: &Value) -> Value {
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
    let cache = workspace.index_cache(uri);

    let mut targets = Vec::new();
    {
        let Some(model) = workspace.analysis(uri) else {
            return json!([]);
        };
        let Some(module) = model.modules().iter().find(|module| module.path == path) else {
            return json!([]);
        };
        let index = cache.get(module.source_id, &module.ast);
        for (specifier, span) in &index.module_specifiers {
            let specifier = specifier.trim_matches(|ch| ch == '"' || ch == '\'');
            let Some(target_id) = model.modules().resolve_specifier(module.id, specifier) else {
                continue;
            };
            let target = model.modules().module(target_id);
            targets.push((
                line_index.span_range(&text, *span),
                target.path.clone(),
                target.is_stdlib,
            ));
        }
    }

    let mut links: Vec<Value> = targets
        .into_iter()
        .map(|(range, target_path, is_stdlib)| {
            json!({
                "range": range.to_json(),
                "target": workspace.uri_for_path(&target_path, is_stdlib),
            })
        })
        .collect();
    links.sort_by(|left, right| {
        let left_start = &left["range"]["start"];
        let right_start = &right["range"]["start"];
        (
            left_start["line"].as_u64(),
            left_start["character"].as_u64(),
        )
            .cmp(&(
                right_start["line"].as_u64(),
                right_start["character"].as_u64(),
            ))
    });
    Value::Array(links)
}
