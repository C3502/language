//! Import-path completion helpers.

use std::collections::HashSet;

use serde_json::{json, Value};
use tsp_sema::package::ExportEntry;

use super::{matches_prefix, with_text_edit};
use crate::position::LineIndex;
use crate::workspace::Workspace;

/// Offers standard-library specifiers and relative `.tsp` modules when the
/// cursor sits inside the string literal of `import ... from "..."`.
pub(super) fn module_specifier_completions(
    workspace: &Workspace,
    path: &str,
    text: &str,
    line_index: &LineIndex,
    offset: u32,
) -> Option<Vec<Value>> {
    let (replace_start, replace_end, prefix) = module_specifier_at(text, offset)?;
    let range = line_index.range(text, replace_start as u32, replace_end as u32);
    let prefix_lower = prefix.to_lowercase();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    if prefix.starts_with('#') {
        private_import_completions(workspace, path, &prefix_lower, range, &mut seen, &mut items);
    }
    if prefix.starts_with('@') {
        package_import_completions(workspace, path, &prefix_lower, range, &mut seen, &mut items);
    }
    for &specifier in tsp_sema::stdlib::all_std_specifiers() {
        if matches_prefix(specifier, &prefix_lower) && seen.insert(specifier.to_string()) {
            items.push(with_text_edit(
                json!({
                    "label": specifier,
                    "kind": 9,
                    "detail": "standard library",
                }),
                specifier,
                range,
            ));
        }
    }
    for relative in workspace.relative_module_paths(path) {
        if matches_prefix(&relative, &prefix_lower) && seen.insert(relative.clone()) {
            items.push(with_text_edit(
                json!({
                    "label": relative,
                    "kind": 17,
                    "detail": "relative module",
                }),
                &relative,
                range,
            ));
        }
    }
    Some(items)
}

fn private_import_completions(
    workspace: &Workspace,
    path: &str,
    prefix_lower: &str,
    range: crate::position::Range,
    seen: &mut HashSet<String>,
    items: &mut Vec<Value>,
) {
    let Some((_, manifest)) = workspace.package_context_for_path(path) else {
        return;
    };
    for alias in manifest.imports.keys() {
        let insertion = alias
            .find('*')
            .map_or(alias.as_str(), |index| &alias[..index]);
        push_module_completion(
            items,
            seen,
            alias,
            insertion,
            "private import alias",
            prefix_lower,
            range,
        );
    }
}

fn package_import_completions(
    workspace: &Workspace,
    path: &str,
    prefix_lower: &str,
    range: crate::position::Range,
    seen: &mut HashSet<String>,
    items: &mut Vec<Value>,
) {
    let graph = workspace.package_graph_for_path(path);
    let Some(current) = graph.package_for_path(path) else {
        return;
    };

    if let Some(name) = current.manifest.name.as_deref() {
        if !current.manifest.exports.is_empty() {
            push_package_exports(
                items,
                seen,
                name,
                &current.manifest.exports,
                "package self-reference",
                prefix_lower,
                range,
            );
        }
    }

    for name in current
        .manifest
        .dependencies
        .keys()
        .chain(current.manifest.dev_dependencies.keys())
    {
        push_module_completion(
            items,
            seen,
            name,
            name,
            "declared dependency",
            prefix_lower,
            range,
        );
        let target = graph
            .dependency_root(&current.root, name)
            .and_then(|root| graph.packages.get(root));
        if let Some(target) = target {
            if !target.manifest.exports.is_empty() {
                push_package_exports(
                    items,
                    seen,
                    name,
                    &target.manifest.exports,
                    "declared dependency export",
                    prefix_lower,
                    range,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_package_exports(
    items: &mut Vec<Value>,
    seen: &mut HashSet<String>,
    package: &str,
    exports: &std::collections::BTreeMap<String, ExportEntry>,
    detail: &str,
    prefix_lower: &str,
    range: crate::position::Range,
) {
    for key in exports.keys() {
        let specifier = if key == "." {
            package.to_string()
        } else if let Some(subpath) = key.strip_prefix("./") {
            let concrete_prefix = subpath.split('*').next().unwrap_or(subpath);
            format!("{package}/{concrete_prefix}")
        } else {
            continue;
        };
        push_module_completion(
            items,
            seen,
            &specifier,
            &specifier,
            detail,
            prefix_lower,
            range,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_module_completion(
    items: &mut Vec<Value>,
    seen: &mut HashSet<String>,
    label: &str,
    insertion: &str,
    detail: &str,
    prefix_lower: &str,
    range: crate::position::Range,
) {
    if !matches_prefix(insertion, prefix_lower) && !matches_prefix(label, prefix_lower) {
        return;
    }
    if !seen.insert(insertion.to_string()) {
        return;
    }
    let item = json!({
        "label": label,
        "kind": 17,
        "detail": detail,
    });
    items.push(with_text_edit(item, insertion, range));
}

/// Detects a module specifier string following `from` and returns the string
/// content range plus the typed prefix before the cursor.
pub(super) fn module_specifier_at(text: &str, offset: u32) -> Option<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let mut open = None;
    let mut index = cursor;
    while index > 0 {
        index -= 1;
        let byte = bytes[index];
        if byte == b'\n' || byte == b'\r' {
            return None;
        }
        if byte != b'"' && byte != b'\'' {
            continue;
        }
        let mut backslashes = 0usize;
        let mut before = index;
        while before > 0 && bytes[before - 1] == b'\\' {
            backslashes += 1;
            before -= 1;
        }
        if backslashes % 2 == 0 {
            open = Some((index, byte));
            break;
        }
    }
    let (open, quote) = open?;

    let before_quote = text.get(..open)?.trim_end();
    let after_from = before_quote.strip_suffix("from")?;
    if after_from.chars().next_back().is_some_and(is_word_char) {
        return None;
    }
    let statement_start = before_quote.rfind(';').map_or(0, |semicolon| semicolon + 1);
    let statement = text.get(statement_start..before_quote.len())?;
    if !contains_word(statement, "import") && !contains_word(statement, "export") {
        return None;
    }

    let mut escaped = false;
    let mut close = cursor;
    while close < bytes.len() {
        let byte = bytes[close];
        if byte == b'\n' || byte == b'\r' {
            break;
        }
        if escaped {
            escaped = false;
            close += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            close += 1;
            continue;
        }
        if byte == quote {
            break;
        }
        close += 1;
    }
    let prefix = text.get(open + 1..cursor)?;
    Some((open + 1, close, prefix))
}

fn contains_word(haystack: &str, word: &str) -> bool {
    haystack.match_indices(word).any(|(start, _)| {
        let Some(before) = haystack.get(..start) else {
            return false;
        };
        let Some(after) = haystack.get(start + word.len()..) else {
            return false;
        };
        let before = before.chars().next_back();
        let after = after.chars().next();
        before.is_none_or(|ch| !is_word_char(ch)) && after.is_none_or(|ch| !is_word_char(ch))
    })
}

pub(super) fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Returns the identifier-prefix start and slice ending at `offset`.
pub(super) fn word_prefix(text: &str, offset: u32) -> (u32, &str) {
    let cursor = (offset as usize).min(text.len());
    let mut start = cursor;
    let Some(before) = text.get(..cursor) else {
        return (0, "");
    };
    for (index, ch) in before.char_indices().rev() {
        if !is_word_char(ch) {
            break;
        }
        start = index;
    }
    (start as u32, text.get(start..cursor).unwrap_or(""))
}
