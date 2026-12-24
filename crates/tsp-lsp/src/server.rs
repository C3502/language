//! JSON-RPC request routing for the TSP language server.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

use crate::handlers::{completion, diagnostics, navigation, symbols};
use crate::protocol::{read_message, write_message};
use crate::workspace::Workspace;

/// Stateful LSP server that routes JSON-RPC messages to semantic handlers.
pub struct LspServer {
    workspace: Workspace,
    shutdown_requested: bool,
    exit_requested: bool,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    /// Creates a server with an empty workspace.
    pub fn new() -> Self {
        Self {
            workspace: Workspace::new(),
            shutdown_requested: false,
            exit_requested: false,
        }
    }

    /// Returns the workspace backing this server.
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Returns the mutable workspace backing this server.
    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    /// Runs the framing loop over any reader/writer pair.
    ///
    /// Returns `Ok(true)` when the client completed a clean `shutdown` then
    /// `exit` handshake.
    pub fn run<R: BufRead, W: Write>(&mut self, mut reader: R, mut writer: W) -> io::Result<bool> {
        while let Some(message) = read_message(&mut reader)? {
            for response in self.handle_message(message) {
                write_message(&mut writer, &response)?;
            }
            if self.exit_requested {
                break;
            }
        }
        Ok(self.shutdown_requested)
    }

    /// Handles one JSON-RPC message and returns the messages to send back.
    pub fn handle_message(&mut self, message: Value) -> Vec<Value> {
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Vec::new();
        };
        let method = method.to_string();
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        match method.as_str() {
            "initialize" => respond(id, initialize_result()),
            "initialized" => Vec::new(),
            "shutdown" => {
                self.shutdown_requested = true;
                respond(id, Value::Null)
            }
            "exit" => {
                self.exit_requested = true;
                Vec::new()
            }
            "textDocument/didOpen" => self.did_open(&params),
            "textDocument/didChange" => self.did_change(&params),
            "textDocument/didClose" => self.did_close(&params),
            "textDocument/didSave" => self.did_save(&params),
            "tsp/setVirtualFile" => {
                let result = match (
                    params.get("uri").and_then(Value::as_str),
                    params.get("source").and_then(Value::as_str),
                ) {
                    (Some(uri), Some(source)) => self.workspace.set_virtual(uri, source),
                    _ => false,
                };
                respond(id, json!(result))
            }
            "tsp/removeVirtualFile" => {
                let result = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .is_some_and(|uri| self.workspace.remove_virtual(uri));
                respond(id, json!(result))
            }
            "textDocument/hover" => respond(id, navigation::hover(&mut self.workspace, &params)),
            "textDocument/definition" => {
                respond(id, navigation::definition(&mut self.workspace, &params))
            }
            "textDocument/completion" => {
                respond(id, completion::completion(&mut self.workspace, &params))
            }
            "textDocument/documentSymbol" => {
                respond(id, symbols::document_symbol(&mut self.workspace, &params))
            }
            "textDocument/semanticTokens/full" => respond(
                id,
                symbols::semantic_tokens_full(&mut self.workspace, &params),
            ),
            _ => {
                if id.is_some() {
                    error_response(id, -32601, "method not found")
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn did_open(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let Some(text) = params.pointer("/textDocument/text").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.workspace.open(uri, text);
        vec![diagnostics::publish_diagnostics(&mut self.workspace, uri)]
    }

    fn did_change(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let text = params
            .get("contentChanges")
            .and_then(Value::as_array)
            .and_then(|changes| changes.last())
            .and_then(|change| change.get("text"))
            .and_then(Value::as_str);
        if let Some(text) = text {
            if !self.workspace.change(uri, text) {
                self.workspace.open(uri, text);
            }
        }
        vec![diagnostics::publish_diagnostics(&mut self.workspace, uri)]
    }

    fn did_close(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.workspace.close(uri);
        vec![diagnostics::publish_empty(uri)]
    }

    fn did_save(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        if let Some(text) = params.get("text").and_then(Value::as_str) {
            if !self.workspace.change(uri, text) {
                self.workspace.open(uri, text);
            }
        }
        vec![diagnostics::publish_diagnostics(&mut self.workspace, uri)]
    }
}

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": 1,
            "hoverProvider": true,
            "definitionProvider": true,
            "completionProvider": {
                "triggerCharacters": ["."],
            },
            "documentSymbolProvider": true,
            "semanticTokensProvider": {
                "legend": {
                    "tokenTypes": symbols::TOKEN_TYPES,
                    "tokenModifiers": [],
                },
                "full": true,
            },
        },
        "serverInfo": {
            "name": "tsp-lsp",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

fn respond(id: Option<Value>, result: Value) -> Vec<Value> {
    let Some(id) = id else {
        return Vec::new();
    };
    vec![json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })]
}

fn error_response(id: Option<Value>, code: i64, message: &str) -> Vec<Value> {
    let Some(id) = id else {
        return Vec::new();
    };
    vec![json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        },
    })]
}
