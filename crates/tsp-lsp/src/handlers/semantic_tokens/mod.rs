//! Delta-encoded semantic tokens for TSP documents.
//!
//! The legend exposes only semantic-level token types: namespaces, nominal
//! types, type parameters, parameters, variables, properties, enum members,
//! functions, methods, macros, and decorators. Keywords, literals, and
//! operators are deliberately left to TextMate so their fine-grained scopes
//! are not flattened by coarse semantic tokens. [`classify`] resolves each
//! identifier through the semantic model, syntax index, member resolution,
//! and the optional macro-expanded model.
//!
//! Besides `semanticTokens/full`, the handler supports range requests and
//! per-document `resultId` delta diffing. Deltas are computed in whole
//! five-field token chunks so an edit never splits a token.

mod classify;

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Value};
use tsp_syntax::{lex, TokenKind};

use crate::handlers::uri_param;
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

use classify::{Classifier, ClassifierInput, LexToken};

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

/// Previous full-result data cached per document for delta requests.
#[derive(Default)]
pub struct SemanticTokensStore {
    documents: HashMap<String, StoredTokens>,
    next_id: u64,
}

struct StoredTokens {
    result_id: String,
    revision: (u64, u64),
    data: Vec<u32>,
    raw: Vec<RawToken>,
}

impl SemanticTokensStore {
    /// Creates an empty token store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops cached results for a closed document.
    pub fn remove(&mut self, uri: &str) {
        self.documents.remove(uri);
    }

    fn store(&mut self, uri: &str, revision: (u64, u64), raw: Vec<RawToken>) -> String {
        let Some(data) = encode_tokens(Some(raw.clone())) else {
            return String::new();
        };
        let result_id = self
            .documents
            .get(uri)
            .filter(|stored| stored.revision == revision)
            .map(|stored| stored.result_id.clone())
            .unwrap_or_else(|| {
                self.next_id = self.next_id.wrapping_add(1);
                format!("tsp-tokens-{}", self.next_id)
            });
        self.documents.insert(
            uri.to_string(),
            StoredTokens {
                result_id: result_id.clone(),
                revision,
                data,
                raw,
            },
        );
        result_id
    }
}

/// One classified token before delta encoding.
#[derive(Clone)]
struct RawToken {
    start: Position,
    length: u32,
    token_type: u32,
    modifiers: u32,
}

/// Handles `textDocument/semanticTokens/full`.
pub fn semantic_tokens_full(
    workspace: &mut Workspace,
    store: &mut SemanticTokensStore,
    params: &Value,
) -> Value {
    let Some(uri) = uri_param(params) else {
        return empty_full();
    };
    if workspace.is_desynchronized(uri) {
        return Value::Null;
    }
    let Some(revision) = workspace.semantic_revision(uri) else {
        return empty_full();
    };
    if let Some(stored) = store
        .documents
        .get(uri)
        .filter(|stored| stored.revision == revision)
    {
        return json!({
            "resultId": stored.result_id,
            "data": stored.data,
        });
    }
    let Some(raw) = compute_tokens(workspace, uri) else {
        return empty_full();
    };
    let result_id = store.store(uri, revision, raw);
    let Some(stored) = store.documents.get(uri) else {
        return empty_full();
    };
    json!({
        "resultId": result_id,
        "data": stored.data,
    })
}

/// Handles `textDocument/semanticTokens/range`.
pub fn semantic_tokens_range(
    workspace: &mut Workspace,
    store: &mut SemanticTokensStore,
    params: &Value,
) -> Value {
    let Some(uri) = uri_param(params) else {
        return empty();
    };
    if workspace.is_desynchronized(uri) {
        return Value::Null;
    }
    let Some(range) = range_param(params) else {
        return empty();
    };
    let Some(revision) = workspace.semantic_revision(uri) else {
        return empty();
    };
    if !store
        .documents
        .get(uri)
        .is_some_and(|stored| stored.revision == revision)
    {
        let Some(raw) = compute_tokens(workspace, uri) else {
            return empty();
        };
        store.store(uri, revision, raw);
    }
    let Some(stored) = store.documents.get(uri) else {
        return empty();
    };
    let filtered: Vec<RawToken> = stored
        .raw
        .iter()
        .filter(|token| {
            let end = Position::new(token.start.line, token.start.character + token.length);
            position_key(token.start) >= position_key(range.start)
                && position_key(end) <= position_key(range.end)
        })
        .cloned()
        .collect();
    let data = encode_tokens(Some(filtered)).unwrap_or_default();
    json!({ "data": data })
}

/// Handles `textDocument/semanticTokens/full/delta`.
pub fn semantic_tokens_delta(
    workspace: &mut Workspace,
    store: &mut SemanticTokensStore,
    params: &Value,
) -> Value {
    let Some(uri) = uri_param(params) else {
        return empty_full();
    };
    if workspace.is_desynchronized(uri) {
        return Value::Null;
    }
    let previous_id = params
        .get("previousResultId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(revision) = workspace.semantic_revision(uri) else {
        return empty_full();
    };
    let previous = previous_id.and_then(|previous_id| {
        store
            .documents
            .get(uri)
            .filter(|stored| stored.result_id == previous_id)
            .map(|stored| stored.data.clone())
    });
    if !store
        .documents
        .get(uri)
        .is_some_and(|stored| stored.revision == revision)
    {
        let Some(raw) = compute_tokens(workspace, uri) else {
            return empty_full();
        };
        store.store(uri, revision, raw);
    }
    let Some(current) = store.documents.get(uri) else {
        return empty_full();
    };
    let new_id = current.result_id.clone();
    let data = current.data.clone();
    match previous {
        Some(previous) => {
            let edits = diff_edits(&previous, &data);
            json!({
                "resultId": new_id,
                "edits": edits,
            })
        }
        None => json!({
            "resultId": new_id,
            "data": data,
        }),
    }
}

fn compute_tokens(workspace: &mut Workspace, uri: &str) -> Option<Vec<RawToken>> {
    if workspace.is_cancelled() {
        return None;
    }
    let cancellation = workspace.cancellation_flag();
    let path = workspace.path(uri).map(str::to_string)?;
    let is_stdlib_doc = crate::stdlib::is_stdlib_file(workspace.stdlib_dir(), &path);
    let text = workspace.text_arc(uri)?;
    let cached_line_index = workspace.line_index_arc(uri);
    let cache = workspace.index_cache(uri);
    let (model, expanded) = workspace.analysis_with_expanded(uri)?;
    let module = model.modules().iter().find(|module| module.path == path)?;
    let source_id = module.source_id;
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
    let classifier = Classifier::new(ClassifierInput {
        model,
        expanded,
        cache: &cache,
        index: &index,
        module_id: module.id,
        source_id,
        is_stdlib_doc,
        path: &path,
        text: &text,
        tokens: &tokens,
    });

    let line_index = cached_line_index.unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let mut raw_tokens = Vec::new();
    for (position, token) in tokens.iter().enumerate() {
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return None;
        }
        let Some(class) = classifier.classify(position) else {
            continue;
        };
        let start = line_index.position(&text, token.span.start);
        let end = line_index.position(&text, token.span.end);
        if start.line != end.line || end.character <= start.character {
            continue;
        }
        raw_tokens.push(RawToken {
            start,
            length: end.character - start.character,
            token_type: class.token_type,
            modifiers: class.modifiers,
        });
    }
    raw_tokens.sort_by_key(|token| (token.start.line, token.start.character));
    Some(raw_tokens)
}

fn encode_tokens(tokens: Option<Vec<RawToken>>) -> Option<Vec<u32>> {
    let tokens = tokens?;
    let mut data = Vec::with_capacity(tokens.len() * 5);
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;
    for token in tokens {
        if token.start.line < prev_line
            || (token.start.line == prev_line && token.start.character < prev_start)
        {
            continue;
        }
        let delta_line = token.start.line - prev_line;
        let delta_start = if delta_line == 0 {
            token.start.character - prev_start
        } else {
            token.start.character
        };
        data.extend([
            delta_line,
            delta_start,
            token.length,
            token.token_type,
            token.modifiers,
        ]);
        prev_line = token.start.line;
        prev_start = token.start.character;
    }
    Some(data)
}

/// Computes token-aligned delta edits between two flat data arrays.
fn diff_edits(previous: &[u32], current: &[u32]) -> Vec<Value> {
    let old_tokens = previous.len() / 5;
    let new_tokens = current.len() / 5;
    let mut prefix = 0usize;
    while prefix < old_tokens.min(new_tokens)
        && previous[prefix * 5..prefix * 5 + 5] == current[prefix * 5..prefix * 5 + 5]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix
        < old_tokens
            .saturating_sub(prefix)
            .min(new_tokens.saturating_sub(prefix))
    {
        let old_index = old_tokens - 1 - suffix;
        let new_index = new_tokens - 1 - suffix;
        if previous[old_index * 5..old_index * 5 + 5] != current[new_index * 5..new_index * 5 + 5] {
            break;
        }
        suffix += 1;
    }
    let old_mid_start = prefix * 5;
    let old_mid_end = (old_tokens - suffix) * 5;
    let new_mid_start = prefix * 5;
    let new_mid_end = (new_tokens - suffix) * 5;
    if old_mid_start == old_mid_end && new_mid_start == new_mid_end {
        return Vec::new();
    }
    let mut edit = json!({
        "start": old_mid_start,
        "deleteCount": old_mid_end - old_mid_start,
    });
    if new_mid_end > new_mid_start {
        edit["data"] = json!(current[new_mid_start..new_mid_end]);
    }
    vec![edit]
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

fn empty() -> Value {
    json!({ "data": [] })
}

fn empty_full() -> Value {
    json!({ "resultId": Value::Null, "data": [] })
}
