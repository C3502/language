//! Delta-encoded semantic tokens for TSP documents.
//!
//! The legend exposes only semantic-level token types: namespaces, nominal
//! types, type parameters, parameters, variables, properties, enum members,
//! functions, methods, macros, and decorators. Keywords, literals, and
//! operators are deliberately left to TextMate so their fine-grained scopes
//! are not flattened by coarse semantic tokens. [`classify`] resolves each
//! identifier through the semantic model, syntax index, member resolution,
//! and the optional macro-expanded model.

mod classify;

use serde_json::{json, Value};
use tsp_syntax::{lex, TokenKind};

use crate::handlers::ast_index::ModuleIndexCache;
use crate::handlers::uri_param;
use crate::position::LineIndex;
use crate::workspace::Workspace;

use classify::{Classifier, LexToken};

/// Semantic token legend: token types.
pub const TOKEN_TYPES: &[&str] = &[
    "namespace",
    "type",
    "class",
    "enum",
    "interface",
    "typeParameter",
    "parameter",
    "variable",
    "property",
    "enumMember",
    "function",
    "method",
    "macro",
    "decorator",
];

/// Semantic token legend: token modifiers.
pub const TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "readonly",
    "static",
    "async",
    "defaultLibrary",
];

/// Handles `textDocument/semanticTokens/full`.
pub fn semantic_tokens_full(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return empty();
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return empty();
    };
    let is_stdlib_doc = crate::stdlib::is_stdlib_file(workspace.stdlib_dir(), &path);
    let Some(text) = workspace.text(uri).map(str::to_string) else {
        return empty();
    };
    let cached_line_index = workspace.line_index(uri).cloned();
    let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
        return empty();
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return empty();
    };
    let source_id = module.source_id;
    let cache = ModuleIndexCache::new();
    let index = cache.get(source_id, &module.ast);
    let lexed = lex(source_id, &text);
    let tokens: Vec<LexToken> = lexed
        .tokens
        .iter()
        .take_while(|token| token.kind != TokenKind::Eof)
        .map(|token| LexToken {
            kind: token.kind,
            span: token.span,
        })
        .collect();
    let classifier = Classifier::new(
        model,
        expanded,
        &cache,
        &index,
        module.id,
        source_id,
        is_stdlib_doc,
        &path,
        &text,
        &tokens,
    );

    let line_index = cached_line_index.unwrap_or_else(|| LineIndex::new(&text));
    let mut data = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;
    for (position, token) in tokens.iter().enumerate() {
        let Some(class) = classifier.classify(position) else {
            continue;
        };
        let start = line_index.position(&text, token.span.start);
        let end = line_index.position(&text, token.span.end);
        if start.line != end.line || end.character <= start.character {
            continue;
        }
        if start.line < prev_line || (start.line == prev_line && start.character < prev_start) {
            continue;
        }
        let delta_line = start.line - prev_line;
        let delta_start = if delta_line == 0 {
            start.character - prev_start
        } else {
            start.character
        };
        data.extend([
            delta_line,
            delta_start,
            end.character - start.character,
            class.token_type,
            class.modifiers,
        ]);
        prev_line = start.line;
        prev_start = start.character;
    }
    json!({ "data": data })
}

fn empty() -> Value {
    json!({ "data": [] })
}
