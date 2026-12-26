//! Import-path completion helpers.

use std::collections::HashSet;

use serde_json::{json, Value};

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

/// Detects a module specifier string following `from` and returns the string
/// content range plus the typed prefix before the cursor.
fn module_specifier_at(text: &str, offset: u32) -> Option<(usize, usize, &str)> {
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
