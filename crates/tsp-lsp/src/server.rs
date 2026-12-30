//! JSON-RPC request routing for the TSP language server.

use std::collections::{HashSet, VecDeque};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tsp_sema::{ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget};

use crate::handlers::{
    code_action, completion, diagnostics, folding, highlight, inlay_hint, navigation, references,
    rename, selection, semantic_tokens, signature_help, symbols, type_definition, workspace_symbol,
};
use crate::position::{uri_to_path, LineIndex, Position, Range};
use crate::protocol::{read_frame, write_message, Frame};
use crate::stdlib;
use crate::workspace::{is_manifest_path, Workspace};

const MAX_PENDING_CANCELLATIONS: usize = 1024;

#[derive(Default)]
struct BoundedTombstones {
    set: HashSet<String>,
    order: VecDeque<String>,
}
impl BoundedTombstones {
    fn insert(&mut self, key: String) {
        if self.set.contains(&key) {
            return;
        }
        if self.set.len() >= MAX_PENDING_CANCELLATIONS {
            while let Some(oldest) = self.order.pop_front() {
                if self.set.remove(&oldest) {
                    break;
                }
            }
        }
        self.set.insert(key.clone());
        self.order.push_back(key);
    }
    fn remove(&mut self, key: &str) -> bool {
        let removed = self.set.remove(key);
        if removed {
            self.order.retain(|item| item != key);
        }
        removed
    }
}

/// Stateful LSP server that routes JSON-RPC messages to semantic handlers.
pub struct LspServer {
    workspace: Workspace,
    default_target: CompilationTarget,
    semantic_tokens: semantic_tokens::SemanticTokensStore,
    client_document_changes: bool,
    shutdown_requested: bool,
    exit_requested: bool,
    cancelled_requests: BoundedTombstones,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    /// Creates a server with an empty workspace.
    pub fn new() -> Self {
        Self::with_stdlib_dir(None)
    }

    /// Creates a server whose workspace knows a local standard-library dir.
    pub fn with_stdlib_dir(stdlib_dir: Option<std::path::PathBuf>) -> Self {
        let workspace = Workspace::with_stdlib_dir(stdlib_dir);
        let default_target = workspace.target();
        Self {
            workspace,
            default_target,
            semantic_tokens: semantic_tokens::SemanticTokensStore::new(),
            client_document_changes: false,
            shutdown_requested: false,
            exit_requested: false,
            cancelled_requests: BoundedTombstones::default(),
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
    pub fn run<R: BufRead + Send + 'static, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> io::Result<bool> {
        #[derive(Default)]
        struct Tracker {
            active: std::collections::HashMap<String, Arc<AtomicBool>>,
            pending: BoundedTombstones,
        }
        enum Event {
            Frame(Frame),
            Request(Value, Arc<AtomicBool>),
            FramingError(String),
            ReaderFinished,
        }
        let tracker = Arc::new(Mutex::new(Tracker::default()));
        let (sender, receiver) = mpsc::channel::<Event>();
        let reader_tracker = Arc::clone(&tracker);
        let reader_handle = std::thread::spawn(move || {
            loop {
                match read_frame(&mut reader) {
                    Ok(None) => break,
                    Ok(Some(Frame::ParseError(error))) => {
                        let _ = sender.send(Event::Frame(Frame::ParseError(error)));
                    }
                    Ok(Some(Frame::Message(message))) => {
                        if message.get("method").and_then(Value::as_str) == Some("$/cancelRequest")
                        {
                            if let Some(id) = message.pointer("/params/id") {
                                let key = cancel_key(id);
                                let mut state = reader_tracker.lock().unwrap();
                                if let Some(token) = state.active.get(&key) {
                                    // The request is already executing on the main
                                    // loop, so signal it directly from the reader.
                                    token.store(true, Ordering::Relaxed);
                                } else {
                                    state.pending.insert(key);
                                }
                            }
                            continue;
                        }
                        let flag = message.get("id").map(|id| {
                            let key = cancel_key(id);
                            let token = Arc::new(AtomicBool::new(false));
                            let mut state = reader_tracker.lock().unwrap();
                            if state.pending.remove(&key) {
                                token.store(true, Ordering::Relaxed);
                            }
                            state.active.insert(key, Arc::clone(&token));
                            token
                        });
                        let _ = match flag {
                            Some(token) => sender.send(Event::Request(message, token)),
                            None => sender.send(Event::Frame(Frame::Message(message))),
                        };
                    }
                    Err(error) => {
                        let _ = sender.send(Event::FramingError(error.to_string()));
                        break;
                    }
                }
            }
            let _ = sender.send(Event::ReaderFinished);
        });

        let mut reader_finished = false;
        let mut reader_should_finish = false;
        let mut run_result = Ok(());
        while let Ok(event) = receiver.recv() {
            match event {
                Event::FramingError(error) => {
                    reader_should_finish = true;
                    if let Err(write_error) = write_message(
                        &mut writer,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": null,
                            "error": {
                                "code": -32700,
                                "message": error,
                            },
                        }),
                    ) {
                        run_result = Err(write_error);
                    }
                    break;
                }
                Event::Frame(Frame::ParseError(error)) => {
                    if let Err(write_error) = write_message(
                        &mut writer,
                        &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":error}}),
                    ) {
                        run_result = Err(write_error);
                        reader_should_finish = true;
                        break;
                    }
                }
                Event::Frame(Frame::Message(message)) => {
                    for response in self.handle_message(message) {
                        if let Err(write_error) = write_message(&mut writer, &response) {
                            run_result = Err(write_error);
                            reader_should_finish = true;
                            break;
                        }
                    }
                }
                Event::Request(message, token) => {
                    let id = message.get("id").cloned();
                    let responses = self.handle_running_request(message, Arc::clone(&token));
                    if let Some(id) = &id {
                        let mut state = tracker.lock().unwrap();
                        state.active.remove(&cancel_key(id));
                    }
                    for response in responses {
                        if let Err(write_error) = write_message(&mut writer, &response) {
                            run_result = Err(write_error);
                            reader_should_finish = true;
                            break;
                        }
                    }
                }
                Event::ReaderFinished => {
                    reader_finished = true;
                    reader_should_finish = true;
                    break;
                }
            }
            if self.exit_requested {
                reader_should_finish = true;
                break;
            }
            if run_result.is_err() {
                reader_should_finish = true;
                break;
            }
        }
        if reader_should_finish && !reader_finished {
            // Do not block shutdown waiting for an externally-owned stream
            // that may still be blocked in read_frame.
            while !reader_handle.is_finished() {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(Event::ReaderFinished) => {
                        reader_finished = true;
                        break;
                    }
                    Ok(Event::FramingError(_)) | Ok(Event::Frame(_)) | Ok(Event::Request(_, _)) => {
                    }
                    Err(mpsc::RecvTimeoutError::Timeout)
                    | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        if reader_finished || reader_handle.is_finished() {
            let _ = reader_handle.join();
        }
        run_result.map(|()| self.shutdown_requested)
    }

    /// Handles one JSON-RPC message and returns the messages to send back.
    pub fn handle_message(&mut self, message: Value) -> Vec<Value> {
        let id = message.get("id").cloned();
        let Some(key) = id.as_ref().map(cancel_key) else {
            return self.dispatch_message(message, None);
        };
        if self.cancelled_requests.remove(&key) {
            return error_response(id, -32800, "request cancelled");
        }
        let token = Arc::new(AtomicBool::new(false));
        self.dispatch_message(message, Some(token))
    }

    fn handle_running_request(&mut self, message: Value, token: Arc<AtomicBool>) -> Vec<Value> {
        let id = message.get("id").cloned();
        if token.load(Ordering::Relaxed) {
            return error_response(id, -32800, "request cancelled");
        }
        let responses = self.dispatch_message(message, Some(Arc::clone(&token)));
        if token.load(Ordering::Relaxed) {
            error_response(id, -32800, "request cancelled")
        } else {
            responses
        }
    }

    fn dispatch_message(&mut self, message: Value, token: Option<Arc<AtomicBool>>) -> Vec<Value> {
        let id = message.get("id").cloned();
        let request_key = id.as_ref().map(cancel_key);
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Vec::new();
        };
        let method = method.to_string();
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        if self.shutdown_requested {
            if method == "exit" && request_key.is_none() {
                self.exit_requested = true;
                return Vec::new();
            }
            if request_key.is_some() {
                return error_response(id, -32600, "server is shutting down");
            }
            return Vec::new();
        }

        if method == "$/cancelRequest" {
            if let Some(cancelled) = params.get("id") {
                self.cancelled_requests.insert(cancel_key(cancelled));
            }
            return Vec::new();
        }
        if token.is_some() {
            if let Some(request_key) = &request_key {
                if self.cancelled_requests.remove(request_key) {
                    return error_response(id, -32800, "request cancelled");
                }
            }
        }

        let previous_cancellation = self.workspace.replace_cancellation(token);
        let responses = self.dispatch_with_guards(id, request_key, method, params);
        self.workspace.replace_cancellation(previous_cancellation);
        responses
    }

    fn dispatch_with_guards(
        &mut self,
        id: Option<Value>,
        request_key: Option<String>,
        method: String,
        params: Value,
    ) -> Vec<Value> {
        let blocked = self.target_is_desynchronized(&params);
        if blocked {
            if matches!(
                method.as_str(),
                "textDocument/hover"
                    | "textDocument/definition"
                    | "textDocument/implementation"
                    | "textDocument/typeDefinition"
                    | "textDocument/references"
                    | "textDocument/completion"
                    | "textDocument/signatureHelp"
                    | "textDocument/inlayHint"
                    | "textDocument/documentSymbol"
                    | "textDocument/foldingRange"
                    | "textDocument/selectionRange"
                    | "textDocument/documentHighlight"
                    | "textDocument/semanticTokens/full"
                    | "textDocument/semanticTokens/range"
                    | "textDocument/semanticTokens/full/delta"
                    | "textDocument/prepareRename"
                    | "textDocument/codeAction"
            ) {
                return respond(id, Value::Null);
            }
            if method == "textDocument/rename" {
                return error_response(
                    id,
                    -32602,
                    "cannot rename a desynchronized document; apply a full-text sync first",
                );
            }
        }
        let responses = match method.as_str() {
            "initialize" => {
                self.apply_initialize_roots(&params);
                self.client_document_changes = params
                    .pointer("/capabilities/workspace/workspaceEdit/documentChanges")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.apply_target_settings(&params);
                respond(id, initialize_result())
            }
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
            "workspace/didChangeWatchedFiles" => self.did_change_watched_files(&params),
            "workspace/didChangeConfiguration" => {
                self.apply_target_settings(&params);
                self.republish_open_diagnostics()
            }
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
            "textDocument/implementation" => {
                respond(id, navigation::implementation(&mut self.workspace, &params))
            }
            "textDocument/completion" => {
                respond(id, completion::completion(&mut self.workspace, &params))
            }
            "textDocument/documentSymbol" => {
                respond(id, symbols::document_symbol(&mut self.workspace, &params))
            }
            "textDocument/semanticTokens/full" => respond(
                id,
                semantic_tokens::semantic_tokens_full(
                    &mut self.workspace,
                    &mut self.semantic_tokens,
                    &params,
                ),
            ),
            "textDocument/semanticTokens/range" => respond(
                id,
                semantic_tokens::semantic_tokens_range(
                    &mut self.workspace,
                    &mut self.semantic_tokens,
                    &params,
                ),
            ),
            "textDocument/semanticTokens/full/delta" => respond(
                id,
                semantic_tokens::semantic_tokens_delta(
                    &mut self.workspace,
                    &mut self.semantic_tokens,
                    &params,
                ),
            ),
            "textDocument/documentHighlight" => respond(
                id,
                highlight::document_highlight(&mut self.workspace, &params),
            ),
            "textDocument/foldingRange" => {
                respond(id, folding::folding_range(&mut self.workspace, &params))
            }
            "textDocument/selectionRange" => {
                respond(id, selection::selection_range(&mut self.workspace, &params))
            }
            "textDocument/typeDefinition" => respond(
                id,
                type_definition::type_definition(&mut self.workspace, &params),
            ),
            "workspace/symbol" => respond(
                id,
                workspace_symbol::workspace_symbol(&mut self.workspace, &params),
            ),
            "textDocument/inlayHint" => {
                respond(id, inlay_hint::inlay_hint(&mut self.workspace, &params))
            }
            "textDocument/signatureHelp" => respond(
                id,
                signature_help::signature_help(&mut self.workspace, &params),
            ),
            "textDocument/references" => {
                respond(id, references::references(&mut self.workspace, &params))
            }
            "textDocument/prepareRename" => {
                respond(id, rename::prepare_rename(&mut self.workspace, &params))
            }
            "textDocument/rename" => match rename::rename_with_document_changes(
                &mut self.workspace,
                &params,
                self.client_document_changes,
            ) {
                Ok(result) => respond(id, result),
                Err(message) => error_response(id, -32602, &message),
            },
            "textDocument/codeAction" => {
                respond(id, code_action::code_action(&mut self.workspace, &params))
            }
            _ => {
                if id.is_some() {
                    error_response(id, -32601, "method not found")
                } else {
                    Vec::new()
                }
            }
        };
        let mut responses = responses;
        if self.workspace.take_discovery_truncation_notice() {
            responses.push(json!({
                "jsonrpc": "2.0",
                "method": "window/logMessage",
                "params": {
                    "type": 3,
                    "message": "TSP workspace discovery reached its file or directory-depth limit; results may be incomplete."
                }
            }));
        }
        if let Some(request_key) = &request_key {
            self.cancelled_requests.remove(request_key);
        }
        responses
    }

    fn republish_open_diagnostics(&mut self) -> Vec<Value> {
        self.workspace
            .open_uris()
            .iter()
            .filter(|uri| uri_to_path(uri).ends_with(".tsp"))
            .filter_map(|uri| diagnostics::publish_diagnostics(&mut self.workspace, uri))
            .collect()
    }

    fn apply_target_settings(&mut self, value: &Value) {
        apply_target_settings(&mut self.workspace, self.default_target, value);
    }

    fn target_is_desynchronized(&self, params: &Value) -> bool {
        params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .is_some_and(|uri| self.workspace.is_desynchronized(uri))
    }

    /// Records `rootUri` / `workspaceFolders` and probes them for a local
    /// `stdlib` directory when no explicit directory was configured.
    fn apply_initialize_roots(&mut self, params: &Value) {
        let mut roots = Vec::new();
        if let Some(root_uri) = params.get("rootUri").and_then(Value::as_str) {
            roots.push(uri_to_path(root_uri));
        }
        if let Some(root_path) = params.get("rootPath").and_then(Value::as_str) {
            roots.push(root_path.to_string());
        }
        if let Some(folders) = params.get("workspaceFolders").and_then(Value::as_array) {
            for folder in folders {
                if let Some(uri) = folder.get("uri").and_then(Value::as_str) {
                    roots.push(uri_to_path(uri));
                }
            }
        }
        self.workspace
            .set_roots(roots.iter().map(std::path::PathBuf::from).collect());
        if self.workspace.stdlib_dir().is_some() {
            return;
        }
        for root in roots {
            if let Some(dir) = stdlib::probe_root_dir(Path::new(&root)) {
                self.workspace.set_stdlib_dir(Some(dir));
                return;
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
        let version = params
            .pointer("/textDocument/version")
            .and_then(Value::as_i64);
        self.workspace.open_with_version(uri, text, version);
        if is_manifest_uri(uri) {
            return self.republish_open_diagnostics();
        }
        diagnostics::publish_diagnostics(&mut self.workspace, uri)
            .into_iter()
            .collect()
    }

    fn did_change(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
            return Vec::new();
        };
        let version = params
            .pointer("/textDocument/version")
            .and_then(Value::as_i64);
        if let (Some(incoming), Some(current)) = (version, self.workspace.version(uri)) {
            if incoming < current {
                eprintln!(
                    "Ignoring stale didChange for {uri}: version {incoming} is older than {current}"
                );
                return Vec::new();
            }
        }
        let has_full_change = changes.iter().any(|change| change.get("range").is_none());
        if self.workspace.is_desynchronized(uri) && !has_full_change {
            eprintln!(
                "Ignoring incremental didChange for desynchronized document {uri} (version {:?}); waiting for a full-text change",
                version
            );
            return Vec::new();
        }
        let Some(current) = self.workspace.text(uri) else {
            return Vec::new();
        };
        let text = current.to_string();
        let line_index = self
            .workspace
            .line_index(uri)
            .cloned()
            .unwrap_or_else(|| LineIndex::new(&text));
        let Some((text, line_index)) = apply_content_changes(&text, &line_index, changes) else {
            self.workspace.mark_desynchronized(uri);
            eprintln!(
                "Invalid contentChanges for {uri} (version {:?}); document marked desynchronized until a full-text replacement",
                version
            );
            return Vec::new();
        };
        if !self
            .workspace
            .change_with_line_index(uri, &text, line_index, version)
        {
            self.workspace.open_with_version(uri, &text, version);
        }
        if is_manifest_uri(uri) {
            return self.republish_open_diagnostics();
        }
        diagnostics::publish_diagnostics(&mut self.workspace, uri)
            .into_iter()
            .collect()
    }

    fn did_close(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.workspace.close(uri);
        self.semantic_tokens.remove(uri);
        if is_manifest_uri(uri) {
            return self.republish_open_diagnostics();
        }
        vec![diagnostics::publish_empty(uri)]
    }

    fn did_save(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        if params.get("text").and_then(Value::as_str).is_none()
            && self.workspace.is_desynchronized(uri)
        {
            return vec![json!({
                "jsonrpc": "2.0",
                "method": "window/logMessage",
                "params": {
                    "type": 3,
                    "message": format!(
                        "Skipping didSave diagnostics for desynchronized document {uri}; waiting for a full-text resync."
                    ),
                }
            })];
        }
        if let Some(text) = params.get("text").and_then(Value::as_str) {
            if !self.workspace.change(uri, text) {
                self.workspace.open(uri, text);
            }
        }
        if is_manifest_uri(uri) {
            return self.republish_open_diagnostics();
        }
        diagnostics::publish_diagnostics(&mut self.workspace, uri)
            .into_iter()
            .collect()
    }

    fn did_change_watched_files(&mut self, params: &Value) -> Vec<Value> {
        if let Some(changes) = params.get("changes").and_then(Value::as_array) {
            for change in changes {
                if let Some(uri) = change.get("uri").and_then(Value::as_str) {
                    self.workspace.invalidate_uri(uri);
                }
            }
        }
        self.republish_open_diagnostics()
    }
}

fn is_manifest_uri(uri: &str) -> bool {
    is_manifest_path(&uri_to_path(uri))
}

fn cancel_key(id: &Value) -> String {
    match id {
        Value::String(text) => format!("s:{text}"),
        other => format!("n:{other}"),
    }
}

fn apply_content_changes(
    original: &str,
    original_index: &LineIndex,
    changes: &[Value],
) -> Option<(String, LineIndex)> {
    if changes.is_empty() {
        return Some((original.to_string(), original_index.clone()));
    }
    let mut text = original.to_string();
    let mut line_index = original_index.clone();
    for change in changes {
        if !change.is_object() {
            return None;
        }
        let replacement = change.get("text")?.as_str()?;
        if let Some(range) = change.get("range") {
            if !range.is_object() {
                return None;
            }
            let start = Position::from_json(range.get("start")?)?;
            let end = Position::from_json(range.get("end")?)?;
            if start > end
                || !valid_position(&text, &line_index, start)
                || !valid_position(&text, &line_index, end)
            {
                return None;
            }
            line_index.apply_edit(&mut text, Range::new(start, end), replacement);
        } else {
            text = replacement.to_string();
            line_index = LineIndex::new(&text);
        }
    }
    Some((text, line_index))
}

fn valid_position(text: &str, index: &LineIndex, position: Position) -> bool {
    index
        .line_utf16_len(text, position.line)
        .is_some_and(|length| position.character <= length)
}

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": {
                "openClose": true,
                "change": 2,
                "save": { "includeText": true },
            },
            "hoverProvider": true,
            "definitionProvider": true,
            "implementationProvider": true,
            "typeDefinitionProvider": true,
            "referencesProvider": true,
            "documentHighlightProvider": true,
            "foldingRangeProvider": true,
            "selectionRangeProvider": true,
            "completionProvider": {
                "triggerCharacters": [".", "@", "/", "\""],
            },
            "signatureHelpProvider": {
                "triggerCharacters": ["(", ","],
            },
            "renameProvider": {
                "prepareProvider": true,
            },
            "codeActionProvider": {
                "codeActionKinds": ["quickfix"],
            },
            "documentSymbolProvider": true,
            "workspaceSymbolProvider": true,
            "inlayHintProvider": true,
            "semanticTokensProvider": {
                "legend": {
                    "tokenTypes": semantic_tokens::TOKEN_TYPES,
                    "tokenModifiers": semantic_tokens::TOKEN_MODIFIERS,
                },
                "full": { "delta": true },
                "range": true,
            },
        },
        "serverInfo": {
            "name": "tsp-lsp",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

/// Applies `platform` / `architecture` / `evaluation` from an options value.
///
/// Accepts both `{ "tsp": { ... } }` and a flat options object so the same
/// parser serves `initializationOptions` and `didChangeConfiguration`.
/// Empty strings and null values restore the corresponding startup default;
/// invalid non-empty values leave the current field unchanged.
fn apply_target_settings(
    workspace: &mut Workspace,
    default_target: CompilationTarget,
    value: &Value,
) {
    let settings = match value.get("initializationOptions") {
        Some(options) if options.is_object() => options,
        _ => value,
    };
    let config = settings
        .get("settings")
        .filter(|settings| settings.is_object())
        .unwrap_or(settings);
    let config = config
        .get("tsp")
        .filter(|tsp| tsp.is_object())
        .unwrap_or(config);
    if !config.is_object() {
        return;
    }
    let mut target = workspace.target();
    apply_target_field(
        config.get("platform"),
        &mut target.platform,
        default_target.platform,
        PlatformTarget::parse,
    );
    apply_target_field(
        config.get("architecture"),
        &mut target.architecture,
        default_target.architecture,
        ArchitectureTarget::parse,
    );
    apply_target_field(
        config.get("evaluation"),
        &mut target.evaluation,
        default_target.evaluation,
        EvaluationPhase::parse,
    );
    workspace.set_target(target);
}

fn apply_target_field<T: Copy>(
    value: Option<&Value>,
    current: &mut T,
    default: T,
    parse: impl Fn(&str) -> Option<T>,
) {
    match value {
        Some(Value::Null) => *current = default,
        Some(Value::String(value)) if value.trim().is_empty() => *current = default,
        Some(Value::String(value)) => {
            if let Some(parsed) = parse(value) {
                *current = parsed;
            }
        }
        _ => {}
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_tombstones_evict_only_the_oldest() {
        let mut tombstones = BoundedTombstones::default();
        for index in 0..=MAX_PENDING_CANCELLATIONS {
            tombstones.insert(index.to_string());
        }
        assert!(!tombstones.set.contains("0"));
        assert!(tombstones
            .set
            .contains(&MAX_PENDING_CANCELLATIONS.to_string()));
        assert_eq!(tombstones.set.len(), MAX_PENDING_CANCELLATIONS);
        assert!(tombstones.order.front().is_some_and(|key| key == "1"));
    }
}
