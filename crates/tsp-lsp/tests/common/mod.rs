//! Shared helpers for the end-to-end LSP integration tests.
//!
//! Wraps JSON-RPC request/notification plumbing, LSP position arithmetic, and
//! semantic-token decoding so each test file can focus on assertions.

#![allow(dead_code)]

use std::path::PathBuf;

use serde_json::{json, Value};
use tsp_lsp::handlers::semantic_tokens::{TOKEN_MODIFIERS, TOKEN_TYPES};
use tsp_lsp::position::LineIndex;
use tsp_lsp::LspServer;

pub fn repo_root() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("canonical repository root")
}

pub fn repo_stdlib() -> PathBuf {
    std::fs::canonicalize(repo_root().join("stdlib")).expect("canonical stdlib directory")
}

pub fn initialize(server: &mut LspServer) -> Value {
    initialize_with_options(server, Value::Null)
}

pub fn initialize_with_options(server: &mut LspServer, options: Value) -> Value {
    let messages = server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "processId": null,
            "rootUri": null,
            "capabilities": {},
            "initializationOptions": options,
        },
    }));
    let response = messages.first().cloned().expect("initialize response");
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
    );
    response["result"].clone()
}

pub fn notify(server: &mut LspServer, method: &str, params: Value) -> Vec<Value> {
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    }))
}

pub fn server_with_stdlib() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    server
}

pub fn request(server: &mut LspServer, id: u64, method: &str, params: Value) -> Value {
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .into_iter()
        .find(|message| message.get("id").is_some())
        .and_then(|message| message.get("result").cloned())
        .unwrap_or(Value::Null)
}

pub fn open(server: &mut LspServer, uri: &str, text: &str) -> Vec<Value> {
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "tsp",
                    "version": 1,
                    "text": text,
                },
            },
        }))
        .into_iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .and_then(|message| message["params"]["diagnostics"].as_array().cloned())
        .expect("publishDiagnostics notification")
}

pub fn position_at(text: &str, index: usize) -> Value {
    let prefix = &text[..index];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |position| position + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    json!({ "line": line, "character": character })
}

pub fn position_in(text: &str, context: &str, needle: &str) -> Value {
    let base = text
        .find(context)
        .unwrap_or_else(|| panic!("context `{context}` not found"));
    let inner = context
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not in `{context}`"));
    position_at(text, base + inner)
}

pub fn line_of(text: &str, needle: &str) -> u32 {
    let index = text
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not found"));
    text[..index].matches('\n').count() as u32
}

#[derive(Debug)]
pub struct DecodedToken {
    pub line: u32,
    pub text: String,
    pub token_type: &'static str,
    pub modifiers: Vec<&'static str>,
}

pub fn decode_tokens(text: &str, data: &[u64]) -> Vec<DecodedToken> {
    let line_index = LineIndex::new(text);
    let mut tokens = Vec::new();
    let mut line = 0u64;
    let mut start = 0u64;
    for chunk in data.chunks(5) {
        assert_eq!(chunk.len(), 5, "semantic token must have five fields");
        line += chunk[0];
        start = if chunk[0] == 0 {
            start + chunk[1]
        } else {
            chunk[1]
        };
        let from = line_index.offset(
            text,
            tsp_lsp::position::Position::new(line as u32, start as u32),
        ) as usize;
        let to = line_index.offset(
            text,
            tsp_lsp::position::Position::new(line as u32, (start + chunk[2]) as u32),
        ) as usize;
        let modifiers = (0..TOKEN_MODIFIERS.len())
            .filter(|bit| chunk[4] & (1 << bit) != 0)
            .map(|bit| TOKEN_MODIFIERS[bit])
            .collect();
        tokens.push(DecodedToken {
            line: line as u32,
            text: text[from..to].to_string(),
            token_type: TOKEN_TYPES[chunk[3] as usize],
            modifiers,
        });
    }
    tokens
}

pub fn semantic_tokens(server: &mut LspServer, uri: &str, text: &str) -> Vec<DecodedToken> {
    let response = request(
        server,
        2,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    );
    let data: Vec<u64> = response["data"]
        .as_array()
        .expect("token data")
        .iter()
        .map(|value| value.as_u64().expect("u32 token value"))
        .collect();
    decode_tokens(text, &data)
}

pub fn tokens_on_line<'a>(
    tokens: &'a [DecodedToken],
    line: u32,
    word: &str,
) -> Vec<&'a DecodedToken> {
    tokens
        .iter()
        .filter(|token| token.line == line && token.text == word)
        .collect()
}

pub fn assert_token(
    tokens: &[DecodedToken],
    line: u32,
    word: &str,
    kind: &str,
    modifier: Option<&str>,
) {
    let found = tokens_on_line(tokens, line, word);
    assert!(!found.is_empty(), "no `{word}` token on line {line}");
    assert!(
        found.iter().any(|token| token.token_type == kind
            && modifier.is_none_or(|expected| token.modifiers.contains(&expected))),
        "expected `{word}` on line {line} to be `{kind}` with {modifier:?}, got {:?}",
        found
            .iter()
            .map(|token| (token.token_type, token.modifiers.clone()))
            .collect::<Vec<_>>()
    );
}

pub fn completion_labels(server: &mut LspServer, uri: &str, position: Value) -> Vec<String> {
    let response = request(
        server,
        3,
        "textDocument/completion",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    );
    response["items"]
        .as_array()
        .expect("completion items")
        .iter()
        .filter_map(|item| item["label"].as_str().map(str::to_string))
        .collect()
}

pub fn hover(server: &mut LspServer, uri: &str, position: Value) -> Value {
    request(
        server,
        4,
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    )
}

pub fn definition(server: &mut LspServer, uri: &str, position: Value) -> Value {
    request(
        server,
        5,
        "textDocument/definition",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    )
}
