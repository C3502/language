//! `textDocument/documentHighlight` for same-symbol occurrences in one file.
//!
//! Highlights reuse the reference collector scoped to the active module and
//! classify declaration, assignment, and update targets as writes (`kind: 3`)
//! and ordinary identifier reads as reads (`kind: 2`). When the cursor is on
//! an unresolved identifier, identifier tokens with the same spelling are
//! highlighted as a lexical fallback.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::token::Keyword;
use tsp_syntax::{lex, TokenKind};

use crate::handlers::ast_index::ModuleIndex;
use crate::handlers::members::is_word_byte;
use crate::handlers::references;
use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// The LSP `DocumentHighlightKind` values used by this handler.
const KIND_READ: u32 = 2;
const KIND_WRITE: u32 = 3;

/// Handles `textDocument/documentHighlight`.
pub fn document_highlight(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let Some(position) = position_param(params) else {
        return json!([]);
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);

    let mut ranges: Vec<(Span, Range)> = Vec::new();
    let mut writes: Vec<Span> = Vec::new();

    if let Some(search) = references::collect_references_in_file(workspace, uri, position, true) {
        let cache = workspace.index_cache(uri);
        if let Some(model) = workspace.analysis(uri) {
            if let Some(module) = model.modules().iter().find(|module| module.path == path) {
                let index = cache.get(module.source_id, &module.ast);
                collect_write_spans(&index, &search.target, &mut writes);
            }
        }
        for entry in search.entries {
            if entry.path != path {
                continue;
            }
            let span = Span::new(SourceId(0), entry.start, entry.end);
            ranges.push((span, entry.range));
        }
    }

    if ranges.is_empty() {
        fallback_word_highlights(&text, &line_index, offset, &mut ranges);
    }

    ranges.sort_by_key(|(span, _)| (span.start, span.end));
    ranges.dedup_by_key(|(span, _)| (span.start, span.end));
    let highlights: Vec<Value> = ranges
        .into_iter()
        .map(|(span, range)| {
            let is_write = writes
                .iter()
                .any(|write| span.start >= write.start && span.end <= write.end);
            json!({
                "range": range.to_json(),
                "kind": if is_write { KIND_WRITE } else { KIND_READ },
            })
        })
        .collect();
    Value::Array(highlights)
}

fn collect_write_spans(
    index: &ModuleIndex<'_>,
    target: &references::TargetGroup,
    writes: &mut Vec<Span>,
) {
    for entry in &index.decls {
        if target.contains(entry.name_span) {
            writes.push(entry.name_span);
        }
    }
    for site in &index.imports {
        if target.contains(site.specifier.name.span) {
            writes.push(site.specifier.name.span);
        }
        if let Some(alias) = &site.specifier.alias {
            if target.contains(alias.span) {
                writes.push(alias.span);
            }
        }
    }
    writes.extend(index.write_spans.iter().copied());
}

/// Highlights identifier tokens with the same spelling when the semantic
/// target cannot be resolved (for example while the document has syntax
/// errors).
fn fallback_word_highlights(
    text: &str,
    line_index: &LineIndex,
    offset: u32,
    out: &mut Vec<(Span, Range)>,
) {
    let Some(word) = word_at(text, offset) else {
        return;
    };
    let lexed = lex(SourceId(0), text);
    for token in &lexed.tokens {
        let span_text = text
            .get(token.span.start as usize..token.span.end as usize)
            .unwrap_or("");
        let identifier_like = token.kind == TokenKind::Ident
            || (Keyword::parse(span_text).is_some()
                && is_member_property_token(text, token.span.start));
        if identifier_like && span_text == word {
            out.push((token.span, line_index.span_range(text, token.span)));
        }
    }
}

fn is_member_property_token(text: &str, start: u32) -> bool {
    text.get(..start as usize)
        .map(str::trim_end)
        .is_some_and(|before| before.ends_with('.') || before.ends_with("?."))
}

fn word_at(text: &str, offset: u32) -> Option<&str> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = cursor;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    text.get(start..end)
}
