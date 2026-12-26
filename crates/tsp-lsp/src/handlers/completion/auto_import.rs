//! Auto-import completion items backed by cached workspace export summaries.

use std::collections::HashSet;

use serde_json::{json, Value};
use tsp_syntax::ast::SourceFile;

use super::{matches_prefix, with_text_edit};
use crate::handlers::code_action::{self, Slot};
use crate::handlers::import_candidates::semantic_workspace_candidates;
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// Inputs for appending auto-import completion items.
pub(super) struct AutoImportRequest<'a> {
    pub(super) workspace: &'a mut Workspace,
    pub(super) uri: &'a str,
    pub(super) path: &'a str,
    pub(super) text: &'a str,
    pub(super) line_index: &'a LineIndex,
    pub(super) ast: &'a SourceFile,
    pub(super) prefix_lower: &'a str,
    pub(super) range: Range,
    pub(super) visible: &'a mut HashSet<String>,
    pub(super) items: &'a mut Vec<Value>,
}

pub(super) fn auto_import_completions(request: AutoImportRequest<'_>) {
    let AutoImportRequest {
        workspace,
        uri,
        path,
        text,
        line_index,
        ast,
        prefix_lower,
        range,
        visible,
        items,
    } = request;
    for (name, candidates) in code_action::stdlib_exports() {
        if workspace.is_cancelled() {
            return;
        }
        if visible.contains(name) || !matches_prefix(name, prefix_lower) {
            continue;
        }
        for candidate in candidates {
            if workspace.is_cancelled() {
                return;
            }
            let slot = if candidate.value {
                Slot::Value
            } else {
                Slot::Type
            };
            let Some((edit_range, new_text)) = code_action::build_import_edit(
                &ast.items,
                text,
                line_index,
                name,
                candidate.specifier,
                slot,
            ) else {
                continue;
            };
            visible.insert(name.clone());
            items.push(auto_import_item(
                name,
                candidate.specifier,
                candidate.value,
                candidate.ty,
                range,
                edit_range,
                &new_text,
            ));
            break;
        }
    }

    let semantic_candidates = semantic_workspace_candidates(workspace, uri, path, |name| {
        matches_prefix(name, prefix_lower)
    });
    for module in semantic_candidates {
        if workspace.is_cancelled() {
            return;
        }
        let Some(specifier) = code_action::relative_specifier(path, &module.path) else {
            continue;
        };
        for (name, (has_value, has_type)) in module.exports {
            if workspace.is_cancelled() {
                return;
            }
            if visible.contains(&name) {
                continue;
            }
            let slot = if has_value { Slot::Value } else { Slot::Type };
            let Some((edit_range, new_text)) = code_action::build_import_edit(
                &ast.items, text, line_index, &name, &specifier, slot,
            ) else {
                continue;
            };
            visible.insert(name.clone());
            items.push(auto_import_item(
                &name, &specifier, has_value, has_type, range, edit_range, &new_text,
            ));
        }
    }

    for (candidate_path, exports) in workspace.workspace_export_summaries(path, prefix_lower) {
        if workspace.is_cancelled() {
            return;
        }
        if candidate_path == path {
            continue;
        }
        let Some(specifier) = code_action::relative_specifier(path, &candidate_path) else {
            continue;
        };
        for export in exports {
            if workspace.is_cancelled() {
                return;
            }
            let name = &export.name;
            if visible.contains(name) || !matches_prefix(name, prefix_lower) {
                continue;
            }
            let slot = if export.has_value {
                Slot::Value
            } else {
                Slot::Type
            };
            let Some((edit_range, new_text)) = code_action::build_import_edit(
                &ast.items, text, line_index, name, &specifier, slot,
            ) else {
                continue;
            };
            visible.insert(name.clone());
            items.push(auto_import_item(
                name,
                &specifier,
                export.has_value,
                export.has_type,
                range,
                edit_range,
                &new_text,
            ));
        }
    }
}

fn auto_import_item(
    name: &str,
    specifier: &str,
    has_value: bool,
    has_ty: bool,
    replace_range: Range,
    import_range: Range,
    import_text: &str,
) -> Value {
    let kind = if has_value && !has_ty {
        3
    } else if has_ty && !has_value {
        7
    } else {
        6
    };
    with_text_edit(
        json!({
            "label": name,
            "kind": kind,
            "detail": format!("from \"{specifier}\""),
            "additionalTextEdits": [{
                "range": import_range.to_json(),
                "newText": import_text,
            }],
        }),
        name,
        replace_range,
    )
}
