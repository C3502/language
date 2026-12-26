//! `textDocument/selectionRange` returning nested AST spans around a cursor.
//!
//! Each requested position produces a chain from the innermost lexer token
//! through enclosing expressions, statements, blocks, and declarations up to
//! the module root. Candidates are filtered to a strictly nested span chain so
//! the returned ranges grow monotonically outward.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::{lex, Token, TokenKind};

mod spans;
use spans::collect_module_spans;

use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Position};
use crate::workspace::Workspace;

/// Handles `textDocument/selectionRange`.
pub fn selection_range(workspace: &mut Workspace, params: &Value) -> Value {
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

    let mut positions: Vec<Position> = params
        .get("positions")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Position::from_json).collect())
        .unwrap_or_default();
    if positions.is_empty() {
        if let Some(position) = position_param(params) {
            positions.push(position);
        }
    }
    if positions.is_empty() {
        return json!([]);
    }

    let mut ast = None;
    if let Some(model) = workspace.analysis(uri) {
        if let Some(module) = model.modules().iter().find(|module| module.path == path) {
            ast = Some(Arc::clone(&module.ast));
        }
    }
    let mut ast_spans = Vec::new();
    if let Some(ast) = &ast {
        collect_module_spans(ast, &mut ast_spans);
    }
    let tokens = lex(SourceId(0), &text);
    let root = Span::new(SourceId(0), 0, text.len() as u32);

    let responses: Vec<Value> = positions
        .into_iter()
        .map(|position| {
            let offset = line_index.offset(&text, position);
            let mut spans: Vec<Span> = ast_spans
                .iter()
                .copied()
                .filter(|span| span_contains(*span, offset))
                .collect();
            if let Some(token) = token_at(&tokens.tokens, offset) {
                spans.push(token);
            }
            spans.push(root);
            let chain = nested_chain(spans);
            render_chain(&chain, &line_index, &text)
        })
        .collect();
    Value::Array(responses)
}

fn token_at(tokens: &[Token], offset: u32) -> Option<Span> {
    let next = tokens.partition_point(|token| token.span.end <= offset);
    if let Some(token) = tokens.get(next).filter(|token| {
        token.kind != TokenKind::Eof
            && !token.span.is_empty()
            && token.span.start <= offset
            && offset < token.span.end
    }) {
        return Some(token.span);
    }
    tokens[..next]
        .iter()
        .rev()
        .find(|token| token.kind != TokenKind::Eof && token.span.end == offset)
        .map(|token| token.span)
}

fn span_contains(span: Span, offset: u32) -> bool {
    span.start <= offset && offset <= span.end
}

/// Sorts spans from smallest to largest and keeps only a strictly nested chain.
fn nested_chain(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by_key(|span| (span.len(), std::cmp::Reverse(span.start)));
    let mut chain: Vec<Span> = Vec::new();
    for span in spans {
        match chain.last() {
            Some(last) => {
                if span.start <= last.start && span.end >= last.end && span.len() > last.len() {
                    chain.push(span);
                }
            }
            None => chain.push(span),
        }
    }
    chain
}

fn render_chain(chain: &[Span], line_index: &LineIndex, text: &str) -> Value {
    let mut parent = None;
    for span in chain.iter().rev() {
        let mut value = json!({
            "range": line_index.span_range(text, *span).to_json(),
        });
        if let Some(parent) = parent {
            value["parent"] = parent;
        }
        parent = Some(value);
    }
    parent.unwrap_or(Value::Null)
}
