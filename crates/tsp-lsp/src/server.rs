use self::uri::{file_uri_path, is_virtual_path, normalize_path, path_to_file_uri};
use crate::analysis::{self, Analysis, OutlineSymbol, StdDefinition};
use crate::i18n::Locale;
use crate::protocol::{error_response, notification, read_message, response, write_message};
use crate::stdlib_files;
use crate::text::LineIndex;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use tsp::ast::{
    AccessModifier, AnnotationArgument, ArrayElement, ArrowFunctionBody, CallArgument, ClassMember,
    ClassMemberKind, ExportKind, Expression, ExpressionKind, ForEachBinding, ForInitializer,
    ImportDeclaration, ImportSpecifier, InterfaceMember, InterfaceMemberKind, MatchArmBody,
    ModuleExportName, SourceFile, Statement, StatementKind, VariableStatement,
};
use tsp::project::ProjectSource;
use tsp::resolve::EditorTypes;
use tsp::{
    check::check_editor_source, filter_source_file, parse_syntax_for_path, Architecture,
    CheckPhase, CompilationTarget, Diagnostic, EvaluationPhase, Platform, Span,
};
use unicode_ident::{is_xid_continue, is_xid_start};

pub(crate) mod uri;

fn target_analysis(
    source: &str,
    path: &Path,
    target: CompilationTarget,
) -> Option<(String, Analysis)> {
    let source_file = parse_syntax_for_path(source, path).ok()?;
    let filtered = filter_source_file(&source_file, target);
    let analysis_source = filtered.masked_source(source);
    let analysis = Analysis::new(&analysis_source, &filtered.source_file);
    Some((analysis_source, analysis))
}

pub struct Server {
    documents: HashMap<String, Document>,
    published_diagnostic_uris: HashSet<String>,
    workspace_roots: HashSet<PathBuf>,
    workspace_documents: HashMap<String, Document>,
    virtual_files: HashMap<PathBuf, String>,
    cached_workspace: RefCell<Option<Arc<SemanticWorkspace>>>,
    module_documentation_cache: RefCell<HashMap<String, Option<String>>>,
    module_directory_entries_cache: RefCell<HashMap<PathBuf, Vec<(String, bool)>>>,
    inlay_hint_cache: HashMap<String, (String, Vec<Value>)>,
    compilation_target: CompilationTarget,
    watched_files_dynamic_registration: bool,
    watched_files_registered: bool,
    definition_link_support: bool,
    pending_server_requests: HashSet<String>,
    shutdown_requested: bool,
    exit_requested: bool,
    initialized: bool,
    exit_without_shutdown: bool,
    locale: Locale,
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            published_diagnostic_uris: HashSet::new(),
            workspace_roots: HashSet::new(),
            workspace_documents: HashMap::new(),
            virtual_files: HashMap::new(),
            cached_workspace: RefCell::new(None),
            module_documentation_cache: RefCell::new(HashMap::new()),
            module_directory_entries_cache: RefCell::new(HashMap::new()),
            inlay_hint_cache: HashMap::new(),
            compilation_target: CompilationTarget::default(),
            watched_files_dynamic_registration: false,
            watched_files_registered: false,
            definition_link_support: false,
            pending_server_requests: HashSet::new(),
            shutdown_requested: false,
            exit_requested: false,
            initialized: false,
            exit_without_shutdown: false,
            locale: Locale::default(),
        }
    }

    /// Process exit code implied by the session lifecycle: LSP requires
    /// exit code 1 when `exit` arrives without a preceding `shutdown`.
    pub fn exit_code(&self) -> i32 {
        if self.exit_requested && self.exit_without_shutdown {
            1
        } else {
            0
        }
    }

    pub fn run<R: BufRead, W: Write>(&mut self, mut reader: R, mut writer: W) -> io::Result<()> {
        while !self.exit_requested {
            let message = match read_message(&mut reader) {
                Ok(message) => message,
                // A malformed frame (bad JSON / header / missing
                // Content-Length) must not kill the server: report a
                // JSON-RPC parse error and resynchronize on the next frame.
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    let _ = write_message(
                        &mut writer,
                        &error_response(Value::Null, -32700, format!("parse error: {error}")),
                    );
                    continue;
                }
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(error),
            };
            let Some(message) = message else {
                break;
            };
            for outgoing in self.handle_message(message) {
                write_message(&mut writer, &outgoing)?;
            }
        }
        Ok(())
    }

    pub fn set_virtual_file(&mut self, uri: &str, source: String) -> bool {
        let Some(path) = file_uri_path(uri).filter(|path| is_virtual_path(path)) else {
            return false;
        };
        self.virtual_files.insert(normalize_path(&path), source);
        self.invalidate_workspace();
        self.module_directory_entries_cache.borrow_mut().clear();
        self.invalidate_module_documentation(uri);
        true
    }

    pub fn remove_virtual_file(&mut self, uri: &str) -> bool {
        let Some(path) = file_uri_path(uri).filter(|path| is_virtual_path(path)) else {
            return false;
        };
        let removed = self.virtual_files.remove(&normalize_path(&path)).is_some();
        if removed {
            self.invalidate_workspace();
            self.module_directory_entries_cache.borrow_mut().clear();
            self.invalidate_module_documentation(uri);
        }
        removed
    }

    fn read_source_path(&self, path: &Path) -> Option<String> {
        let path = normalize_path(path);
        self.virtual_files.get(&path).cloned().or_else(|| {
            path.is_file()
                .then(|| std::fs::read_to_string(path).ok())
                .flatten()
        })
    }

    fn source_path_exists(&self, path: &Path) -> bool {
        let path = normalize_path(path);
        self.virtual_files.contains_key(&path) || path.is_file()
    }

    fn directory_entries(&self, directory: &Path) -> Vec<(String, bool)> {
        let directory = normalize_path(directory);
        let mut entries = BTreeMap::new();
        if let Ok(read_dir) = std::fs::read_dir(&directory) {
            for entry in read_dir.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_file() || file_type.is_dir() {
                    entries.insert(
                        entry.file_name().to_string_lossy().into_owned(),
                        file_type.is_dir(),
                    );
                }
            }
        }
        for path in self.virtual_files.keys() {
            let Ok(relative) = path.strip_prefix(&directory) else {
                continue;
            };
            let mut components = relative.components();
            let Some(component) = components.next() else {
                continue;
            };
            let name = component.as_os_str().to_string_lossy().into_owned();
            entries.entry(name).or_insert(components.next().is_some());
        }
        entries.into_iter().collect()
    }

    pub fn handle_message(&mut self, message: Value) -> Vec<Value> {
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            if id.as_ref().is_some_and(|id| {
                id.as_str()
                    .is_some_and(|id| self.pending_server_requests.remove(id))
            }) {
                return Vec::new();
            }
            return id
                .map(|id| {
                    vec![error_response(
                        id,
                        -32600,
                        "JSON-RPC message is missing a method",
                    )]
                })
                .unwrap_or_default();
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        if method == "exit" {
            self.exit_without_shutdown = !self.shutdown_requested;
            self.exit_requested = true;
            return Vec::new();
        }
        if !self.initialized {
            if method != "initialize" {
                // Requests before initialize are rejected; stray
                // notifications are ignored until the session starts.
                return id
                    .map(|id| {
                        vec![error_response(
                            id,
                            -32002,
                            "server has not been initialized",
                        )]
                    })
                    .unwrap_or_default();
            }
            // An `initialize` notification carries no request to answer
            // and must not reset session state.
            if id.is_none() {
                return Vec::new();
            }
            // Fall through to the initialize arm below.
        } else if method == "initialize" {
            return id
                .map(|id| {
                    vec![error_response(
                        id,
                        -32600,
                        "server has already been initialized",
                    )]
                })
                .unwrap_or_default();
        }

        if self.shutdown_requested && !matches!(method, "shutdown" | "exit") {
            return id
                .map(|id| {
                    vec![error_response(
                        id,
                        -32600,
                        "server has already been shut down",
                    )]
                })
                .unwrap_or_default();
        }

        match method {
            "initialize" => {
                self.initialized = true;
                self.locale = Locale::from_lsp_locale(params.get("locale").and_then(Value::as_str));
                if let Some(target) =
                    compilation_target_from_config(params.get("initializationOptions"))
                {
                    self.compilation_target = target;
                }
                self.workspace_roots = if params["workspaceFolders"].is_array() {
                    folder_paths(&params["workspaceFolders"]).collect()
                } else {
                    params["rootUri"]
                        .as_str()
                        .and_then(file_uri_path)
                        .map(|path| normalize_path(&path))
                        .into_iter()
                        .collect()
                };
                self.scan_workspace();
                self.watched_files_dynamic_registration = params
                    .pointer("/capabilities/workspace/didChangeWatchedFiles/dynamicRegistration")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.definition_link_support = params
                    .pointer("/capabilities/textDocument/definition/linkSupport")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                id.map(|id| vec![response(id, initialize_result())])
                    .unwrap_or_default()
            }
            "initialized" => self.initialized(),
            "workspace/didChangeWorkspaceFolders" => {
                for path in folder_paths(&params["event"]["removed"]) {
                    self.workspace_roots.remove(&path);
                }
                self.workspace_roots
                    .extend(folder_paths(&params["event"]["added"]));
                self.refresh_after_file_operation()
            }
            "workspace/didChangeConfiguration" => self.did_change_configuration(params),
            "workspace/didChangeWatchedFiles" => self.did_change_watched_files(params),
            "workspace/didCreateFiles" => self.refresh_after_file_operation(),
            "workspace/didRenameFiles" => self.refresh_after_file_operation(),
            "workspace/didDeleteFiles" => self.refresh_after_file_operation(),
            "shutdown" => {
                self.shutdown_requested = true;
                id.map(|id| vec![response(id, Value::Null)])
                    .unwrap_or_default()
            }
            "exit" => {
                unreachable!("exit is handled before dispatch")
            }
            "textDocument/didOpen" => self.did_open(params),
            "textDocument/didChange" => self.did_change(params),
            "textDocument/didSave" => self.did_save(params),
            "textDocument/didClose" => self.did_close(params),
            "textDocument/semanticTokens/full" => self.respond(id, self.semantic_tokens(params)),
            "textDocument/semanticTokens/range" => {
                self.respond(id, self.semantic_tokens_range(params))
            }
            "textDocument/hover" => self.respond(id, self.hover(params)),
            "textDocument/definition" => self.respond(id, self.definition(params)),
            "textDocument/typeDefinition" => self.respond(id, self.type_definition(params)),
            "textDocument/implementation" => self.respond(id, self.hierarchy_at(params, true)),
            "textDocument/references" => self.respond(id, self.references(params)),
            "textDocument/documentHighlight" => self.respond(id, self.document_highlights(params)),
            "textDocument/foldingRange" => self.respond(id, self.folding_ranges(params)),
            "textDocument/selectionRange" => self.respond(id, self.selection_ranges(params)),
            "textDocument/documentLink" => self.respond(id, Ok(json!([]))),
            "textDocument/completion" => self.respond(id, self.completion(params)),
            "textDocument/signatureHelp" => self.respond(id, self.signature_help(params)),
            "textDocument/inlayHint" => {
                let result = self.inlay_hints(params);
                self.respond(id, result)
            }
            "textDocument/prepareRename" => self.respond(id, self.prepare_rename(params)),
            "textDocument/rename" => self.respond(id, self.rename(params)),
            "textDocument/documentSymbol" => self.respond(id, self.document_symbols(params)),
            "textDocument/codeAction" => self.respond(id, self.code_actions(params)),
            "textDocument/prepareCallHierarchy" => {
                self.respond(id, self.prepare_call_hierarchy(params))
            }
            "callHierarchy/incomingCalls" => self.respond(id, self.incoming_calls(params)),
            "callHierarchy/outgoingCalls" => self.respond(id, self.outgoing_calls(params)),
            "textDocument/prepareTypeHierarchy" => {
                self.respond(id, self.hierarchy_at(params, false))
            }
            "typeHierarchy/supertypes" => self.respond(id, self.type_hierarchy_supertypes(params)),
            "typeHierarchy/subtypes" => self.respond(id, self.type_hierarchy_subtypes(params)),
            "workspace/symbol" => self.respond(id, self.workspace_symbols(params)),
            _ => id
                .map(|id| {
                    vec![error_response(
                        id,
                        -32601,
                        format!("method not found: {method}"),
                    )]
                })
                .unwrap_or_default(),
        }
    }

    fn respond(&self, id: Option<Value>, result: Result<Value, String>) -> Vec<Value> {
        let Some(id) = id else {
            return Vec::new();
        };
        match result {
            Ok(result) => vec![response(id, result)],
            Err(message) => vec![error_response(id, -32602, message)],
        }
    }

    fn did_open(&mut self, params: Value) -> Vec<Value> {
        let Some(text_document) = params.get("textDocument") else {
            return Vec::new();
        };
        let (Some(uri), Some(text)) = (
            text_document.get("uri").and_then(Value::as_str),
            text_document.get("text").and_then(Value::as_str),
        ) else {
            return Vec::new();
        };
        let version = text_document
            .get("version")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let document = Document::new(
            uri.to_owned(),
            version,
            text.to_owned(),
            self.compilation_target,
        );
        self.inlay_hint_cache.remove(uri);
        self.documents.insert(uri.to_owned(), document);
        self.invalidate_workspace();
        self.invalidate_module_documentation(uri);
        self.publish_diagnostics_for_uri(uri, true)
    }

    fn did_change(&mut self, params: Value) -> Vec<Value> {
        let Some(text_document) = params.get("textDocument").and_then(Value::as_object) else {
            return malformed_notification("textDocument/didChange requires a textDocument object");
        };
        let Some(uri) = text_document.get("uri").and_then(Value::as_str) else {
            return malformed_notification("textDocument/didChange requires textDocument.uri");
        };
        let Some(version) = text_document.get("version").and_then(Value::as_i64) else {
            return malformed_notification(
                "textDocument/didChange requires an integer textDocument.version",
            );
        };
        let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
            return malformed_notification(
                "textDocument/didChange requires an array contentChanges",
            );
        };
        if changes.is_empty() {
            return malformed_notification("textDocument/didChange requires at least one change");
        }
        let Some(document) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(updated_text) = apply_content_changes(&document.text, changes) else {
            return malformed_notification("textDocument/didChange contains an invalid change");
        };

        let document = self.documents.get_mut(uri).expect("document checked above");
        document.text = updated_text;
        document.version = version;
        let previous_project_signature = document.project_signature;
        let previous_parse_valid = document.parse_valid;
        document.reparse(self.compilation_target);
        let project_changed = !previous_parse_valid
            || !document.parse_valid
            || previous_project_signature != document.project_signature;
        self.invalidate_workspace();
        self.invalidate_module_documentation(uri);
        self.publish_diagnostics_for_uri(uri, project_changed)
    }

    fn did_save(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let Some(document) = self.documents.get_mut(uri) else {
            return Vec::new();
        };
        let mut changed = false;
        if let Some(text) = params.get("text").and_then(Value::as_str) {
            if document.text != text {
                document.text = text.to_owned();
                document.reparse(self.compilation_target);
                changed = true;
            }
        }
        if changed {
            self.invalidate_workspace();
            self.invalidate_module_documentation(uri);
        }
        self.publish_diagnostics_for_uri(uri, changed)
    }

    fn did_close(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.documents.remove(uri);
        self.inlay_hint_cache.remove(uri);
        self.cached_workspace.replace(None);
        self.invalidate_module_documentation(uri);
        if !self.workspace_roots.is_empty() {
            self.scan_workspace();
        }
        self.publish_all_diagnostics()
    }

    fn did_change_configuration(&mut self, params: Value) -> Vec<Value> {
        let Some(target) = compilation_target_from_config(params.get("settings")) else {
            return Vec::new();
        };
        if target == self.compilation_target {
            return Vec::new();
        }
        self.compilation_target = target;
        for document in self.documents.values_mut() {
            document.reparse(target);
        }
        for document in self.workspace_documents.values_mut() {
            document.reparse_workspace(target);
        }
        self.invalidate_workspace();
        self.publish_all_diagnostics()
    }

    fn did_change_watched_files(&mut self, params: Value) -> Vec<Value> {
        let changes = params.get("changes").and_then(Value::as_array);
        if changes.is_none() {
            return Vec::new();
        }
        self.refresh_after_file_operation()
    }

    fn initialized(&mut self) -> Vec<Value> {
        if !self.watched_files_dynamic_registration || self.watched_files_registered {
            return Vec::new();
        }
        self.watched_files_registered = true;
        let id = "tsp-register-watched-files".to_owned();
        self.pending_server_requests.insert(id.clone());
        vec![json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "client/registerCapability",
            "params": {
                "registrations": [{
                    "id": "tsp-watched-files",
                    "method": "workspace/didChangeWatchedFiles",
                    "registerOptions": {
                        "watchers": [{
                            "globPattern": "**/*.tsp"
                        }]
                    }
                }]
            }
        })]
    }

    fn invalidate_workspace(&self) {
        self.cached_workspace.replace(None);
    }

    fn scan_workspace(&mut self) {
        self.cached_workspace.replace(None);
        self.module_documentation_cache.borrow_mut().clear();
        self.module_directory_entries_cache.borrow_mut().clear();
        let mut previous = std::mem::take(&mut self.workspace_documents);
        let mut pending: Vec<_> = self.workspace_roots.iter().cloned().collect();
        let mut scanned = HashSet::new();
        while let Some(directory) = pending.pop() {
            if !scanned.insert(directory.clone()) {
                continue;
            }
            if is_virtual_path(&directory) {
                for (path, text) in self.virtual_files.iter() {
                    if !path.starts_with(&directory) {
                        continue;
                    }
                    if path.extension().is_none_or(|extension| extension != "tsp") {
                        continue;
                    }
                    let uri = path_to_file_uri(path);
                    let document = previous
                        .remove(&uri)
                        .filter(|document| document.text == *text)
                        .unwrap_or_else(|| {
                            Document::new_workspace(
                                uri.clone(),
                                0,
                                text.clone(),
                                self.compilation_target,
                            )
                        });
                    self.workspace_documents.insert(uri, document);
                }
                continue;
            }
            let Ok(entries) = std::fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir()
                    && !matches!(
                        entry.file_name().to_str(),
                        Some(
                            "node_modules"
                                | "target"
                                | "dist"
                                | "server"
                                | ".git"
                                | "stdlib"
                                | "packages"
                        )
                    )
                {
                    pending.push(path);
                } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "tsp") {
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let uri = path_to_file_uri(&path);
                    let document = previous
                        .remove(&uri)
                        .filter(|doc| doc.text == text)
                        .unwrap_or_else(|| {
                            Document::new_workspace(uri.clone(), 0, text, self.compilation_target)
                        });
                    self.workspace_documents.insert(uri, document);
                }
            }
        }
    }

    fn refresh_after_file_operation(&mut self) -> Vec<Value> {
        self.scan_workspace();
        self.publish_all_diagnostics()
    }

    fn publish_all_diagnostics(&mut self) -> Vec<Value> {
        let mut source_map: BTreeMap<PathBuf, String> = BTreeMap::new();
        let mut queue: Vec<(String, PathBuf, Vec<String>)> = Vec::new();
        for document in self.documents.values() {
            let Some(path) = file_uri_path(&document.uri) else {
                continue;
            };
            let path = normalize_path(&path);
            source_map.insert(path.clone(), document.text.clone());
            let references = document
                .analysis
                .as_ref()
                .map(|analysis| {
                    analysis
                        .module_references
                        .iter()
                        .map(|reference| reference.source.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            queue.push((document.uri.clone(), path, references));
        }
        let mut expanded = HashSet::new();
        while let Some((uri, path, references)) = queue.pop() {
            if !expanded.insert(path) {
                continue;
            }
            for specifier in references {
                let Some(candidates) = relative_module_candidates(&uri, &specifier) else {
                    continue;
                };
                for candidate in candidates {
                    let Some(candidate_path) = file_uri_path(&candidate) else {
                        continue;
                    };
                    let candidate_path = normalize_path(&candidate_path);
                    let known = self
                        .documents
                        .get(&candidate)
                        .or_else(|| self.workspace_documents.get(&candidate))
                        .or_else(|| {
                            let canonical = canonical_uri(&candidate);
                            self.documents
                                .values()
                                .find(|document| canonical_uri(&document.uri) == canonical)
                                .or_else(|| {
                                    self.workspace_documents
                                        .values()
                                        .find(|document| canonical_uri(&document.uri) == canonical)
                                })
                        });
                    let (text, references) = if let Some(document) = known {
                        let references = document
                            .analysis
                            .as_ref()
                            .map(|analysis| {
                                analysis
                                    .module_references
                                    .iter()
                                    .map(|reference| reference.source.clone())
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        (document.text.clone(), references)
                    } else if self.source_path_exists(&candidate_path) {
                        let Some(text) = self.read_source_path(&candidate_path) else {
                            continue;
                        };
                        let references =
                            target_analysis(&text, &candidate_path, self.compilation_target)
                                .map(|(_, analysis)| {
                                    analysis
                                        .module_references
                                        .iter()
                                        .map(|reference| reference.source.clone())
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                        (text, references)
                    } else {
                        continue;
                    };
                    source_map.insert(candidate_path.clone(), text);
                    queue.push((candidate, candidate_path, references));
                    break;
                }
            }
        }
        let mut sources: Vec<_> = source_map
            .into_iter()
            .map(|(path, text)| ProjectSource::new(path, text))
            .collect();
        let project = tsp::check::analyze_editor_project(
            &mut sources,
            self.compilation_target,
            |path| {
                let source = self.read_source_path(path);
                Ok::<_, std::convert::Infallible>(source)
            },
            None,
        )
        .unwrap()
        .diagnostics;
        let mut by_path = HashMap::<_, Vec<_>>::new();
        for issue in &project {
            by_path
                .entry(issue.path.as_path())
                .or_default()
                .push((&issue.diagnostic, issue.phase));
        }
        let mut cached_hints = self.cached_hint_diagnostics_for_sources(&sources);
        let mut notifications = Vec::new();
        let mut published = HashSet::new();
        for document in self.documents.values_mut() {
            let issues = if file_uri_path(&document.uri).is_some() {
                let issues = by_path
                    .remove(normalize_path(&document.source_path).as_path())
                    .unwrap_or_default();
                document.project_diagnostics = issues
                    .iter()
                    .filter(|(_, phase)| *phase == CheckPhase::Project)
                    .map(|(diagnostic, phase)| ((*diagnostic).clone(), *phase))
                    .collect();
                issues
            } else {
                document.project_diagnostics.clear();
                document
                    .diagnostics
                    .iter()
                    .map(|(d, phase)| (d, *phase))
                    .collect()
            };
            let diagnostics = issues
                .into_iter()
                .map(|(d, phase)| lsp_diagnostic(&document.line_index, &document.text, d, phase))
                .collect::<Vec<_>>();
            let mut diagnostics = diagnostics;
            append_hint_diagnostics(
                &mut diagnostics,
                &document.line_index,
                &document.text,
                &document.hint_diagnostics,
            );
            published.insert(document.uri.clone());
            notifications.push(notification(
                "textDocument/publishDiagnostics",
                json!({
                    "uri": document.uri, "version": document.version, "diagnostics": diagnostics,
                }),
            ));
        }
        for source in &sources {
            let Some(issues) = by_path.remove(source.path.as_path()) else {
                continue;
            };
            let uri = path_to_file_uri(&source.path);
            let index = LineIndex::new(&source.source);
            let diagnostics = issues
                .into_iter()
                .map(|(d, phase)| lsp_diagnostic(&index, &source.source, d, phase))
                .collect::<Vec<_>>();
            let hints = cached_hints
                .remove(&normalize_path(&source.path))
                .unwrap_or_else(|| {
                    editor_hint_diagnostics(&source.source, &source.path, self.compilation_target)
                });
            let mut diagnostics = diagnostics;
            append_hint_diagnostics(&mut diagnostics, &index, &source.source, &hints);
            published.insert(uri.clone());
            notifications.push(notification(
                "textDocument/publishDiagnostics",
                json!({ "uri": uri, "diagnostics": diagnostics }),
            ));
        }
        for uri in self.published_diagnostic_uris.difference(&published) {
            if let Some(document) = self.documents.get_mut(uri) {
                document.project_diagnostics.clear();
            }
            notifications.push(notification(
                "textDocument/publishDiagnostics",
                json!({ "uri": uri, "diagnostics": [] }),
            ));
        }
        self.published_diagnostic_uris = published;
        notifications
    }

    fn publish_diagnostics_for_uri(
        &mut self,
        changed_uri: &str,
        project_changed: bool,
    ) -> Vec<Value> {
        let Some(root_uri) = self
            .documents
            .contains_key(changed_uri)
            .then(|| changed_uri.to_owned())
            .or_else(|| {
                let canonical = canonical_uri(changed_uri);
                self.documents
                    .keys()
                    .find(|uri| canonical_uri(uri) == canonical)
                    .cloned()
            })
        else {
            return Vec::new();
        };
        let changed_canonical = canonical_uri(&root_uri);
        let mut references_map: HashMap<String, Vec<String>> = HashMap::new();
        for (uri, document) in self.documents.iter().chain(self.workspace_documents.iter()) {
            references_map
                .entry(canonical_uri(uri))
                .or_insert_with(|| document_module_references(document));
        }
        let mut roots = vec![root_uri.clone()];
        let open_uris = self.documents.keys().cloned().collect::<Vec<_>>();
        for uri in open_uris {
            if roots.contains(&uri) {
                continue;
            }
            if uri_depends_on_canonical(&uri, &changed_canonical, &references_map) {
                roots.push(uri);
            }
        }
        if !project_changed {
            return self.publish_cached_diagnostics(&root_uri);
        }
        if roots.len() == 1
            && self
                .documents
                .get(&root_uri)
                .is_some_and(|document| document_module_references(document).is_empty())
        {
            return self.publish_cached_diagnostics(&root_uri);
        }

        let mut source_map: BTreeMap<PathBuf, String> = BTreeMap::new();
        let mut queue: Vec<(String, PathBuf, Vec<String>)> = Vec::new();
        for uri in &roots {
            let Some(document) = self.documents.get(uri) else {
                continue;
            };
            let Some(path) = file_uri_path(&document.uri) else {
                continue;
            };
            let path = normalize_path(&path);
            source_map.insert(path.clone(), document.text.clone());
            queue.push((
                document.uri.clone(),
                path,
                document_module_references(document),
            ));
        }
        let mut expanded = HashSet::new();
        while let Some((uri, path, references)) = queue.pop() {
            if !expanded.insert(path) {
                continue;
            }
            for specifier in references {
                let Some(candidates) = relative_module_candidates(&uri, &specifier) else {
                    continue;
                };
                for candidate in candidates {
                    let Some(candidate_path) = file_uri_path(&candidate) else {
                        continue;
                    };
                    let candidate_path = normalize_path(&candidate_path);
                    let known = self
                        .documents
                        .get(&candidate)
                        .or_else(|| self.workspace_documents.get(&candidate))
                        .or_else(|| {
                            let canonical = canonical_uri(&candidate);
                            self.documents
                                .values()
                                .find(|document| canonical_uri(&document.uri) == canonical)
                                .or_else(|| {
                                    self.workspace_documents
                                        .values()
                                        .find(|document| canonical_uri(&document.uri) == canonical)
                                })
                        });
                    let (text, references) = if let Some(document) = known {
                        (document.text.clone(), document_module_references(document))
                    } else if self.source_path_exists(&candidate_path) {
                        let Some(text) = self.read_source_path(&candidate_path) else {
                            continue;
                        };
                        let references =
                            target_analysis(&text, &candidate_path, self.compilation_target)
                                .map(|(_, analysis)| {
                                    analysis
                                        .module_references
                                        .iter()
                                        .map(|reference| reference.source.clone())
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                        (text, references)
                    } else {
                        continue;
                    };
                    source_map.insert(candidate_path.clone(), text);
                    queue.push((candidate, candidate_path, references));
                    break;
                }
            }
        }
        let mut sources: Vec<_> = source_map
            .into_iter()
            .map(|(path, text)| ProjectSource::new(path, text))
            .collect();
        let project = tsp::check::analyze_editor_project(
            &mut sources,
            self.compilation_target,
            |path| {
                let source = self.read_source_path(path);
                Ok::<_, std::convert::Infallible>(source)
            },
            None,
        )
        .unwrap()
        .diagnostics;
        let affected_paths = sources
            .iter()
            .map(|source| normalize_path(&source.path))
            .collect::<HashSet<_>>();
        let mut affected_uris = roots.iter().cloned().collect::<HashSet<_>>();
        for document in self.documents.values() {
            if file_uri_path(&document.uri).is_some()
                && affected_paths.contains(&normalize_path(&document.source_path))
            {
                affected_uris.insert(document.uri.clone());
            }
        }
        for source in &sources {
            affected_uris.insert(path_to_file_uri(&source.path));
        }
        let mut by_path = HashMap::<_, Vec<_>>::new();
        for issue in &project {
            by_path
                .entry(issue.path.as_path())
                .or_default()
                .push((&issue.diagnostic, issue.phase));
        }
        let mut cached_hints = self.cached_hint_diagnostics_for_sources(&sources);
        let mut notifications = Vec::new();
        let mut published = HashSet::new();
        for document in self.documents.values_mut() {
            if !affected_uris.contains(&document.uri) {
                continue;
            }
            let issues = if file_uri_path(&document.uri).is_some() {
                let issues = by_path
                    .remove(normalize_path(&document.source_path).as_path())
                    .unwrap_or_default();
                document.project_diagnostics = issues
                    .iter()
                    .filter(|(_, phase)| *phase == CheckPhase::Project)
                    .map(|(diagnostic, phase)| ((*diagnostic).clone(), *phase))
                    .collect();
                issues
            } else {
                document.project_diagnostics.clear();
                document
                    .diagnostics
                    .iter()
                    .map(|(d, phase)| (d, *phase))
                    .collect()
            };
            let diagnostics = issues
                .into_iter()
                .map(|(d, phase)| lsp_diagnostic(&document.line_index, &document.text, d, phase))
                .collect::<Vec<_>>();
            let mut diagnostics = diagnostics;
            append_hint_diagnostics(
                &mut diagnostics,
                &document.line_index,
                &document.text,
                &document.hint_diagnostics,
            );
            published.insert(document.uri.clone());
            notifications.push(notification(
                "textDocument/publishDiagnostics",
                json!({
                    "uri": document.uri, "version": document.version, "diagnostics": diagnostics,
                }),
            ));
        }
        for source in &sources {
            let Some(issues) = by_path.remove(source.path.as_path()) else {
                continue;
            };
            let uri = path_to_file_uri(&source.path);
            let index = LineIndex::new(&source.source);
            let diagnostics = issues
                .into_iter()
                .map(|(d, phase)| lsp_diagnostic(&index, &source.source, d, phase))
                .collect::<Vec<_>>();
            let hints = cached_hints
                .remove(&normalize_path(&source.path))
                .unwrap_or_else(|| {
                    editor_hint_diagnostics(&source.source, &source.path, self.compilation_target)
                });
            let mut diagnostics = diagnostics;
            append_hint_diagnostics(&mut diagnostics, &index, &source.source, &hints);
            published.insert(uri.clone());
            notifications.push(notification(
                "textDocument/publishDiagnostics",
                json!({ "uri": uri, "diagnostics": diagnostics }),
            ));
        }
        for uri in self.published_diagnostic_uris.iter() {
            if affected_uris.contains(uri) && !published.contains(uri) {
                if let Some(document) = self.documents.get_mut(uri) {
                    document.project_diagnostics.clear();
                }
                notifications.push(notification(
                    "textDocument/publishDiagnostics",
                    json!({ "uri": uri, "diagnostics": [] }),
                ));
            }
        }
        self.published_diagnostic_uris
            .retain(|uri| !affected_uris.contains(uri) || published.contains(uri));
        self.published_diagnostic_uris.extend(published);
        notifications
    }

    fn publish_cached_diagnostics(&mut self, uri: &str) -> Vec<Value> {
        let Some(document) = self.documents.get(uri) else {
            return Vec::new();
        };
        let mut diagnostic_items = Vec::new();
        for item in document
            .project_diagnostics
            .iter()
            .chain(document.diagnostics.iter())
        {
            if !diagnostic_items.contains(item) {
                diagnostic_items.push(item.clone());
            }
        }
        let mut diagnostics = diagnostic_items
            .into_iter()
            .map(|(diagnostic, phase)| {
                lsp_diagnostic(&document.line_index, &document.text, &diagnostic, phase)
            })
            .collect::<Vec<_>>();
        append_hint_diagnostics(
            &mut diagnostics,
            &document.line_index,
            &document.text,
            &document.hint_diagnostics,
        );
        let notification = notification(
            "textDocument/publishDiagnostics",
            json!({
                "uri": document.uri,
                "version": document.version,
                "diagnostics": diagnostics,
            }),
        );
        self.published_diagnostic_uris.insert(uri.to_owned());
        vec![notification]
    }

    fn cached_hint_diagnostics_for_sources(
        &self,
        sources: &[ProjectSource],
    ) -> HashMap<PathBuf, Vec<HintDiagnostic>> {
        let paths = sources
            .iter()
            .map(|source| normalize_path(&source.path))
            .collect::<HashSet<_>>();
        self.documents
            .values()
            .chain(self.workspace_documents.values())
            .filter_map(|document| {
                let path = normalize_path(&document.source_path);
                paths
                    .contains(&path)
                    .then(|| (path, document.hint_diagnostics.clone()))
            })
            .collect()
    }

    fn semantic_tokens(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!({ "data": [] }));
        };
        Ok(document.semantic_tokens_json(&self.semantic_workspace(), None))
    }

    fn semantic_tokens_range(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!({ "data": [] }));
        };
        let Some(range) = params.get("range") else {
            return Ok(json!({ "data": [] }));
        };
        let (Some(start), Some(end)) = (
            range_offset(document, range.get("start")),
            range_offset(document, range.get("end")),
        ) else {
            return Ok(json!({ "data": [] }));
        };
        if end < start {
            return Ok(json!({ "data": [] }));
        }
        Ok(document.semantic_tokens_json(&self.semantic_workspace(), Some(Span::new(start, end))))
    }

    fn prepare_call_hierarchy(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!([]));
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(snapshot) = workspace.snapshot(&document.uri) else {
            return Ok(json!([]));
        };
        let target = if let Some(call) = snapshot
            .analysis
            .call_sites
            .iter()
            .filter(|call| {
                (call.callee_span.start <= offset && offset <= call.callee_span.end)
                    || (call.is_new
                        && (call.span.start..call.span.start + "new".len()).contains(&offset))
            })
            .min_by_key(|call| call.callee_span.len())
        {
            workspace.call_target(snapshot, call)
        } else {
            enclosing_callable_declaration(&snapshot.analysis, offset)
                .filter(|index| offset <= snapshot.analysis.declarations[*index].span.end)
                .map(|declaration_index| DeclarationRef {
                    uri: snapshot.uri.clone(),
                    declaration_index,
                })
        };
        Ok(Value::Array(
            target
                .iter()
                .filter_map(|target| workspace.hierarchy_item(target))
                .collect(),
        ))
    }

    fn incoming_calls(&self, params: Value) -> Result<Value, String> {
        let Some(item) = params.get("item") else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(target) = workspace.declaration_ref_from_item(item) else {
            return Ok(json!([]));
        };
        let Some(target_snapshot) = workspace.snapshot(&target.uri) else {
            return Ok(json!([]));
        };
        let Some(target_declaration) = target_snapshot
            .analysis
            .declarations
            .get(target.declaration_index)
        else {
            return Ok(json!([]));
        };
        if !is_callable_declaration(target_declaration.kind) {
            return Ok(json!([]));
        }

        let mut snapshots = workspace.snapshots.values().collect::<Vec<_>>();
        snapshots.sort_by(|left, right| left.uri.cmp(&right.uri));
        let mut groups = BTreeMap::<DeclarationRef, Vec<Span>>::new();
        for snapshot in snapshots {
            for call in &snapshot.analysis.call_sites {
                if workspace.call_target(snapshot, call).as_ref() != Some(&target) {
                    continue;
                }
                let Some(caller_index) =
                    enclosing_callable_declaration(&snapshot.analysis, call.span.start)
                else {
                    continue;
                };
                groups
                    .entry(DeclarationRef {
                        uri: snapshot.uri.clone(),
                        declaration_index: caller_index,
                    })
                    .or_default()
                    .push(call.callee_span);
            }
        }

        let calls = groups
            .into_iter()
            .filter_map(|(caller, mut ranges)| {
                ranges.sort_by_key(|span| (span.start, span.end));
                ranges.dedup();
                let snapshot = workspace.snapshot(&caller.uri)?;
                Some(json!({
                    "from": workspace.hierarchy_item(&caller)?,
                    "fromRanges": ranges
                        .into_iter()
                        .map(|range| snapshot.range_json(range))
                        .collect::<Vec<_>>()
                }))
            })
            .collect::<Vec<_>>();
        Ok(Value::Array(calls))
    }

    fn outgoing_calls(&self, params: Value) -> Result<Value, String> {
        let Some(item) = params.get("item") else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(target) = workspace.declaration_ref_from_item(item) else {
            return Ok(json!([]));
        };
        let Some(snapshot) = workspace.snapshot(&target.uri) else {
            return Ok(json!([]));
        };
        let Some(declaration) = snapshot.analysis.declarations.get(target.declaration_index) else {
            return Ok(json!([]));
        };
        if !is_callable_declaration(declaration.kind) {
            return Ok(json!([]));
        }

        let mut groups = BTreeMap::<DeclarationRef, Vec<Span>>::new();
        for call in &snapshot.analysis.call_sites {
            if call.span.start < declaration.full_span.start
                || declaration.full_span.end < call.span.start
                || enclosing_callable_declaration(&snapshot.analysis, call.span.start)
                    != Some(target.declaration_index)
            {
                continue;
            }
            let Some(callee) = workspace.call_target(snapshot, call) else {
                continue;
            };
            groups.entry(callee).or_default().push(call.callee_span);
        }

        let calls = groups
            .into_iter()
            .filter_map(|(callee, mut ranges)| {
                ranges.sort_by_key(|span| (span.start, span.end));
                ranges.dedup();
                Some(json!({
                    "to": workspace.hierarchy_item(&callee)?,
                    "fromRanges": ranges
                        .into_iter()
                        .map(|range| snapshot.range_json(range))
                        .collect::<Vec<_>>()
                }))
            })
            .collect::<Vec<_>>();
        Ok(Value::Array(calls))
    }

    fn hierarchy_at(&self, params: Value, implementations: bool) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!([]));
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(snapshot) = workspace.snapshot(&document.uri) else {
            return Ok(json!([]));
        };
        let Some(target) = workspace.resolved_declaration_at(snapshot, offset) else {
            return Ok(json!([]));
        };
        if !workspace
            .declaration(&target)
            .is_some_and(|decl| is_hierarchy_type(decl.kind))
        {
            return Ok(json!([]));
        }
        if implementations {
            return Ok(Value::Array(
                workspace
                    .direct_subtypes(&target)
                    .iter()
                    .filter_map(|subtype| {
                        let snapshot = workspace.snapshot(&subtype.uri)?;
                        let decl = workspace.declaration(subtype)?;
                        Some(json!({"uri": snapshot.uri, "range": snapshot.range_json(decl.span)}))
                    })
                    .collect(),
            ));
        }
        Ok(json!([workspace.hierarchy_item(&target)]))
    }

    fn type_hierarchy_supertypes(&self, params: Value) -> Result<Value, String> {
        let Some(item) = params.get("item") else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(target) = workspace.declaration_ref_from_item(item) else {
            return Ok(json!([]));
        };
        let mut supertypes = workspace.declaration_supertypes(&target);
        supertypes.sort();
        supertypes.dedup();
        Ok(Value::Array(
            supertypes
                .into_iter()
                .filter_map(|target| workspace.hierarchy_item(&target))
                .collect(),
        ))
    }

    fn type_hierarchy_subtypes(&self, params: Value) -> Result<Value, String> {
        let Some(item) = params.get("item") else {
            return Ok(json!([]));
        };
        let workspace = self.semantic_workspace();
        let Some(target) = workspace.declaration_ref_from_item(item) else {
            return Ok(json!([]));
        };
        Ok(Value::Array(
            workspace
                .direct_subtypes(&target)
                .into_iter()
                .filter_map(|target| workspace.hierarchy_item(&target))
                .collect(),
        ))
    }

    fn hover(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if let Some(specifier) = analysis::module_specifier_at(&document.text, offset) {
            let doc_comment = self.module_documentation(&document.uri, &specifier.value);
            let mut value = format!("```tsp\nmodule \"{}\"\n```", specifier.value);
            if let Some(doc_comment) = doc_comment {
                value.push_str("\n\n");
                value.push_str(&doc_comment);
            }
            return Ok(json!({
                "contents": {
                    "kind": "markdown",
                    "value": value
                },
                "range": document.range_json(specifier.full_span)
            }));
        }
        if analysis::annotation_at_sign_at(&document.text, offset) {
            return Ok(Value::Null);
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        if let Some(info) = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.std_word_info(word))
        {
            let value = if let Some(member) = info.qualified_enum_member.as_ref() {
                std_qualified_enum_member_markdown(&info.module, member)
            } else if let (Some(enum_name), Some(enum_member)) =
                (info.enum_name.as_deref(), info.enum_member)
            {
                std_enum_member_markdown(&info.module, enum_name, &enum_member)
            } else if let Some(member) = info.ast_member.as_ref() {
                ast_member_markdown(member)
            } else if let Some(member) = info.prelude_member.as_ref() {
                std_prelude_member_markdown(member)
            } else if let Some(member) = info.namespace_member.as_ref() {
                std_namespace_member_markdown(&info.module, member)
            } else if let (Some(contract), Some(member)) = (info.contract, info.member) {
                std_contract_member_markdown(contract, member)
            } else {
                match info.export {
                    Some(export) => {
                        let type_position =
                            analysis::is_type_position(&document.text, word.span.start);
                        let at_import_site = document
                            .analysis
                            .as_ref()
                            .is_some_and(|analysis| analysis.is_import_site(word));
                        std_export_markdown(&info.module, &export, type_position, at_import_site)
                    }
                    None => std_module_markdown(&info.module),
                }
            };
            return Ok(json!({
                "contents": {
                    "kind": "markdown",
                    "value": value
                },
                "range": document.range_json(word.span)
            }));
        }
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                if let Some(SemanticTarget::Declaration(target)) = &occurrence.logical {
                    let mut value = workspace.declaration_hover_markdown(target);
                    if !is_std_prelude_uri(&target.uri) {
                        if let Some(documentation) = workspace.declaration_documentation(target) {
                            value.push_str("\n\n");
                            value.push_str(&documentation);
                        }
                    }
                    return Ok(json!({
                        "contents": {
                            "kind": "markdown",
                            "value": value
                        },
                        "range": document.range_json(word.span)
                    }));
                }
            }
        }
        if let Some(declaration) = document.declaration_for_word(word) {
            let mut value = format!(
                "{} `{}`\n\n```tsp\n{}\n```",
                declaration.kind.label(),
                declaration.name,
                declaration.detail
            );
            if let Some(documentation) =
                doc_comment_markdown(&document.text, declaration.full_span.start)
            {
                value.push_str("\n\n");
                value.push_str(&documentation);
            }
            return Ok(json!({
                "contents": {
                    "kind": "markdown",
                    "value": value
                },
                "range": document.range_json(word.span)
            }));
        }
        let Some(documentation) = (!word.member)
            .then(|| analysis::keyword_documentation_for(&word.text, self.locale))
            .flatten()
        else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "contents": {
                "kind": "markdown",
                "value": documentation
            },
            "range": document.range_json(word.span)
        }))
    }

    fn definition(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if analysis::annotation_at_sign_at(&document.text, offset) {
            return Ok(Value::Null);
        }
        let annotation_origin = analysis::annotation_name_span_at(&document.text, offset);
        let module = "std/operator";
        let mut operator_definitions: Vec<_> = document
            .analysis
            .iter()
            .flat_map(|analysis| &analysis.operators)
            .filter(|(span, _)| span.start <= offset && offset < span.end)
            .filter_map(|(_, protocol)| stdlib_files::file(module)?.declaration_span(protocol.name()))
            .map(|span| json!({"uri": stdlib_files::file_uri(module), "range": stdlib_files::range_json(module, span)}))
            .collect();
        if operator_definitions.len() == 1 {
            return Ok(operator_definitions.remove(0));
        }
        if !operator_definitions.is_empty() {
            return Ok(Value::Array(operator_definitions));
        }
        if let Some(specifier) = analysis::module_specifier_at(&document.text, offset) {
            let target = self.module_target(&document.uri, &specifier.value);
            return Ok(target
                .map(|uri| self.module_definition_response(document, uri, specifier.full_span))
                .unwrap_or(Value::Null));
        }
        if let Some(reference) = document
            .analysis
            .iter()
            .flat_map(|analysis| &analysis.module_references)
            .find(|reference| reference.span.start <= offset && offset < reference.span.end)
        {
            let target = self.module_target(&document.uri, &reference.source);
            let origin_span = analysis::module_specifier_at(&document.text, offset)
                .map(|specifier| specifier.full_span)
                .unwrap_or(reference.span);
            return Ok(target
                .map(|uri| self.module_definition_response(document, uri, origin_span))
                .unwrap_or(Value::Null));
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        if !word.member && word.text == "this" {
            let Some(analysis) = document.analysis.as_ref() else {
                return Ok(Value::Null);
            };
            let Some(index) = analysis.enclosing_this_declaration(word.span.start) else {
                return Ok(Value::Null);
            };
            let Some(declaration) = analysis.declarations.get(index) else {
                return Ok(Value::Null);
            };
            return Ok(self.definition_with_annotation_origin(
                document,
                annotation_origin,
                json!({
                    "uri": document.uri,
                    "range": document.range_json(declaration.span)
                }),
            ));
        }
        if let Some(definition) = self.std_definition_for_word(document, word) {
            return Ok(self.definition_with_annotation_origin(
                document,
                annotation_origin,
                definition,
            ));
        }
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                return Ok(self.definition_with_annotation_origin(
                    document,
                    annotation_origin,
                    workspace
                        .definition_json(&occurrence)
                        .unwrap_or(Value::Null),
                ));
            }
        }
        let Some(declaration) = document.declaration_for_word(word) else {
            return Ok(Value::Null);
        };
        Ok(self.definition_with_annotation_origin(
            document,
            annotation_origin,
            json!({
                "uri": document.uri,
                "range": document.range_json(declaration.span)
            }),
        ))
    }

    fn definition_with_annotation_origin(
        &self,
        document: &Document,
        origin: Option<Span>,
        location: Value,
    ) -> Value {
        let Some(origin) = origin else {
            return location;
        };
        if !self.definition_link_support {
            return location;
        }
        let Some(object) = location.as_object() else {
            return location;
        };
        let Some(uri) = object.get("uri").and_then(Value::as_str) else {
            return location;
        };
        let Some(range) = object.get("range") else {
            return location;
        };
        json!([{
            "originSelectionRange": document.range_json(origin),
            "targetUri": uri,
            "targetRange": range,
            "targetSelectionRange": range
        }])
    }

    /// Definition of a standard-library symbol, resolved the way TypeScript
    /// resolves it: a value position points at the namespace, a type position at
    /// the interface.
    fn std_definition_for_word(&self, document: &Document, word: &analysis::Word) -> Option<Value> {
        let analysis = document.analysis.as_ref()?;
        let info = analysis.std_word_info(word)?;
        if word.member {
            let span = if let Some(member) = info.qualified_enum_member.as_ref() {
                stdlib_files::file(&info.module)?
                    .enum_member_span(&member.enum_name, &member.member_name)?
            } else if let (Some(enum_name), Some(member)) =
                (info.enum_name.as_deref(), info.enum_member)
            {
                stdlib_files::file(&info.module)?.enum_member_span(enum_name, member.name)?
            } else if let Some(member) = info.namespace_member.as_ref() {
                member.span
            } else if let Some(member) = info.prelude_member.as_ref() {
                member.span
            } else if let (Some(contract), Some(member)) = (info.contract, info.member) {
                stdlib_files::file(contract.specifier)?.member_span(contract.name, member.name)?
            } else {
                return None;
            };
            let uri = stdlib_files::file_uri(&info.module)?;
            let range = stdlib_files::range_json(&info.module, span)?;
            return Some(json!({"uri": uri, "range": range}));
        }
        let export = info.export?;
        if analysis.is_import_site(word) {
            return None;
        }
        let module = info.module.as_str();
        let file = stdlib_files::file(module)?;
        let interface =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Interface);
        let enumeration =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Enum);
        let namespace =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Namespace);
        let interface_and_namespace = interface && namespace;
        let enum_and_namespace = enumeration && namespace;
        if !(interface_and_namespace || enum_and_namespace) {
            return None;
        }
        let type_position = analysis::is_type_position(&document.text, word.span.start);
        let (preferred, fallback) = if type_position {
            if interface_and_namespace {
                (
                    stdlib_files::DeclarationKind::Interface,
                    stdlib_files::DeclarationKind::Namespace,
                )
            } else {
                (
                    stdlib_files::DeclarationKind::Enum,
                    stdlib_files::DeclarationKind::Namespace,
                )
            }
        } else {
            (
                stdlib_files::DeclarationKind::Namespace,
                if interface_and_namespace {
                    stdlib_files::DeclarationKind::Interface
                } else {
                    stdlib_files::DeclarationKind::Enum
                },
            )
        };
        let span = file
            .declaration_span_of_kind(export.name, preferred)
            .or_else(|| file.declaration_span_of_kind(export.name, fallback))?;
        let uri = stdlib_files::file_uri(module)?;
        let range = stdlib_files::range_json(module, span)?;
        Some(json!({"uri": uri, "range": range}))
    }

    fn type_definition(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if analysis::annotation_at_sign_at(&document.text, offset) {
            return Ok(Value::Null);
        }
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                return Ok(workspace
                    .type_definition_json(&occurrence)
                    .unwrap_or(Value::Null));
            }
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        let Some(type_index) = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.type_definition(word))
        else {
            return Ok(Value::Null);
        };
        let Some(declaration) = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.declarations.get(type_index))
        else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "uri": document.uri,
            "range": document.range_json(declaration.span)
        }))
    }

    fn references(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let include_declaration = params
            .pointer("/context/includeDeclaration")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                if let Some(locations) = workspace.references_json(&occurrence, include_declaration)
                {
                    return Ok(Value::Array(locations));
                }
            }
        }
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let locations = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.analysis_source, target, include_declaration)
            .into_iter()
            .map(|span| {
                json!({
                    "uri": document.uri,
                    "range": document.range_json(span)
                })
            })
            .collect::<Vec<_>>();
        Ok(Value::Array(locations))
    }

    fn document_highlights(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                if let Some(highlights) = workspace.document_highlights_json(&occurrence) {
                    return Ok(Value::Array(highlights));
                }
            }
        }
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let declaration_span = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.declarations.get(target))
            .map(|declaration| declaration.span);
        let highlights = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.analysis_source, target, true)
            .into_iter()
            .map(|span| {
                json!({
                    "range": document.range_json(span),
                    "kind": if declaration_span == Some(span) || span_is_write(&document.text, span) {
                        3
                    } else {
                        2
                    }
                })
            })
            .collect::<Vec<_>>();
        Ok(Value::Array(highlights))
    }

    fn folding_ranges(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let ranges = document
            .analysis
            .as_ref()
            .map(|analysis| {
                analysis
                    .folding_ranges
                    .iter()
                    .filter_map(|range| {
                        let start = document
                            .line_index
                            .position(&document.text, range.span.start)
                            .0;
                        let end = document
                            .line_index
                            .position(&document.text, range.span.end.saturating_sub(1))
                            .0;
                        (start < end).then(|| {
                            json!({
                                "startLine": start,
                                "endLine": end,
                                "kind": "region"
                            })
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Ok(Value::Array(ranges))
    }

    fn selection_ranges(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(analysis) = document.analysis.as_ref() else {
            return Ok(Value::Null);
        };
        let Some(positions) = params.get("positions").and_then(Value::as_array) else {
            return Ok(Value::Null);
        };
        let ranges = positions
            .iter()
            .filter_map(|position| range_offset(document, Some(position)))
            .map(|offset| selection_range_json(document, analysis, offset))
            .collect::<Vec<_>>();
        Ok(Value::Array(ranges))
    }

    fn completion(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!({"isIncomplete": false, "items": []}));
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(json!({"isIncomplete": false, "items": []}));
        };
        let annotation_fallback = analysis::annotation_completion_prefix(&document.text, offset)
            .map(|prefix| {
                let mut completions = analysis::builtin_annotation_completions(&prefix);
                if let Some(document_analysis) = document.analysis.as_ref() {
                    if let Some(document_completions) =
                        document_analysis.annotation_completions(&document.text, offset)
                    {
                        completions.extend(document_completions);
                    }
                }
                completions.sort_by(|left, right| left.label.cmp(&right.label));
                completions.dedup_by(|left, right| left.label == right.label);
                completions
            });
        let annotation_context = annotation_fallback.is_some();
        let completion_needs_recovery = document.analysis.is_none()
            || document
                .diagnostics
                .iter()
                .any(|(_, phase)| matches!(phase, CheckPhase::Parse));
        let prelude_fallback = completion_needs_recovery
            .then(|| analysis::prelude_member_completions(&document.text, offset))
            .flatten();
        let local_fallback = if completion_needs_recovery {
            analysis::local_completions(&document.text, offset)
        } else {
            Vec::new()
        };
        if let Some(specifier) = analysis::module_specifier_at(&document.text, offset) {
            let mut completions = if specifier.prefix.starts_with('.') {
                self.relative_module_completions(&document.uri, &specifier.prefix)
            } else {
                analysis::std_context_completions(&document.text, offset).unwrap_or_default()
            };
            if specifier.prefix.is_empty() {
                completions.extend(self.relative_module_completions(&document.uri, "./"));
            }
            completions.sort_by(|left, right| left.label.cmp(&right.label));
            let items = completions
                .into_iter()
                .map(|completion| {
                    let label = completion.label;
                    let new_text = if !specifier.closed && !label.ends_with('/') {
                        format!("{label}{}", specifier.quote)
                    } else {
                        label.clone()
                    };
                    let mut item = json!({
                        "label": label.clone(),
                        "kind": completion.kind,
                        "detail": completion.detail,
                        "textEdit": {
                            "range": document.range_json(specifier.span),
                            "newText": new_text
                        }
                    });
                    if let Some(documentation) =
                        self.module_completion_documentation(&document.uri, &label)
                    {
                        item["documentation"] = json!({
                            "kind": "markdown",
                            "value": documentation
                        });
                    }
                    item
                })
                .collect::<Vec<_>>();
            return Ok(json!({
                "isIncomplete": false,
                "items": items
            }));
        }
        if analysis::offset_inside_string_or_comment(&document.text, offset) {
            return Ok(json!({"isIncomplete": false, "items": []}));
        }
        let completion = document
            .analysis
            .clone()
            .filter(|_| {
                let offset = offset.min(document.text.len());
                let prefix_start = analysis::word_prefix_start(&document.text, offset);
                if analysis::completion_receiver(&document.text, prefix_start).0 {
                    return false;
                }
                let start = offset.saturating_sub(1);
                let end = (offset + 1).min(document.text.len());
                document.analysis_source.get(start..end) == document.text.get(start..end)
            })
            .map(|analysis| (document.analysis_source.clone(), analysis))
            .or_else(|| document.completion_analysis(offset, self.compilation_target));
        let mut auto_workspace: Option<SemanticWorkspace> = None;
        let completions = if let Some((analysis_source, completion_analysis)) = completion {
            let snapshot = SymbolSnapshot::new(
                document.uri.clone(),
                document.text.clone(),
                analysis_source.clone(),
                completion_analysis.clone(),
            );
            let workspace = self.semantic_workspace_with_override(Some(snapshot));
            let completions = workspace
                .snapshot(&document.uri)
                .map(|snapshot| {
                    workspace
                        .annotation_completions(snapshot, &analysis_source, offset)
                        .or_else(|| workspace.member_completions(snapshot, &document.text, offset))
                        .unwrap_or_else(|| {
                            completion_analysis.completions_with(
                                &analysis_source,
                                offset,
                                |prefix, completions| {
                                    workspace.complete_prelude(
                                        snapshot,
                                        offset,
                                        prefix,
                                        completions,
                                    )
                                },
                            )
                        })
                })
                .unwrap_or_else(|| completion_analysis.completions(&analysis_source, offset));
            auto_workspace = Some(workspace);
            completions
        } else {
            annotation_fallback
                .clone()
                .or(prelude_fallback.clone())
                .or_else(|| analysis::std_context_completions(&document.analysis_source, offset))
                .unwrap_or_default()
        };
        let completions = if let Some(annotation_completions) = annotation_fallback
            .as_ref()
            .filter(|completions| !completions.is_empty())
        {
            annotation_completions.clone()
        } else if let Some(prelude_completions) = prelude_fallback
            .as_ref()
            .filter(|completions| !completions.is_empty())
        {
            prelude_completions.clone()
        } else if completions.is_empty() {
            annotation_fallback
                .or(prelude_fallback)
                .unwrap_or(completions)
        } else {
            completions
        };
        let completions = if local_fallback.is_empty() {
            completions
        } else {
            let mut merged = completions;
            let mut seen = merged
                .iter()
                .map(|completion| completion.label.clone())
                .collect::<HashSet<_>>();
            for completion in local_fallback {
                if seen.insert(completion.label.clone()) {
                    merged.push(completion);
                }
            }
            merged.sort_by(|left, right| left.label.cmp(&right.label));
            merged
        };
        let mut items = completions
            .into_iter()
            .map(|completion| {
                json!({
                    "label": completion.label,
                    "kind": completion.kind,
                    "detail": completion.detail
                })
            })
            .collect::<Vec<_>>();
        let prefix_start = analysis::word_prefix_start(&document.text, offset);
        let prefix = document
            .text
            .get(prefix_start..offset.min(document.text.len()))
            .unwrap_or("");
        if !prefix.is_empty() && !analysis::completion_receiver(&document.text, prefix_start).0 {
            let auto_workspace = auto_workspace.unwrap_or_else(|| {
                self.semantic_workspace_with_override(document.snapshot.as_deref().cloned())
            });
            let auto_items = crate::auto_import::completion_items(
                &auto_workspace,
                &document.uri,
                &document.text,
                &document.line_index,
                offset,
            );
            let auto_labels = auto_items
                .iter()
                .filter_map(|item| item["label"].as_str().map(str::to_owned))
                .collect::<HashSet<_>>();
            let existing = items
                .iter()
                .filter_map(|item| item["label"].as_str().map(str::to_owned))
                .collect::<HashSet<_>>();
            if annotation_context {
                // Auto-import items carry the import edit and documentation, so
                // they replace the builtin annotation placeholders.
                items.retain(|item| {
                    item["label"]
                        .as_str()
                        .is_none_or(|label| !auto_labels.contains(label))
                });
                items.extend(auto_items);
            } else {
                items.extend(auto_items.into_iter().filter(|item| {
                    item["label"]
                        .as_str()
                        .is_none_or(|label| !existing.contains(label))
                }));
            }
        }
        Ok(json!({
            "isIncomplete": false,
            "items": items
        }))
    }

    fn module_completion_documentation(&self, from_uri: &str, specifier: &str) -> Option<String> {
        self.module_documentation(from_uri, specifier)
    }

    fn relative_module_completions(&self, uri: &str, prefix: &str) -> Vec<analysis::Completion> {
        let Some(current_file) = file_uri_path(uri) else {
            return Vec::new();
        };
        if !(prefix.starts_with("./") || prefix.starts_with("../")) {
            return Vec::new();
        }
        let parent = prefix
            .rfind('/')
            .map(|index| prefix[..index + 1].to_owned())
            .unwrap_or_else(|| format!("{prefix}/"));
        let Some(base_directory) = current_file.parent() else {
            return Vec::new();
        };
        let directory = normalize_path(&base_directory.join(&parent));
        let current_file = normalize_path(&current_file);
        let mut entries = BTreeMap::<String, analysis::Completion>::new();

        let mut add = |name: &str, folder: bool| {
            if (!folder
                && (!name.ends_with(".tsp")
                    || normalize_path(&directory.join(name)) == current_file))
                || name.starts_with('.')
            {
                return;
            }
            let label = if folder {
                format!("{parent}{name}/")
            } else {
                let module_name = name
                    .strip_suffix(".d.tsp")
                    .or_else(|| name.strip_suffix(".tsp"))
                    .unwrap_or(name);
                format!("{parent}{module_name}")
            };
            if label.starts_with(prefix) {
                entries.insert(
                    label.clone(),
                    analysis::Completion {
                        label,
                        kind: if folder { 19 } else { 17 },
                        detail: name.to_owned(),
                    },
                );
            }
        };

        let cached_directory_entries = self
            .module_directory_entries_cache
            .borrow()
            .get(&directory)
            .cloned();
        let directory_entries = if let Some(entries) = cached_directory_entries {
            entries
        } else {
            let entries = self.directory_entries(&directory);
            self.module_directory_entries_cache
                .borrow_mut()
                .insert(directory.clone(), entries.clone());
            entries
        };
        for (name, folder) in directory_entries {
            add(&name, folder);
        }

        for document in self
            .documents
            .values()
            .chain(self.workspace_documents.values())
        {
            let path = normalize_path(&document.source_path);
            let Ok(relative) = path.strip_prefix(&directory) else {
                continue;
            };
            let mut components = relative.components();
            let Some(component) = components.next() else {
                continue;
            };
            let name = component.as_os_str().to_string_lossy();
            add(&name, components.next().is_some());
        }

        entries.into_values().collect()
    }

    fn module_documentation(&self, from_uri: &str, specifier: &str) -> Option<String> {
        let uri = self.module_target(from_uri, specifier)?;
        let key = canonical_uri(&uri);
        if let Some(documentation) = self.module_documentation_cache.borrow().get(&key) {
            return documentation.clone();
        }
        let documentation = if tsp::stdlib::is_std_specifier(specifier) {
            stdlib_files::file(specifier).map(|file| file.source.to_owned())
        } else {
            self.module_source_uri(&uri)
        }
        .and_then(|source| tsp::extract_module_doc_comment(&source));
        self.module_documentation_cache
            .borrow_mut()
            .insert(key, documentation.clone());
        documentation
    }

    fn invalidate_module_documentation(&self, uri: &str) {
        self.module_documentation_cache
            .borrow_mut()
            .remove(&canonical_uri(uri));
    }

    fn signature_help(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(help) = self.signature_help_at(document, offset) else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "signatures": help
                .signatures
                .iter()
                .map(|signature| {
                    json!({
                        "label": signature.label,
                        "parameters": signature
                            .parameters
                            .iter()
                            .map(|parameter| json!({
                                "label": parameter.label
                            }))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>(),
            "activeSignature": help.active_signature,
            "activeParameter": help.active_parameter
        }))
    }

    fn signature_help_at(
        &self,
        document: &Document,
        offset: usize,
    ) -> Option<analysis::SignatureHelp> {
        if let Some(analysis) = document.analysis.as_ref() {
            return self
                .semantic_workspace()
                .signature_help(&document.uri, &document.analysis_source, analysis, offset)
                .or_else(|| analysis.signature_help(&document.analysis_source, offset));
        }
        let (recovered, source_file) =
            analysis::parse_recovering_for_path(&document.text, offset, &document.source_path)?;
        let filtered = filter_source_file(&source_file, self.compilation_target);
        let analysis_source = filtered.masked_source(&recovered);
        let recovered_analysis = Analysis::new(&analysis_source, &filtered.source_file);
        self.semantic_workspace_with_override(Some(SymbolSnapshot::new(
            document.uri.clone(),
            document.text.clone(),
            analysis_source.clone(),
            recovered_analysis.clone(),
        )))
        .signature_help(&document.uri, &analysis_source, &recovered_analysis, offset)
        .or_else(|| recovered_analysis.signature_help(&analysis_source, offset))
    }

    fn inlay_hints(&mut self, params: Value) -> Result<Value, String> {
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Ok(json!([]));
        };
        let Some(range) = params.get("range") else {
            return Ok(json!([]));
        };
        let result = {
            let Some(document) = self.documents.get(&uri) else {
                return Ok(json!([]));
            };
            let (Some(start), Some(end)) = (
                range_offset(document, range.get("start")),
                range_offset(document, range.get("end")),
            ) else {
                return Ok(json!([]));
            };
            if end < start {
                return Ok(json!([]));
            }
            if !document.parse_valid {
                let Some((previous_text, hints)) = self.inlay_hint_cache.get(&uri) else {
                    return Ok(json!([]));
                };
                if !document.text.starts_with(previous_text) {
                    return Ok(json!([]));
                }
                return Ok(Value::Array(
                    hints
                        .iter()
                        .filter(|hint| hint_in_range(hint, document, start, end))
                        .cloned()
                        .collect(),
                ));
            }
            self.compute_inlay_hints(document, start, end)
        };
        if let Ok(Value::Array(hints)) = &result {
            if let Some(document) = self.documents.get(&uri) {
                self.inlay_hint_cache
                    .insert(uri, (document.text.clone(), hints.clone()));
            }
        }
        result
    }

    fn compute_inlay_hints(
        &self,
        document: &Document,
        start: usize,
        end: usize,
    ) -> Result<Value, String> {
        let Some(analysis) = document.analysis.as_ref() else {
            return Ok(json!([]));
        };
        let mut seen_positions = HashSet::new();
        let mut hints = analysis
            .declarations
            .iter()
            .filter(|declaration| {
                start <= declaration.span.end
                    && declaration.span.end <= end
                    && is_unannotated_let_or_const(&document.text, declaration)
            })
            .filter_map(|declaration| {
                let type_name = declaration.type_name.as_deref()?.trim();
                if type_name.is_empty() || !seen_positions.insert(declaration.span.end) {
                    return None;
                }
                Some(json!({
                    "position": document.position_json(declaration.span.end),
                    "label": format!(": {type_name}"),
                    "kind": 1
                }))
            })
            .collect::<Vec<_>>();
        for (offset, ty) in analysis.arrow_returns.iter().chain(&analysis.macro_returns) {
            if start <= *offset && *offset <= end && seen_positions.insert(*offset) {
                hints.push(json!({
                    "position": document.position_json(*offset),
                    "label": format!(": {ty}"),
                    "kind": 1
                }));
            }
        }
        for call in &analysis.call_sites {
            let Some(help) = self.call_signature_help_at(document, call) else {
                continue;
            };
            let Some(signature) = help.signatures.get(help.active_signature) else {
                continue;
            };
            for argument in &call.arguments {
                if argument.is_spread
                    || argument.span.start < start
                    || argument.span.end > end
                    || argument_has_explicit_name(&document.analysis_source, argument.span.start)
                {
                    continue;
                }
                let Some(name) = signature_argument_name(signature, argument.index) else {
                    continue;
                };
                if !seen_positions.insert(argument.span.start) {
                    continue;
                }
                hints.push(json!({
                    "position": document.position_json(argument.span.start),
                    "label": format!("{name}:"),
                    "kind": 2,
                    "paddingRight": true
                }));
            }
        }
        hints.sort_by_key(|hint| {
            hint.pointer("/position/line")
                .and_then(Value::as_u64)
                .zip(hint.pointer("/position/character").and_then(Value::as_u64))
        });
        Ok(Value::Array(hints))
    }

    fn call_signature_help_at(
        &self,
        document: &Document,
        call: &analysis::CallSite,
    ) -> Option<analysis::SignatureHelp> {
        let mut offsets = vec![call.span.end.saturating_sub(1)];
        offsets.extend(
            call.arguments
                .iter()
                .rev()
                .map(|argument| argument.span.start),
        );
        offsets.into_iter().find_map(|offset| {
            let help = self.signature_help_at(document, offset)?;
            (help.active_signature < help.signatures.len()).then_some(help)
        })
    }

    fn prepare_rename(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                let placeholder = occurrence.rename_placeholder();
                if !occurrence.can_rename()
                    || !is_identifier(&placeholder)
                    || analysis::is_reserved_word(&placeholder)
                {
                    return Ok(Value::Null);
                }
                return Ok(json!({
                    "range": document.range_json(word.span),
                    "placeholder": placeholder
                }));
            }
        }
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let declaration = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.declarations.get(target));
        let Some(declaration) = declaration else {
            return Ok(Value::Null);
        };
        if analysis::is_reserved_word(&declaration.name) {
            return Ok(Value::Null);
        }
        Ok(json!({
            "range": document.range_json(word.span),
            "placeholder": declaration.name
        }))
    }

    fn rename(&self, params: Value) -> Result<Value, String> {
        let Some(new_name) = params.get("newName").and_then(Value::as_str) else {
            return Err("rename requires a newName".to_owned());
        };
        if !is_identifier(new_name) {
            return Err(format!("`{new_name}` is not a valid TSP identifier"));
        }
        if analysis::is_reserved_word(new_name) {
            return Err(format!("`{new_name}` is a reserved TSP keyword"));
        }
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                if !occurrence.can_rename() {
                    return Ok(Value::Null);
                }
                return Ok(workspace
                    .rename_json(&occurrence, new_name)?
                    .unwrap_or(Value::Null));
            }
        }
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let analysis = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves");
        let spans = analysis.references(&document.analysis_source, target, true);
        assert_local_rename_conflicts(analysis, target, &spans, new_name, &document.uri)?;
        let edits = spans
            .into_iter()
            .map(|span| {
                json!({
                    "range": document.range_json(span),
                    "newText": new_name
                })
            })
            .collect::<Vec<_>>();
        let mut changes = Map::new();
        changes.insert(document.uri.clone(), Value::Array(edits));
        Ok(json!({ "changes": changes }))
    }

    fn document_symbols(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        Ok(Value::Array(
            document
                .analysis
                .as_ref()
                .map(|analysis| {
                    analysis
                        .outline
                        .iter()
                        .map(|symbol| document.outline_json(symbol))
                        .collect()
                })
                .unwrap_or_default(),
        ))
    }

    fn workspace_symbols(&self, params: Value) -> Result<Value, String> {
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let mut symbols = Vec::new();
        let workspace = self.semantic_workspace();
        let mut snapshots = workspace.snapshots.values().collect::<Vec<_>>();
        snapshots.sort_by(|left, right| left.uri.cmp(&right.uri));
        for snapshot in snapshots {
            collect_snapshot_workspace_symbols(
                snapshot,
                &snapshot.analysis.outline,
                &query,
                None,
                &mut symbols,
            );
        }
        Ok(Value::Array(symbols))
    }

    fn code_actions(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!([]));
        };
        let diagnostics = params
            .pointer("/context/diagnostics")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut actions = Vec::new();
        let mut using_await_starts = HashSet::new();
        for diagnostic in diagnostics {
            let code = diagnostic.get("code").and_then(Value::as_str).unwrap_or("");
            let Some(offset) = range_offset(
                document,
                diagnostic.get("range").and_then(|range| range.get("start")),
            ) else {
                continue;
            };
            let message = diagnostic
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let fixes = if let Some(fix) = std_import_fix(document, offset, code)
                .or_else(|| self.module_import_fix(document, offset, code, message))
                .or_else(|| using_await_fix(document, offset, code, message))
                .or_else(|| override_member_fix(document, offset, code))
                .or_else(|| non_exhaustive_match_fix(document, offset, code, message))
            {
                vec![fix]
            } else {
                self.auto_import_fixes(document, code, message)
            };
            for fix in fixes {
                if fix.title == USING_AWAIT_FIX_TITLE && !using_await_starts.insert(fix.span.start)
                {
                    continue;
                }
                actions.push(json!({
                    "title": fix.title,
                    "kind": "quickfix",
                    "diagnostics": [diagnostic],
                    "isPreferred": true,
                    "edit": {
                        "changes": {
                            document.uri.clone(): [{
                                    "range": edit_range_json(document, fix.span),
                                "newText": fix.new_text
                            }]
                        }
                    }
                }));
            }
        }
        Ok(Value::Array(actions))
    }

    fn auto_import_fixes(
        &self,
        document: &Document,
        code: &str,
        message: &str,
    ) -> Vec<StdImportFix> {
        let Some((name, context)) = auto_import_diagnostic_target(code, message) else {
            return Vec::new();
        };
        let workspace = self.semantic_workspace();
        let mut seen = HashSet::new();
        let mut fixes = Vec::new();
        for candidate in crate::auto_import::collect_candidates(&workspace, &document.uri) {
            if candidate.name != name
                || !crate::auto_import::context_matches(&candidate, context)
                || !seen.insert(candidate.specifier.clone())
            {
                continue;
            }
            let edit = crate::auto_import::plan_import_edit(&document.text, &candidate);
            fixes.push(StdImportFix {
                title: format!("Import `{name}` from `{}`", candidate.specifier),
                span: edit.span,
                new_text: edit.new_text,
            });
        }
        fixes
    }

    fn module_import_fix(
        &self,
        document: &Document,
        offset: usize,
        code: &str,
        message: &str,
    ) -> Option<StdImportFix> {
        if !matches!(code, "module-export-missing" | "module-export-kind") {
            return None;
        }
        let source_file = document.parse_syntax().ok()?;
        let mut imports = Vec::new();
        collect_imports(&source_file.statements, &mut imports);
        let import = imports.into_iter().find(|import| {
            !tsp::stdlib::is_std_specifier(&import.source.value)
                && import.named_imports.iter().any(|specifier| {
                    (specifier.span.start <= offset && offset <= specifier.span.end)
                        || specifier.local.as_ref().is_some_and(|local| {
                            local.span.start <= offset && offset <= local.span.end
                        })
                        || (specifier.imported.span().start <= offset
                            && offset <= specifier.imported.span().end)
                })
        })?;
        let specifier = import.named_imports.iter().find(|specifier| {
            (specifier.span.start <= offset && offset <= specifier.span.end)
                || specifier
                    .local
                    .as_ref()
                    .is_some_and(|local| local.span.start <= offset && offset <= local.span.end)
                || (specifier.imported.span().start <= offset
                    && offset <= specifier.imported.span().end)
        })?;

        if code == "module-export-kind" {
            if message.contains("as a value") && !import.is_type_only && !specifier.is_type_only {
                return Some(StdImportFix {
                    title: "Add `type` to import".to_owned(),
                    span: Span::empty(specifier.imported.span().start),
                    new_text: "type ".to_owned(),
                });
            }
            if message.contains("as a type") {
                return remove_type_import_fix(&document.text, import, specifier);
            }
            return None;
        }

        let target_uri = self.module_target(&document.uri, &import.source.value)?;
        let workspace = self.semantic_workspace();
        let mut names = workspace.export_names(&target_uri, &mut HashSet::new());
        names.sort();
        let imported = module_export_name_text(&specifier.imported);
        let candidate = unique_export_candidate(&names, &imported)?;
        Some(StdImportFix {
            title: format!("Replace with `{candidate}`"),
            span: specifier.imported.span(),
            new_text: candidate,
        })
    }

    fn module_target(&self, from_uri: &str, specifier: &str) -> Option<String> {
        if tsp::stdlib::is_std_specifier(specifier) {
            return stdlib_files::file_uri(specifier);
        }
        let candidates = relative_module_candidates(from_uri, specifier)?;
        candidates.into_iter().find_map(|candidate| {
            let canonical = canonical_uri(&candidate);
            self.documents
                .keys()
                .find(|uri| canonical_uri(uri) == canonical)
                .cloned()
                .or_else(|| {
                    self.workspace_documents
                        .keys()
                        .find(|uri| canonical_uri(uri) == canonical)
                        .cloned()
                })
                .or_else(|| {
                    file_uri_path(&candidate)
                        .filter(|path| self.source_path_exists(path))
                        .map(|_| candidate)
                })
        })
    }

    fn module_definition_response(
        &self,
        document: &Document,
        uri: String,
        origin_span: Span,
    ) -> Value {
        let target_range = json!({
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 0 }
        });
        if self.definition_link_support {
            json!([{
                "originSelectionRange": document.range_json(origin_span),
                "targetUri": uri,
                "targetRange": target_range,
                "targetSelectionRange": target_range
            }])
        } else {
            json!({
                "uri": uri,
                "range": document.range_json(origin_span)
            })
        }
    }

    fn module_source_uri(&self, uri: &str) -> Option<String> {
        let canonical = canonical_uri(uri);
        self.documents
            .values()
            .chain(self.workspace_documents.values())
            .find(|document| canonical_uri(&document.uri) == canonical)
            .map(|document| document.text.clone())
            .or_else(|| file_uri_path(uri).and_then(|path| self.read_source_path(&path)))
    }

    fn semantic_workspace(&self) -> Arc<SemanticWorkspace> {
        if let Some(workspace) = self.cached_workspace.borrow().as_ref() {
            return Arc::clone(workspace);
        }
        let workspace = Arc::new(self.build_workspace(None));
        self.cached_workspace.replace(Some(Arc::clone(&workspace)));
        workspace
    }

    fn semantic_workspace_with_override(
        &self,
        override_snapshot: Option<SymbolSnapshot>,
    ) -> SemanticWorkspace {
        self.build_workspace(override_snapshot)
    }

    fn build_workspace(&self, override_snapshot: Option<SymbolSnapshot>) -> SemanticWorkspace {
        let mut workspace = SemanticWorkspace::default();
        for document in self.documents.values() {
            let canonical = canonical_uri(&document.uri);
            workspace.open_uris.insert(canonical);
            if let Some(snapshot) = SymbolSnapshot::from_document(document) {
                workspace.insert_snapshot(snapshot);
            }
        }
        if let Some(snapshot) = override_snapshot {
            workspace.open_uris.insert(canonical_uri(&snapshot.uri));
            workspace.insert_snapshot(Arc::new(snapshot));
        }

        for document in self.workspace_documents.values() {
            if !workspace.open_uris.contains(&canonical_uri(&document.uri)) {
                if let Some(snapshot) = SymbolSnapshot::from_document(document) {
                    workspace.insert_snapshot(snapshot);
                }
            }
        }
        let mut pending = workspace.snapshots.keys().cloned().collect::<Vec<_>>();
        let mut expanded = HashSet::new();
        while let Some(uri) = pending.pop() {
            if !expanded.insert(uri.clone()) {
                continue;
            }
            let references = workspace
                .snapshots
                .get(&uri)
                .map(|snapshot| {
                    snapshot
                        .analysis
                        .module_references
                        .iter()
                        .map(|reference| reference.source.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for specifier in references {
                let Some(candidates) = relative_module_candidates(&uri, &specifier) else {
                    continue;
                };
                for candidate in candidates {
                    let canonical = canonical_uri(&candidate);
                    if let Some(existing) = workspace.snapshot_uri_for_canonical(&canonical) {
                        if !expanded.contains(&existing) {
                            pending.push(existing);
                        }
                        break;
                    }
                    if workspace.open_uris.contains(&canonical) {
                        break;
                    }
                    let Some(path) = file_uri_path(&candidate) else {
                        continue;
                    };
                    let path = normalize_path(&path);
                    if !self.source_path_exists(&path) {
                        continue;
                    }
                    let Some(text) = self.read_source_path(&path) else {
                        continue;
                    };
                    let Some((analysis_source, analysis)) =
                        target_analysis(&text, &path, self.compilation_target)
                    else {
                        continue;
                    };
                    let snapshot = Arc::new(SymbolSnapshot::new(
                        path_to_file_uri(&path),
                        text,
                        analysis_source,
                        analysis,
                    ));
                    let snapshot_uri = snapshot.uri.clone();
                    workspace.insert_snapshot(snapshot);
                    pending.push(snapshot_uri);
                    break;
                }
            }
        }
        workspace
    }

    fn document_for_params(&self, params: &Value) -> Option<&Document> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        self.documents
            .get(uri)
            .or_else(|| self.workspace_documents.get(&canonical_uri(uri)))
    }
}

fn folder_paths(folders: &Value) -> impl Iterator<Item = PathBuf> + '_ {
    folders
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|folder| file_uri_path(folder["uri"].as_str()?))
        .map(|path| normalize_path(&path))
}

pub fn run_stdio() -> io::Result<i32> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut server = Server::new();
    server.run(stdin.lock(), stdout.lock())?;
    Ok(server.exit_code())
}

fn lsp_diagnostic(
    index: &LineIndex,
    source: &str,
    diagnostic: &Diagnostic,
    phase: CheckPhase,
) -> Value {
    let ((line, character), (end_line, end_character)) = index.range(source, diagnostic.span);
    let severity = match diagnostic.severity {
        tsp::DiagnosticSeverity::Error => 1,
        tsp::DiagnosticSeverity::Warning => 2,
        tsp::DiagnosticSeverity::Info => 3,
    };
    json!({
        "range": {
            "start": { "line": line, "character": character },
            "end": { "line": end_line, "character": end_character },
        },
        "severity": severity,
        "source": "tsp",
        "message": diagnostic.message,
        "code": diagnostic.code.as_deref().unwrap_or_else(|| if phase == CheckPhase::Project { "module-error" } else { phase.fallback_code() }),
        "data": { "phase": phase.label() },
    })
}

#[derive(Debug, Clone)]
struct HintDiagnostic {
    span: Span,
    code: &'static str,
    message: String,
}

fn editor_hint_diagnostics(
    source: &str,
    path: &Path,
    target: CompilationTarget,
) -> Vec<HintDiagnostic> {
    if path.to_string_lossy().ends_with(".d.tsp") {
        return Vec::new();
    }
    let Ok(source_file) = parse_syntax_for_path(source, path) else {
        return Vec::new();
    };
    let mut diagnostics = tsp::find_unused_imports(&source_file)
        .into_iter()
        .map(|unused| HintDiagnostic {
            span: unused.span,
            code: "unused-import",
            message: format!("`{}` is declared but its value is never read", unused.name),
        })
        .collect::<Vec<_>>();
    diagnostics.extend(
        tsp::find_inactive_target_spans(&source_file, target)
            .into_iter()
            .map(|inactive| HintDiagnostic {
                span: inactive.span,
                code: "inactive-target",
                message: inactive.reason,
            }),
    );
    diagnostics.sort_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end));
    diagnostics
}

fn append_hint_diagnostics(
    diagnostics: &mut Vec<Value>,
    index: &LineIndex,
    source: &str,
    hints: &[HintDiagnostic],
) {
    diagnostics.extend(hints.iter().map(|diagnostic| {
        let ((line, character), (end_line, end_character)) = index.range(source, diagnostic.span);
        json!({
            "range": {
                "start": { "line": line, "character": character },
                "end": { "line": end_line, "character": end_character },
            },
            "severity": 4,
            "tags": [1],
            "source": "tsp",
            "message": diagnostic.message,
            "code": diagnostic.code,
        })
    }));
}

fn analysis_project_signature(analysis: &Analysis) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for reference in &analysis.module_references {
        reference.source.hash(&mut hasher);
    }
    for export in &analysis.exports {
        export.name.hash(&mut hasher);
        export.module_source.hash(&mut hasher);
        export.imported_name.hash(&mut hasher);
        export.is_type_only.hash(&mut hasher);
    }
    for declaration in &analysis.declarations {
        declaration.name.hash(&mut hasher);
        (declaration.kind as u8).hash(&mut hasher);
        declaration.detail.hash(&mut hasher);
        declaration.type_name.hash(&mut hasher);
        declaration.base_type.hash(&mut hasher);
        declaration.alias_target.hash(&mut hasher);
        declaration.import_source.hash(&mut hasher);
        declaration.imported_name.hash(&mut hasher);
        declaration
            .import_kind
            .map(analysis::ImportKind::label)
            .hash(&mut hasher);
        declaration.is_static.hash(&mut hasher);
        declaration.member.hash(&mut hasher);
    }
    hasher.finish()
}

#[derive(Debug, Clone)]
struct Document {
    uri: String,
    source_path: PathBuf,
    version: i64,
    text: String,
    line_index: LineIndex,
    analysis: Option<Analysis>,
    analysis_source: String,
    snapshot: Option<Arc<SymbolSnapshot>>,
    diagnostics: Vec<(Diagnostic, CheckPhase)>,
    project_diagnostics: Vec<(Diagnostic, CheckPhase)>,
    hint_diagnostics: Vec<HintDiagnostic>,
    parse_valid: bool,
    project_signature: u64,
}

impl Document {
    fn new(uri: String, version: i64, text: String, target: CompilationTarget) -> Self {
        let mut document = Self {
            source_path: file_uri_path(&uri).unwrap_or_default(),
            uri,
            version,
            text,
            line_index: LineIndex::new(""),
            analysis: None,
            analysis_source: String::new(),
            snapshot: None,
            diagnostics: Vec::new(),
            project_diagnostics: Vec::new(),
            hint_diagnostics: Vec::new(),
            parse_valid: false,
            project_signature: 0,
        };
        document.reparse(target);
        document
    }

    fn new_workspace(uri: String, version: i64, text: String, target: CompilationTarget) -> Self {
        let mut document = Self {
            source_path: file_uri_path(&uri).unwrap_or_default(),
            uri,
            version,
            text,
            line_index: LineIndex::new(""),
            analysis: None,
            analysis_source: String::new(),
            snapshot: None,
            diagnostics: Vec::new(),
            project_diagnostics: Vec::new(),
            hint_diagnostics: Vec::new(),
            parse_valid: false,
            project_signature: 0,
        };
        document.reparse_workspace(target);
        document
    }

    fn refresh_snapshot(&mut self) {
        self.snapshot = self.analysis.as_ref().map(|analysis| {
            Arc::new(SymbolSnapshot::new(
                self.uri.clone(),
                self.text.clone(),
                self.analysis_source.clone(),
                analysis.clone(),
            ))
        });
    }

    fn reparse(&mut self, target: CompilationTarget) {
        self.line_index = LineIndex::new(&self.text);
        self.analysis = None;
        self.snapshot = None;
        self.hint_diagnostics.clear();
        self.parse_valid = false;
        self.project_signature = 0;
        self.analysis_source.clone_from(&self.text);
        let mut parse_diagnostics = Vec::new();
        let source_file = match self.parse_syntax() {
            Ok(source_file) => {
                self.parse_valid = true;
                source_file
            }
            Err(diagnostics) => {
                parse_diagnostics = diagnostics;
                match tsp::parse_syntax_recovering_for_path(&self.text, &self.source_path) {
                    Ok(source_file) => source_file,
                    Err(_) => {
                        self.diagnostics = parse_diagnostics
                            .into_iter()
                            .map(|diagnostic| (diagnostic, CheckPhase::Parse))
                            .collect();
                        return;
                    }
                }
            }
        };
        self.hint_diagnostics = editor_hint_diagnostics(&self.text, &self.source_path, target);
        let filtered = filter_source_file(&source_file, target);
        self.analysis_source = filtered.masked_source(&self.text);
        if !parse_diagnostics.is_empty() {
            self.analysis = Some(Analysis::new(&self.analysis_source, &filtered.source_file));
            self.refresh_project_signature();
            self.refresh_snapshot();
            let mut diagnostics = parse_diagnostics
                .into_iter()
                .map(|diagnostic| (diagnostic, CheckPhase::Parse))
                .collect::<Vec<_>>();
            diagnostics.extend(
                filtered
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| (diagnostic, CheckPhase::Validate)),
            );
            self.diagnostics = diagnostics;
            return;
        }
        if !filtered.diagnostics.is_empty() {
            self.analysis = Some(Analysis::new(&self.analysis_source, &filtered.source_file));
            self.refresh_project_signature();
            self.refresh_snapshot();
            self.diagnostics = filtered
                .diagnostics
                .into_iter()
                .map(|diagnostic| (diagnostic, CheckPhase::Validate))
                .collect();
            return;
        }
        let mut types = EditorTypes::new();
        let result = check_editor_source(&source_file, &self.text, target, &mut types);
        self.analysis = Some(Analysis::with_types(
            &self.analysis_source,
            &filtered.source_file,
            &types,
        ));
        self.refresh_project_signature();
        self.refresh_snapshot();
        self.diagnostics = result
            .diagnostics
            .into_iter()
            .map(|diagnostic| (diagnostic.diagnostic, diagnostic.phase))
            .collect();
    }

    fn reparse_workspace(&mut self, target: CompilationTarget) {
        self.line_index = LineIndex::new(&self.text);
        self.analysis = None;
        self.snapshot = None;
        self.diagnostics.clear();
        self.hint_diagnostics.clear();
        self.parse_valid = false;
        self.project_signature = 0;
        self.analysis_source.clone_from(&self.text);
        let Ok(source_file) = self.parse_syntax() else {
            return;
        };
        self.parse_valid = true;
        let filtered = filter_source_file(&source_file, target);
        self.analysis_source = filtered.masked_source(&self.text);
        self.analysis = Some(Analysis::new(&self.analysis_source, &filtered.source_file));
        self.refresh_project_signature();
        self.refresh_snapshot();
    }

    fn refresh_project_signature(&mut self) {
        self.project_signature = self
            .analysis
            .as_ref()
            .map(analysis_project_signature)
            .unwrap_or_default();
    }

    fn parse_syntax(&self) -> Result<SourceFile, Vec<Diagnostic>> {
        parse_syntax_for_path(&self.text, &self.source_path)
    }

    fn completion_analysis(
        &self,
        offset: usize,
        target: CompilationTarget,
    ) -> Option<(String, Analysis)> {
        let offset = offset.min(self.text.len());
        let mut recovered = String::with_capacity(self.text.len() + 17);
        recovered.push_str(&self.text[..offset]);
        recovered.push_str("__tsp_completion");
        recovered.push_str(&self.text[offset..]);
        if let Ok(source_file) =
            tsp::parse_syntax_recovering_for_path(&recovered, &self.source_path)
        {
            let filtered = filter_source_file(&source_file, target);
            let masked_source = filtered.masked_source(&recovered);
            let use_raw_source = masked_source
                .get(offset.saturating_sub(1)..=(offset.min(masked_source.len())))
                != recovered.get(offset.saturating_sub(1)..=(offset.min(recovered.len())));
            let use_raw_source = use_raw_source
                || recovered[..offset.min(recovered.len())]
                    .trim_end()
                    .ends_with('.');
            let analysis_source = if use_raw_source {
                recovered.clone()
            } else {
                masked_source
            };
            let analysis_file = if use_raw_source {
                &source_file
            } else {
                &filtered.source_file
            };
            let mut types = EditorTypes::new();
            let _ = tsp::check::check_editor_source(
                analysis_file,
                &analysis_source,
                target,
                &mut types,
            );
            let analysis = Analysis::with_types(&analysis_source, analysis_file, &types);
            return Some((analysis_source.clone(), analysis));
        }

        if self.text.len() > 16 * 1024 {
            return None;
        }
        let placeholder_offset = offset + "__tsp_completion".len();
        let (recovered, source_file) =
            analysis::parse_recovering_for_path(&recovered, placeholder_offset, &self.source_path)?;
        let filtered = filter_source_file(&source_file, target);
        let masked_source = filtered.masked_source(&recovered);
        let use_raw_source = masked_source
            .get(offset.saturating_sub(1)..=(offset.min(masked_source.len())))
            != recovered.get(offset.saturating_sub(1)..=(offset.min(recovered.len())));
        let use_raw_source = use_raw_source
            || recovered[..offset.min(recovered.len())]
                .trim_end()
                .ends_with('.');
        let analysis_source = if use_raw_source {
            recovered.clone()
        } else {
            masked_source
        };
        let analysis_file = if use_raw_source {
            &source_file
        } else {
            &filtered.source_file
        };
        let mut types = EditorTypes::new();
        let _ =
            tsp::check::check_editor_source(analysis_file, &analysis_source, target, &mut types);
        let analysis = Analysis::with_types(&analysis_source, analysis_file, &types);
        Some((analysis_source.clone(), analysis))
    }

    fn offset(&self, params: &Value) -> Option<usize> {
        let position = params.get("position")?;
        let line = position.get("line")?.as_u64()? as usize;
        let character = position.get("character")?.as_u64()? as usize;
        Some(self.line_index.offset(&self.text, line, character))
    }

    fn target_at(&self, offset: usize) -> Option<usize> {
        let word = self.navigation_word_at(offset)?;
        self.analysis.as_ref()?.resolve_word(word)
    }

    fn navigation_word_at(&self, offset: usize) -> Option<&analysis::Word> {
        self.snapshot.as_deref()?.word_at(offset)
    }

    fn declaration_for_word(&self, word: &analysis::Word) -> Option<&analysis::Declaration> {
        let target = self.analysis.as_ref()?.resolve_word(word)?;
        self.analysis.as_ref()?.declarations.get(target)
    }

    fn range_json(&self, span: Span) -> Value {
        let ((start_line, start_character), (end_line, end_character)) =
            self.line_index.range(&self.text, span);
        json!({
            "start": {
                "line": start_line,
                "character": start_character
            },
            "end": {
                "line": end_line,
                "character": end_character
            }
        })
    }

    fn position_json(&self, offset: usize) -> Value {
        let (line, character) = self.line_index.position(&self.text, offset);
        json!({
            "line": line,
            "character": character
        })
    }

    fn outline_json(&self, symbol: &OutlineSymbol) -> Value {
        json!({
            "name": symbol.name,
            "detail": symbol.detail,
            "kind": symbol.kind.lsp_kind(),
            "range": self.range_json(symbol.span),
            "selectionRange": self.range_json(symbol.selection_span),
            "children": symbol
                .children
                .iter()
                .map(|child| self.outline_json(child))
                .collect::<Vec<_>>()
        })
    }

    fn semantic_tokens_json(&self, workspace: &SemanticWorkspace, range: Option<Span>) -> Value {
        let Some(analysis) = &self.analysis else {
            return json!({ "data": [] });
        };

        let mut data = Vec::new();
        let mut previous_line = 0;
        let mut previous_character = 0;
        let snapshot = workspace.snapshot(&self.uri);
        for token in analysis
            .semantic_tokens_with(&self.analysis_source, |word| {
                let snapshot = snapshot?;
                let occurrence = workspace.occurrence_for_word(snapshot, word)?;
                match occurrence.logical.as_ref()? {
                    SemanticTarget::Declaration(target) => {
                        if target.uri == snapshot.uri {
                            return None;
                        }
                        let target = workspace.declaration_ref_from_target(target)?;
                        analysis::semantic_token_type(workspace.declaration(&target)?)
                    }
                    SemanticTarget::Std(target) => target.token_type,
                    SemanticTarget::Module { .. } => None,
                }
            })
            .into_iter()
            .filter(|token| {
                range.is_none_or(|range| {
                    range.start <= token.span.start && token.span.end <= range.end
                })
            })
        {
            let (line, character) = self.line_index.position(&self.text, token.span.start);
            let (end_line, end_character) = self.line_index.position(&self.text, token.span.end);
            if line != end_line || character >= end_character {
                continue;
            }

            let delta_line = line.saturating_sub(previous_line);
            let delta_character = if delta_line == 0 {
                character.saturating_sub(previous_character)
            } else {
                character
            };
            data.extend([
                delta_line as u64,
                delta_character as u64,
                (end_character - character) as u64,
                u64::from(token.token_type.index()),
                0,
            ]);
            previous_line = line;
            previous_character = character;
        }
        json!({ "data": data })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SymbolSnapshot {
    pub(crate) uri: String,
    pub(crate) text: String,
    line_index: LineIndex,
    pub(crate) analysis: Analysis,
    words: Vec<analysis::Word>,
    words_by_text: HashMap<String, Vec<usize>>,
    alias_names: HashSet<String>,
    import_by_span: HashMap<Span, usize>,
    import_source_by_span: HashMap<Span, usize>,
    export_by_span: HashMap<Span, usize>,
    export_source_by_span: HashMap<Span, usize>,
}

impl SymbolSnapshot {
    fn new(uri: String, text: String, words_source: String, analysis: Analysis) -> Self {
        let line_index = LineIndex::new(&text);
        let words = analysis.navigation_words(&words_source);
        let mut words_by_text: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, word) in words.iter().enumerate() {
            words_by_text
                .entry(word.text.clone())
                .or_default()
                .push(index);
        }
        let mut alias_names = HashSet::new();
        for declaration in &analysis.declarations {
            if declaration.import_source.is_some() {
                alias_names.insert(declaration.name.clone());
                if let Some(imported) = declaration.imported_name.as_deref() {
                    alias_names.insert(imported.to_owned());
                }
            }
        }
        for binding in &analysis.exports {
            if binding.name != "*" {
                alias_names.insert(binding.name.clone());
            }
            if let Some(imported) = binding.imported_name.as_deref() {
                alias_names.insert(imported.to_owned());
            }
        }
        let mut snapshot = Self {
            uri,
            text,
            line_index,
            analysis,
            words,
            words_by_text,
            alias_names,
            import_by_span: HashMap::new(),
            import_source_by_span: HashMap::new(),
            export_by_span: HashMap::new(),
            export_source_by_span: HashMap::new(),
        };
        let mut import_by_span = HashMap::new();
        let mut import_source_by_span = HashMap::new();
        for (index, declaration) in snapshot.analysis.declarations.iter().enumerate() {
            if declaration.import_source.is_none() {
                continue;
            }
            import_by_span.entry(declaration.span).or_insert(index);
            if declaration.import_kind == Some(analysis::ImportKind::Named) {
                if let Some(span) = import_source_span(&snapshot, declaration) {
                    import_source_by_span.entry(span).or_insert(index);
                }
            }
        }
        let mut export_by_span = HashMap::new();
        let mut export_source_by_span = HashMap::new();
        for (index, binding) in snapshot.analysis.exports.iter().enumerate() {
            if binding.name == "*" && binding.module_source.is_some() {
                continue;
            }
            export_by_span.entry(binding.span).or_insert(index);
            if let Some(span) = export_source_span(&snapshot, binding) {
                if span != binding.span {
                    export_source_by_span.entry(span).or_insert(index);
                }
            }
        }
        snapshot.import_by_span = import_by_span;
        snapshot.import_source_by_span = import_source_by_span;
        snapshot.export_by_span = export_by_span;
        snapshot.export_source_by_span = export_source_by_span;
        snapshot
    }

    fn from_document(document: &Document) -> Option<Arc<Self>> {
        document.snapshot.clone()
    }

    fn range_json(&self, span: Span) -> Value {
        let ((start_line, start_character), (end_line, end_character)) =
            self.line_index.range(&self.text, span);
        json!({
            "start": {
                "line": start_line,
                "character": start_character
            },
            "end": {
                "line": end_line,
                "character": end_character
            }
        })
    }

    fn word_at(&self, offset: usize) -> Option<&analysis::Word> {
        let position = self.words.partition_point(|word| word.span.start <= offset);
        if position == 0 {
            return None;
        }
        let word = &self.words[position - 1];
        if word.span.start <= offset && offset < word.span.end {
            if word.span.start == offset && position > 1 {
                let previous = &self.words[position - 2];
                if previous.span.end == offset && previous.span.start < offset {
                    return Some(previous);
                }
            }
            return Some(word);
        }
        if word.span.end == offset && word.span.start < offset {
            return Some(word);
        }
        None
    }

    fn declaration_detail(&self, declaration: &analysis::Declaration) -> String {
        if matches!(
            declaration.kind,
            analysis::SymbolKind::Field | analysis::SymbolKind::Property
        ) && declaration.container.as_deref().is_some_and(|name| {
            stdlib_files::is_prelude_class("std", name) && is_std_prelude_uri(&self.uri)
        }) {
            if let Some(text) = self
                .text
                .get(declaration.full_span.start..declaration.full_span.end)
            {
                return text.trim().trim_end_matches(';').to_owned();
            }
        }
        declaration.detail.clone()
    }
}

fn std_module_snapshots() -> &'static HashMap<String, SymbolSnapshot> {
    static SNAPSHOTS: LazyLock<HashMap<String, SymbolSnapshot>> = LazyLock::new(|| {
        stdlib_files::files()
            .filter_map(|file| {
                let file_path = stdlib_files::file_path(file.specifier)?;
                let path = file_uri_path(&file_path.uri)?;
                let source_file = parse_syntax_for_path(&file_path.source, &path).ok()?;
                let analysis = Analysis::new(&file_path.source, &source_file);
                Some((
                    file.specifier.to_owned(),
                    SymbolSnapshot::new(
                        file_path.uri,
                        file_path.source.clone(),
                        file_path.source,
                        analysis,
                    ),
                ))
            })
            .collect()
    });
    &SNAPSHOTS
}

fn std_module_snapshot(module: &str) -> Option<&'static SymbolSnapshot> {
    std_module_snapshots().get(module)
}

fn std_prelude_snapshot() -> Option<&'static SymbolSnapshot> {
    std_module_snapshot("std")
}

fn is_std_prelude_uri(uri: &str) -> bool {
    std_prelude_snapshot().is_some_and(|snapshot| snapshot.uri == uri)
}

#[derive(Debug, Clone)]
struct DeclarationTarget {
    key: String,
    uri: String,
    span: Span,
    name: String,
    kind: analysis::SymbolKind,
    detail: String,
}

#[derive(Debug, Clone)]
enum SemanticTarget {
    Declaration(DeclarationTarget),
    Std(StdDefinition),
    Module { key: String, uri: String },
}

impl SemanticTarget {
    fn key(&self) -> &str {
        match self {
            Self::Declaration(target) => &target.key,
            Self::Std(target) => &target.key,
            Self::Module { key, .. } => key,
        }
    }

    fn declaration(&self) -> Option<&DeclarationTarget> {
        match self {
            Self::Declaration(target) => Some(target),
            Self::Std(_) | Self::Module { .. } => None,
        }
    }

    fn std(&self) -> Option<&StdDefinition> {
        match self {
            Self::Std(target) => Some(target),
            Self::Declaration(_) | Self::Module { .. } => None,
        }
    }

    fn is_prelude_declaration(&self) -> bool {
        self.declaration()
            .is_some_and(|target| is_std_prelude_uri(&target.uri))
    }
}

#[derive(Debug, Clone, Default)]
struct ExportResolution {
    target: Option<SemanticTarget>,
    ambiguous: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OccurrenceRole {
    Source,
    ImportAlias,
    ImportSource,
    ExportAlias,
    ExportSource,
    NamespaceAlias,
    NamespaceMember,
}

#[derive(Debug, Clone)]
struct SemanticOccurrence {
    uri: String,
    span: Span,
    text: String,
    logical: Option<SemanticTarget>,
    binding_key: Option<String>,
    binding_name: Option<String>,
    binding_span: Option<Span>,
    local_alias: bool,
    renamable: bool,
    role: OccurrenceRole,
}

impl SemanticOccurrence {
    fn can_rename(&self) -> bool {
        self.renamable
            && (self.local_alias
                || !self
                    .logical
                    .as_ref()
                    .is_some_and(SemanticTarget::is_prelude_declaration))
    }

    fn rename_placeholder(&self) -> String {
        if self.local_alias {
            return self
                .binding_name
                .clone()
                .unwrap_or_else(|| self.text.clone());
        }
        self.logical
            .as_ref()
            .and_then(SemanticTarget::declaration)
            .map(|target| target.name.clone())
            .unwrap_or_else(|| self.text.clone())
    }
}

#[derive(Debug, Default)]
pub(crate) struct SemanticWorkspace {
    pub(crate) snapshots: HashMap<String, Arc<SymbolSnapshot>>,
    canonical_uris: HashMap<String, String>,
    open_uris: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TypeTarget {
    uri: String,
    declaration_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct DeclarationRef {
    uri: String,
    declaration_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReceiverSide {
    Instance,
    Static,
}

#[derive(Debug, Clone)]
struct ReceiverTarget {
    target: TypeTarget,
    related: Vec<TypeTarget>,
    side: ReceiverSide,
    via_super: bool,
}

impl ReceiverTarget {
    fn new(
        target: TypeTarget,
        mut related: Vec<TypeTarget>,
        side: ReceiverSide,
        via_super: bool,
    ) -> Self {
        related.retain(|candidate| candidate != &target);
        Self {
            target,
            related,
            side,
            via_super,
        }
    }

    fn targets(&self) -> Vec<&TypeTarget> {
        std::iter::once(&self.target)
            .chain(self.related.iter())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NamespaceReceiver {
    Module {
        uri: String,
        specifier: Option<String>,
    },
    Namespace {
        uri: String,
        path: String,
    },
}

#[derive(Debug, Clone)]
struct WorkspaceMember {
    declaring_type: TypeTarget,
    declaration_index: usize,
    name: String,
    kind: analysis::SymbolKind,
    detail: String,
    access: AccessModifier,
    is_static: bool,
    type_name: Option<String>,
    span: Span,
}

fn dedupe_type_targets(targets: Vec<TypeTarget>) -> Vec<TypeTarget> {
    let mut deduped = Vec::new();
    for target in targets {
        if !deduped.contains(&target) {
            deduped.push(target);
        }
    }
    deduped
}

fn declaration_base_types(declaration: &analysis::Declaration) -> Option<Vec<String>> {
    let base_type = declaration.base_type.as_deref()?;
    let bases = analysis::split_top_level_types(base_type, '&');
    (!bases.is_empty()).then_some(bases)
}

fn is_callable_declaration(kind: analysis::SymbolKind) -> bool {
    matches!(
        kind,
        analysis::SymbolKind::Function
            | analysis::SymbolKind::Method
            | analysis::SymbolKind::Constructor
    )
}

fn is_hierarchy_type(kind: analysis::SymbolKind) -> bool {
    matches!(
        kind,
        analysis::SymbolKind::Class | analysis::SymbolKind::Interface
    )
}

fn enclosing_callable_declaration(analysis: &Analysis, offset: usize) -> Option<usize> {
    analysis
        .declarations
        .iter()
        .enumerate()
        .filter(|(_, declaration)| {
            is_callable_declaration(declaration.kind)
                && declaration.full_span.start <= offset
                && offset <= declaration.full_span.end
        })
        .min_by_key(|(_, declaration)| declaration.full_span.len())
        .map(|(index, _)| index)
}

impl SemanticWorkspace {
    fn insert_snapshot(&mut self, snapshot: Arc<SymbolSnapshot>) {
        let uri = snapshot.uri.clone();
        self.canonical_uris.insert(canonical_uri(&uri), uri.clone());
        self.snapshots.insert(uri, snapshot);
    }

    pub(crate) fn snapshot(&self, uri: &str) -> Option<&SymbolSnapshot> {
        if let Some(snapshot) = self.snapshots.get(uri) {
            return Some(snapshot);
        }
        let canonical = canonical_uri(uri);
        if let Some(key) = self.canonical_uris.get(&canonical) {
            if let Some(snapshot) = self.snapshots.get(key) {
                return Some(snapshot);
            }
        }
        std_module_snapshots()
            .values()
            .find(|snapshot| canonical_uri(&snapshot.uri) == canonical)
    }

    fn std_type_target(&self, module: &str, name: &str) -> Option<TypeTarget> {
        let snapshot = std_module_snapshot(module)?;
        let declaration_index = snapshot
            .analysis
            .exports
            .iter()
            .filter(|binding| binding.name == name && binding.module_source.is_none())
            .filter_map(|binding| binding.declaration_index)
            .find(|&index| {
                matches!(
                    snapshot.analysis.declarations[index].kind,
                    analysis::SymbolKind::Class | analysis::SymbolKind::Interface
                )
            })?;
        Some(TypeTarget {
            uri: snapshot.uri.clone(),
            declaration_index,
        })
    }

    /// Resolve a type declared inside a standard-library module, including
    /// types nested in a namespace (for example `Iterator.Object`).
    fn std_type_target_in_module(
        &self,
        module: &str,
        name: &str,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        if let Some((namespace, local)) = name.rsplit_once('.') {
            let snapshot = std_module_snapshot(module)?;
            let declaration_index = self.namespace_member_index(snapshot, namespace, local)?;
            return self.type_target_for_declaration(&snapshot.uri, declaration_index, seen);
        }
        if let Some(target) = self.std_type_target(module, name) {
            return Some(target);
        }
        let snapshot = std_module_snapshot(module)?;
        let declaration_index = snapshot
            .analysis
            .declarations
            .iter()
            .position(|declaration| {
                !declaration.member
                    && declaration.container.is_none()
                    && declaration.name == name
                    && matches!(
                        declaration.kind,
                        analysis::SymbolKind::Class | analysis::SymbolKind::Interface
                    )
            })?;
        Some(TypeTarget {
            uri: snapshot.uri.clone(),
            declaration_index,
        })
    }

    fn std_type_lookup_modules(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
    ) -> Vec<&'static str> {
        let mut modules: Vec<&'static str> = Vec::new();
        let push = |module: &'static str, modules: &mut Vec<&'static str>| {
            if !modules.contains(&module) {
                modules.push(module);
            }
        };
        if let Some(file) = stdlib_files::file("std") {
            push(file.specifier, &mut modules);
        }
        for declaration in snapshot.analysis.declarations.iter().rev() {
            if !declaration.lexical || !span_contains(declaration.scope, offset) {
                continue;
            }
            let Some(source) = declaration.import_source.as_deref() else {
                continue;
            };
            if !tsp::stdlib::is_std_specifier(source) {
                continue;
            }
            let Some(file) = stdlib_files::file(source) else {
                continue;
            };
            push(file.specifier, &mut modules);
        }
        modules
    }

    fn resolve_std_type_targets_from_name(
        &self,
        snapshot: &SymbolSnapshot,
        name: &str,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Vec<TypeTarget> {
        if analysis::has_ast_contract_members(name) {
            return Vec::new();
        }
        for module in self.std_type_lookup_modules(snapshot, offset) {
            if let Some(target) = self.std_type_target_in_module(module, name, seen) {
                return vec![target];
            }
        }
        Vec::new()
    }

    fn std_prelude_type_target(&self, module: &str, name: &str) -> Option<TypeTarget> {
        if !stdlib_files::is_prelude_class(module, name) {
            return None;
        }
        self.std_type_target(module, name)
    }

    fn resolve_prelude_type_name(
        &self,
        snapshot: &SymbolSnapshot,
        name: &str,
        offset: usize,
    ) -> Option<TypeTarget> {
        if let Some((receiver, name)) = name.rsplit_once('.') {
            let target = self.imported_namespace_member(snapshot, offset, receiver, name)?;
            if !target.is_prelude_declaration() {
                return None;
            }
            return self.type_target_for_semantic_target(&target, &mut HashSet::new());
        }
        if snapshot
            .analysis
            .resolve_name(name, offset, false, None)
            .is_some()
        {
            return None;
        }
        self.std_prelude_type_target("std", name)
    }

    fn snapshot_uri_for_canonical(&self, canonical: &str) -> Option<String> {
        self.canonical_uris.get(canonical).cloned()
    }

    fn declaration_ref_from_target(&self, target: &DeclarationTarget) -> Option<DeclarationRef> {
        let snapshot = self.snapshot(&target.uri)?;
        let declaration_index = snapshot
            .analysis
            .declaration_index_for_span(target.span, &target.name)?;
        Some(DeclarationRef {
            uri: snapshot.uri.clone(),
            declaration_index,
        })
    }

    fn declaration_ref_from_item(&self, item: &Value) -> Option<DeclarationRef> {
        let data = item.get("data")?;
        let uri = data.get("uri")?.as_str()?;
        let snapshot = self.snapshot(uri)?;
        let index = data
            .get("declarationIndex")
            .and_then(Value::as_u64)
            .map(|index| index as usize);
        if let Some(index) = index {
            if let Some(declaration) = snapshot.analysis.declarations.get(index) {
                let expected_start = data.get("spanStart").and_then(Value::as_u64);
                let expected_end = data.get("spanEnd").and_then(Value::as_u64);
                if expected_start.is_none_or(|start| declaration.full_span.start == start as usize)
                    && expected_end.is_none_or(|end| declaration.full_span.end == end as usize)
                {
                    return Some(DeclarationRef {
                        uri: snapshot.uri.clone(),
                        declaration_index: index,
                    });
                }
            }
        }
        let start = data.get("spanStart")?.as_u64()? as usize;
        let end = data.get("spanEnd")?.as_u64()? as usize;
        let name = data.get("name").and_then(Value::as_str);
        snapshot
            .analysis
            .declarations
            .iter()
            .position(|declaration| {
                declaration.full_span.start == start
                    && declaration.full_span.end == end
                    && name.is_none_or(|name| declaration.name == name)
            })
            .map(|declaration_index| DeclarationRef {
                uri: snapshot.uri.clone(),
                declaration_index,
            })
    }

    fn hierarchy_item(&self, target: &DeclarationRef) -> Option<Value> {
        let snapshot = self.snapshot(&target.uri)?;
        let declaration = snapshot
            .analysis
            .declarations
            .get(target.declaration_index)?;
        Some(json!({
            "name": declaration.name,
            "kind": declaration.kind.lsp_kind(),
            "detail": declaration.detail,
            "uri": snapshot.uri,
            "range": snapshot.range_json(declaration.full_span),
            "selectionRange": snapshot.range_json(declaration.span),
            "data": {
                "uri": snapshot.uri,
                "declarationIndex": target.declaration_index,
                "spanStart": declaration.full_span.start,
                "spanEnd": declaration.full_span.end,
                "name": declaration.name
            }
        }))
    }

    fn declaration(&self, target: &DeclarationRef) -> Option<&analysis::Declaration> {
        self.snapshot(&target.uri)?
            .analysis
            .declarations
            .get(target.declaration_index)
    }

    fn resolved_declaration_at(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
    ) -> Option<DeclarationRef> {
        let occurrence = self.occurrence_at(snapshot, offset)?;
        self.declaration_ref_from_target(occurrence.logical.as_ref()?.declaration()?)
    }

    fn call_target(
        &self,
        snapshot: &SymbolSnapshot,
        call: &analysis::CallSite,
    ) -> Option<DeclarationRef> {
        let target = self.resolved_declaration_at(snapshot, call.callee_span.start)?;
        let declaration = self.declaration(&target)?;
        if call.is_new && declaration.kind == analysis::SymbolKind::Class {
            let constructor = self
                .snapshot(&target.uri)?
                .analysis
                .declarations
                .iter()
                .position(|member| {
                    member.kind == analysis::SymbolKind::Constructor
                        && member.container_span == Some(declaration.full_span)
                })?;
            return Some(DeclarationRef {
                uri: target.uri,
                declaration_index: constructor,
            });
        }
        is_callable_declaration(declaration.kind).then_some(target)
    }

    fn direct_subtypes(&self, target: &DeclarationRef) -> Vec<DeclarationRef> {
        let mut subtypes = Vec::new();
        for snapshot in self.snapshots.values() {
            for (declaration_index, declaration) in
                snapshot.analysis.declarations.iter().enumerate()
            {
                if !is_hierarchy_type(declaration.kind) {
                    continue;
                }
                let candidate = DeclarationRef {
                    uri: snapshot.uri.clone(),
                    declaration_index,
                };
                if &candidate == target {
                    continue;
                }
                if self.declaration_supertypes(&candidate).contains(target) {
                    subtypes.push(candidate);
                }
            }
        }
        subtypes.sort();
        subtypes.dedup();
        subtypes
    }

    fn declaration_supertypes(&self, target: &DeclarationRef) -> Vec<DeclarationRef> {
        let Some(snapshot) = self.snapshot(&target.uri) else {
            return Vec::new();
        };
        let Some(declaration) = snapshot.analysis.declarations.get(target.declaration_index) else {
            return Vec::new();
        };
        if !is_hierarchy_type(declaration.kind) {
            return Vec::new();
        }
        let bases = declaration_base_types(declaration).unwrap_or_default();
        let mut targets = bases
            .iter()
            .chain(
                snapshot
                    .analysis
                    .implemented_interfaces
                    .get(&target.declaration_index)
                    .into_iter()
                    .flatten(),
            )
            .flat_map(|name| {
                self.resolve_direct_type_targets_from_name(snapshot, name, declaration.span.start)
            })
            .map(|target| DeclarationRef {
                uri: target.uri,
                declaration_index: target.declaration_index,
            })
            .filter(|candidate| candidate != target)
            .collect::<Vec<_>>();
        targets.sort();
        targets.dedup();
        targets
    }

    fn resolve_direct_type_targets_from_name(
        &self,
        snapshot: &SymbolSnapshot,
        name: &str,
        offset: usize,
    ) -> Vec<TypeTarget> {
        let normalized = analysis::normalize_std_type_text(name.trim());
        let trimmed = normalized.as_str();
        if let Some(inner) = trimmed
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return self.resolve_direct_type_targets_from_name(snapshot, inner, offset);
        }
        for separator in ['|', '&'] {
            let parts = analysis::split_top_level_types(trimmed, separator);
            if parts.len() > 1 {
                return parts
                    .iter()
                    .flat_map(|part| {
                        self.resolve_direct_type_targets_from_name(snapshot, part, offset)
                    })
                    .collect();
            }
        }
        let Some(reference) = analysis::TypeReference::parse(trimmed) else {
            return Vec::new();
        };
        if let Some((receiver, name)) = reference.name.rsplit_once('.') {
            if let Some(target) = self.imported_namespace_member(snapshot, offset, receiver, name) {
                return self
                    .type_target_for_semantic_target(&target, &mut HashSet::new())
                    .into_iter()
                    .collect();
            }
        }
        let Some(declaration_index) = snapshot
            .analysis
            .resolve_type_declaration(&reference.name, offset)
        else {
            if let Some(target) = self.resolve_prelude_type_name(snapshot, &reference.name, offset)
            {
                return vec![target];
            }
            return self.resolve_std_type_targets_from_name(
                snapshot,
                &reference.name,
                offset,
                &mut HashSet::new(),
            );
        };
        self.type_target_for_declaration(&snapshot.uri, declaration_index, &mut HashSet::new())
            .into_iter()
            .collect()
    }

    fn export_names(&self, uri: &str, seen: &mut HashSet<String>) -> Vec<String> {
        let canonical = canonical_uri(uri);
        if !seen.insert(canonical) {
            return Vec::new();
        }
        let Some(snapshot) = self.snapshot(uri) else {
            return Vec::new();
        };
        let mut names = HashSet::new();
        for binding in &snapshot.analysis.exports {
            if binding.name != "*" && binding.name != "default" {
                names.insert(binding.name.clone());
            }
        }
        for binding in &snapshot.analysis.exports {
            if binding.name != "*" {
                continue;
            }
            let Some(module_source) = binding.module_source.as_deref() else {
                continue;
            };
            if let Some(exports) = tsp::stdlib::module_exports(module_source) {
                names.extend(exports.iter().map(|export| export.name.to_owned()));
                continue;
            }
            let Some(module_uri) = self.resolve_module_uri(&snapshot.uri, module_source) else {
                continue;
            };
            names.extend(self.export_names(&module_uri, seen));
        }
        let mut names = names.into_iter().collect::<Vec<_>>();
        names.sort();
        names
    }

    fn type_target_for_declaration(
        &self,
        uri: &str,
        declaration_index: usize,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        let key = format!("{uri}:{declaration_index}");
        if !seen.insert(key.clone()) {
            return None;
        }
        let result = (|| {
            let snapshot = self.snapshot(uri)?;
            let declaration = snapshot.analysis.declarations.get(declaration_index)?;
            if declaration.import_source.is_some() {
                let resolution = self.resolve_import_target(snapshot, declaration);
                return self.type_target_for_semantic_target(&resolution.target?, seen);
            }
            if declaration.kind == analysis::SymbolKind::TypeAlias {
                let name = declaration.alias_target.as_deref()?;
                return self.resolve_type_target_from_name(
                    snapshot,
                    name,
                    declaration.span.start,
                    seen,
                );
            }
            matches!(
                declaration.kind,
                analysis::SymbolKind::Class | analysis::SymbolKind::Interface
            )
            .then(|| TypeTarget {
                uri: uri.to_owned(),
                declaration_index,
            })
        })();
        seen.remove(&key);
        result
    }

    fn type_target_for_semantic_target(
        &self,
        target: &SemanticTarget,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        if let Some(target) = target.std() {
            return self.std_type_target(&target.module, &target.name);
        }
        let target = self.declaration_ref_from_target(target.declaration()?)?;
        self.type_target_for_declaration(&target.uri, target.declaration_index, seen)
    }

    fn resolve_type_target_from_name(
        &self,
        snapshot: &SymbolSnapshot,
        name: &str,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        self.resolve_type_targets_from_name(snapshot, name, offset, seen)
            .into_iter()
            .next()
    }

    fn resolve_type_targets_from_name(
        &self,
        snapshot: &SymbolSnapshot,
        name: &str,
        offset: usize,
        seen: &mut HashSet<String>,
    ) -> Vec<TypeTarget> {
        let normalized = analysis::normalize_std_type_text(name.trim());
        let trimmed = normalized.as_str();
        if let Some(inner) = trimmed
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return self.resolve_type_targets_from_name(snapshot, inner, offset, seen);
        }
        for separator in ['|', '&'] {
            let parts = analysis::split_top_level_types(trimmed, separator);
            if parts.len() > 1 {
                return parts
                    .iter()
                    .flat_map(|part| {
                        self.resolve_type_targets_from_name(snapshot, part, offset, seen)
                    })
                    .collect();
            }
        }
        let Some(reference) = analysis::TypeReference::parse(trimmed) else {
            return Vec::new();
        };

        let Some(declaration_index) = snapshot
            .analysis
            .resolve_type_declaration(&reference.name, offset)
        else {
            if let Some(target) = self.resolve_prelude_type_name(snapshot, &reference.name, offset)
            {
                return vec![target];
            }
            return self.resolve_std_type_targets_from_name(
                snapshot,
                &reference.name,
                offset,
                seen,
            );
        };
        let Some(source_declaration) = snapshot.analysis.declarations.get(declaration_index) else {
            return Vec::new();
        };
        if source_declaration.kind == analysis::SymbolKind::TypeAlias {
            let Some(alias_target) = source_declaration.alias_target.as_deref() else {
                return Vec::new();
            };
            let key = format!("{}:{declaration_index}", snapshot.uri);
            if !seen.insert(key.clone()) {
                return Vec::new();
            }
            let targets = self.resolve_type_targets_from_name(
                snapshot,
                alias_target,
                source_declaration.span.start,
                seen,
            );
            seen.remove(&key);
            return targets;
        }

        let mut targets = Vec::new();
        if let Some(target) =
            self.type_target_for_declaration(&snapshot.uri, declaration_index, seen)
        {
            targets.push(target);
        }
        if source_declaration.kind != analysis::SymbolKind::Interface {
            return dedupe_type_targets(targets);
        }
        let parameters = snapshot.analysis.type_parameter_names(declaration_index);
        let substitutions = parameters
            .into_iter()
            .zip(
                reference
                    .arguments
                    .iter()
                    .map(analysis::TypeReference::render),
            )
            .collect::<HashMap<_, _>>();
        let Some(base_types) = source_declaration.base_type.as_deref() else {
            return dedupe_type_targets(targets);
        };
        for base_type in analysis::split_top_level_types(base_types, '&') {
            let substituted = analysis::substitute_type_parameters(&base_type, &substitutions);
            targets.extend(self.resolve_type_targets_from_name(
                snapshot,
                &substituted,
                offset,
                seen,
            ));
        }
        dedupe_type_targets(targets)
    }

    fn resolve_declaration_value_types(
        &self,
        snapshot: &SymbolSnapshot,
        declaration_index: usize,
        seen: &mut HashSet<String>,
    ) -> Vec<TypeTarget> {
        let Some(declaration) = snapshot.analysis.declarations.get(declaration_index) else {
            return Vec::new();
        };
        if declaration.import_source.is_some() {
            return self
                .type_target_for_declaration(&snapshot.uri, declaration_index, seen)
                .into_iter()
                .collect();
        }
        if declaration.kind == analysis::SymbolKind::Class {
            return vec![TypeTarget {
                uri: snapshot.uri.clone(),
                declaration_index,
            }];
        }
        let Some(type_name) = declaration.type_name.as_deref() else {
            return Vec::new();
        };
        self.resolve_type_targets_from_name(snapshot, type_name, declaration.span.start, seen)
    }

    fn class_base_target(
        &self,
        target: &TypeTarget,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        let snapshot = self.snapshot(&target.uri)?;
        let declaration = snapshot
            .analysis
            .declarations
            .get(target.declaration_index)?;
        let base_name = analysis::split_top_level_types(declaration.base_type.as_deref()?, '&')
            .into_iter()
            .next()?;
        self.resolve_type_target_from_name(snapshot, &base_name, declaration.span.start, seen)
    }

    fn is_subtype(
        &self,
        child: &TypeTarget,
        parent: &TypeTarget,
        seen: &mut HashSet<String>,
    ) -> bool {
        if child == parent {
            return true;
        }
        let key = format!("{}:{}", child.uri, child.declaration_index);
        if !seen.insert(key) {
            return false;
        }
        let result = self
            .class_base_target(child, &mut HashSet::new())
            .is_some_and(|base| self.is_subtype(&base, parent, seen));
        seen.remove(&format!("{}:{}", child.uri, child.declaration_index));
        result
    }

    fn current_class_target(&self, snapshot: &SymbolSnapshot, offset: usize) -> Option<TypeTarget> {
        Some(TypeTarget {
            uri: snapshot.uri.clone(),
            declaration_index: snapshot.analysis.enclosing_class_declaration(offset)?,
        })
    }

    fn resolve_receiver_target(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
        receiver: &str,
    ) -> Option<ReceiverTarget> {
        let segments = receiver
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        let first = *segments.first()?;
        let mut remaining = &segments[1..];

        let mut current = if first == "this" {
            let context = snapshot.analysis.member_context_at(offset)?;
            let declaration_index = snapshot
                .analysis
                .class_declaration_named(&context.class_name, offset)
                .or_else(|| snapshot.analysis.enclosing_class_declaration(offset))?;
            ReceiverTarget::new(
                TypeTarget {
                    uri: snapshot.uri.clone(),
                    declaration_index,
                },
                Vec::new(),
                if context.is_static {
                    ReceiverSide::Static
                } else {
                    ReceiverSide::Instance
                },
                false,
            )
        } else if first == "super" {
            let context = snapshot.analysis.member_context_at(offset)?;
            let class_index = snapshot
                .analysis
                .class_declaration_named(&context.class_name, offset)
                .or_else(|| snapshot.analysis.enclosing_class_declaration(offset))?;
            let class_target = TypeTarget {
                uri: snapshot.uri.clone(),
                declaration_index: class_index,
            };
            ReceiverTarget::new(
                self.class_base_target(&class_target, &mut HashSet::new())?,
                Vec::new(),
                if context.is_static {
                    ReceiverSide::Static
                } else {
                    ReceiverSide::Instance
                },
                true,
            )
        } else if let Some((target, related)) = self
            .resolve_type_targets_from_name(snapshot, receiver, offset, &mut HashSet::new())
            .split_first()
        {
            return Some(ReceiverTarget::new(
                target.clone(),
                related.to_vec(),
                ReceiverSide::Static,
                false,
            ));
        } else {
            let declaration_index = snapshot.analysis.resolve_name(first, offset, false, None)?;
            let declaration = snapshot.analysis.declarations.get(declaration_index)?;
            let targets = self.resolve_declaration_value_types(
                snapshot,
                declaration_index,
                &mut HashSet::new(),
            );
            let (target, related) = targets.split_first()?;
            ReceiverTarget::new(
                target.clone(),
                related.to_vec(),
                if declaration.kind == analysis::SymbolKind::Class
                    || declaration.import_source.is_some()
                {
                    ReceiverSide::Static
                } else {
                    ReceiverSide::Instance
                },
                false,
            )
        };

        while let Some((segment, rest)) = remaining.split_first() {
            let member = self.find_member_in_receiver(&current, segment)?;
            let declaring_snapshot = self.snapshot(&member.declaring_type.uri)?;
            let targets = self.resolve_type_targets_from_name(
                declaring_snapshot,
                member.type_name.as_deref()?,
                member.span.start,
                &mut HashSet::new(),
            );
            let (target, related) = targets.split_first()?;
            current = ReceiverTarget::new(
                target.clone(),
                related.to_vec(),
                ReceiverSide::Instance,
                false,
            );
            remaining = rest;
        }
        Some(current)
    }

    fn collect_members(
        &self,
        target: &TypeTarget,
        seen: &mut HashSet<String>,
    ) -> Vec<WorkspaceMember> {
        let key = format!("{}:{}", target.uri, target.declaration_index);
        if !seen.insert(key) {
            return Vec::new();
        }
        let Some(snapshot) = self.snapshot(&target.uri) else {
            return Vec::new();
        };
        let Some(class_declaration) = snapshot.analysis.declarations.get(target.declaration_index)
        else {
            return Vec::new();
        };
        let prelude_class = stdlib_files::is_prelude_class("std", &class_declaration.name)
            && is_std_prelude_uri(&snapshot.uri);
        let mut members = Vec::new();
        for (declaration_index, declaration) in snapshot.analysis.declarations.iter().enumerate() {
            if !declaration.member
                || declaration.container.as_deref() != Some(class_declaration.name.as_str())
                || prelude_class
                    && (declaration.container_span != Some(class_declaration.full_span)
                        || declaration.visibility() != AccessModifier::Public)
                || matches!(
                    declaration.kind,
                    analysis::SymbolKind::Constructor | analysis::SymbolKind::EnumMember
                )
                || matches!(declaration.name.as_str(), "constructor" | "new" | "call")
            {
                continue;
            }
            members.push(WorkspaceMember {
                declaring_type: target.clone(),
                declaration_index,
                name: declaration.name.clone(),
                kind: declaration.kind,
                detail: snapshot.declaration_detail(declaration),
                access: declaration.visibility(),
                is_static: declaration.is_static,
                type_name: declaration.type_name.clone(),
                span: declaration.span,
            });
        }
        if let Some(base_types) = declaration_base_types(class_declaration) {
            for base_type in base_types {
                for base in self.resolve_type_targets_from_name(
                    snapshot,
                    &base_type,
                    class_declaration.span.start,
                    &mut HashSet::new(),
                ) {
                    members.extend(self.collect_members(&base, seen));
                }
            }
        }
        members
    }

    fn find_member_in_target(
        &self,
        target: &TypeTarget,
        name: &str,
        side: ReceiverSide,
    ) -> Option<WorkspaceMember> {
        self.collect_members(target, &mut HashSet::new())
            .into_iter()
            .find(|member| {
                member.name == name && member.is_static == (side == ReceiverSide::Static)
            })
    }

    fn find_member_in_receiver(
        &self,
        receiver: &ReceiverTarget,
        name: &str,
    ) -> Option<WorkspaceMember> {
        receiver
            .targets()
            .into_iter()
            .find_map(|target| self.find_member_in_target(target, name, receiver.side))
    }

    fn resolve_namespace_receiver(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
        receiver: &str,
    ) -> Option<NamespaceReceiver> {
        let segments = receiver
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        let first = *segments.first()?;
        let declaration_index = snapshot.analysis.resolve_name(first, offset, false, None)?;
        let declaration = snapshot.analysis.declarations.get(declaration_index)?;
        let module_source = declaration.import_source.as_deref()?;
        if tsp::stdlib::is_std_specifier(module_source)
            && declaration.import_kind == Some(analysis::ImportKind::Namespace)
        {
            let mut current = NamespaceReceiver::Module {
                uri: analysis::std_definition_uri(module_source, &[]),
                specifier: Some(module_source.to_owned()),
            };
            for segment in &segments[1..] {
                current = self.namespace_receiver_child(&current, segment)?;
            }
            return Some(current);
        }
        let resolution = self.resolve_import_target(snapshot, declaration);
        if resolution.ambiguous {
            return None;
        }
        let mut current = self.namespace_receiver_for_target(resolution.target?)?;
        for segment in &segments[1..] {
            current = self.namespace_receiver_child(&current, segment)?;
        }
        Some(current)
    }

    fn namespace_receiver_for_target(&self, target: SemanticTarget) -> Option<NamespaceReceiver> {
        match target {
            SemanticTarget::Module { uri, .. } => {
                let specifier = is_std_prelude_uri(&uri).then(|| "std".to_owned());
                Some(NamespaceReceiver::Module { uri, specifier })
            }
            SemanticTarget::Std(target) => {
                let file = stdlib_files::file(&target.module)?;
                file.has_declaration_of_kind(&target.name, stdlib_files::DeclarationKind::Namespace)
                    .then_some(NamespaceReceiver::Namespace {
                        uri: target.uri,
                        path: target.name,
                    })
            }
            SemanticTarget::Declaration(target) => {
                let snapshot = self.snapshot(&target.uri)?;
                let declaration_index =
                    snapshot
                        .analysis
                        .declarations
                        .iter()
                        .position(|candidate| {
                            candidate.span == target.span
                                && candidate.kind == analysis::SymbolKind::Namespace
                        })?;
                self.namespace_receiver_for_declaration(snapshot, declaration_index)
            }
        }
    }

    fn namespace_receiver_for_declaration(
        &self,
        snapshot: &SymbolSnapshot,
        declaration_index: usize,
    ) -> Option<NamespaceReceiver> {
        let declaration = snapshot.analysis.declarations.get(declaration_index)?;
        if declaration.kind != analysis::SymbolKind::Namespace {
            return None;
        }
        let path = declaration
            .container
            .as_ref()
            .map(|container| format!("{container}.{}", declaration.name))
            .unwrap_or_else(|| declaration.name.clone());
        Some(NamespaceReceiver::Namespace {
            uri: snapshot.uri.clone(),
            path,
        })
    }

    fn namespace_receiver_child(
        &self,
        receiver: &NamespaceReceiver,
        name: &str,
    ) -> Option<NamespaceReceiver> {
        match receiver {
            NamespaceReceiver::Module {
                uri: _,
                specifier: Some(module_source),
            } => {
                if tsp::stdlib::export(module_source, name).is_some() {
                    return None;
                }
                None
            }
            NamespaceReceiver::Module {
                uri,
                specifier: None,
            } => {
                let resolution = self.lookup_export(uri, name);
                if resolution.ambiguous {
                    return None;
                }
                self.namespace_receiver_for_target(resolution.target?)
            }
            NamespaceReceiver::Namespace { uri, path } => {
                let snapshot = self.snapshot(uri)?;
                let declaration_index = self.namespace_member_index(snapshot, path, name)?;
                self.namespace_receiver_for_declaration(snapshot, declaration_index)
            }
        }
    }

    fn namespace_member_index(
        &self,
        snapshot: &SymbolSnapshot,
        namespace: &str,
        name: &str,
    ) -> Option<usize> {
        snapshot
            .analysis
            .namespace_members
            .iter()
            .filter(|member| {
                member.namespace == namespace && member.name == name && member.exported
            })
            .filter_map(|member| {
                snapshot
                    .analysis
                    .declarations
                    .get(member.declaration_index)
                    .map(|declaration| (declaration.span.start, member.declaration_index))
            })
            .min_by_key(|(start, _)| *start)
            .map(|(_, index)| index)
    }

    fn member_visible(
        &self,
        member: &WorkspaceMember,
        context: Option<&TypeTarget>,
        receiver: &ReceiverTarget,
    ) -> bool {
        match member.access {
            AccessModifier::Public => true,
            AccessModifier::Private => context == Some(&member.declaring_type),
            AccessModifier::Protected => {
                let Some(context) = context else {
                    return false;
                };
                if !self.is_subtype(context, &member.declaring_type, &mut HashSet::new()) {
                    return false;
                }
                receiver.via_super
                    || receiver.target == *context
                    || self.is_subtype(&receiver.target, context, &mut HashSet::new())
            }
        }
    }

    fn annotation_completions(
        &self,
        snapshot: &SymbolSnapshot,
        source: &str,
        offset: usize,
    ) -> Option<Vec<analysis::Completion>> {
        let prefix = analysis::annotation_completion_prefix(source, offset)?;
        let mut completions = snapshot
            .analysis
            .annotation_completions(source, offset)
            .unwrap_or_default();
        let mut seen = completions
            .iter()
            .map(|completion| completion.label.clone())
            .collect::<HashSet<_>>();

        for declaration in &snapshot.analysis.declarations {
            if declaration.import_source.is_none()
                || !declaration.name.starts_with(&prefix)
                || !snapshot
                    .analysis
                    .declarations
                    .iter()
                    .any(|candidate| candidate.span == declaration.span && candidate.lexical)
            {
                continue;
            }
            let resolution = self.resolve_import_target(snapshot, declaration);
            if resolution.ambiguous {
                continue;
            }
            let Some(SemanticTarget::Declaration(target)) = resolution.target else {
                continue;
            };
            if !matches!(
                target.kind,
                analysis::SymbolKind::Annotation | analysis::SymbolKind::Macro
            ) || !seen.insert(declaration.name.clone())
            {
                continue;
            }
            completions.push(analysis::Completion {
                label: declaration.name.clone(),
                kind: target.kind.completion_kind(),
                detail: target.detail,
            });
        }
        completions.sort_by(|left, right| left.label.cmp(&right.label));
        Some(completions)
    }

    fn signature_help(
        &self,
        uri: &str,
        source: &str,
        _analysis: &Analysis,
        offset: usize,
    ) -> Option<analysis::SignatureHelp> {
        let snapshot = self.snapshot(uri)?;
        let call = analysis::call_site(source, offset)?;
        if let Some(occurrence) = self.occurrence_at(snapshot, call.name_span.start) {
            if let Some(target) = occurrence
                .logical
                .as_ref()
                .and_then(SemanticTarget::declaration)
            {
                if canonical_uri(&target.uri) != canonical_uri(uri) {
                    if let Some(help) = self.signature_help_for_declaration_target(target, &call) {
                        return Some(help);
                    }
                }
            }
        }
        (!call.member)
            .then(|| self.imported_signature_help(snapshot, &call))
            .flatten()
    }

    fn signature_help_for_declaration_target(
        &self,
        target: &DeclarationTarget,
        call: &analysis::CallContext,
    ) -> Option<analysis::SignatureHelp> {
        let target_snapshot = self.snapshot(&target.uri)?;
        let declaration_index =
            target_snapshot
                .analysis
                .declarations
                .iter()
                .position(|declaration| {
                    declaration.span == target.span && declaration.name == target.name
                })?;
        let signatures = self.signatures_for_declaration(target_snapshot, declaration_index, call);
        analysis::signature_help_for_signatures(call, signatures)
    }

    fn signatures_for_declaration(
        &self,
        snapshot: &SymbolSnapshot,
        declaration_index: usize,
        call: &analysis::CallContext,
    ) -> Vec<analysis::Signature> {
        let Some(declaration) = snapshot.analysis.declarations.get(declaration_index) else {
            return Vec::new();
        };
        match declaration.kind {
            analysis::SymbolKind::Class if is_std_prelude_uri(&snapshot.uri) => Vec::new(),
            analysis::SymbolKind::Class => snapshot
                .analysis
                .signatures
                .iter()
                .filter(|signature| {
                    signature.declaration_index == declaration_index && signature.is_constructor
                })
                .cloned()
                .collect(),
            analysis::SymbolKind::Interface => {
                let signature_name = if call.is_new { "new" } else { "call" };
                snapshot
                    .analysis
                    .signatures
                    .iter()
                    .filter(|signature| {
                        signature.container.as_deref() == Some(declaration.name.as_str())
                            && signature.name == signature_name
                    })
                    .cloned()
                    .collect()
            }
            analysis::SymbolKind::Method if is_std_prelude_uri(&snapshot.uri) => {
                snapshot.analysis.overload_signatures(declaration_index)
            }
            _ => snapshot
                .analysis
                .signatures
                .iter()
                .filter(|signature| {
                    signature.declaration_index == declaration_index
                        || (signature.name == declaration.name
                            && signature.container == declaration.container
                            && signature.member == declaration.member)
                })
                .cloned()
                .collect(),
        }
    }

    fn imported_signature_help(
        &self,
        snapshot: &SymbolSnapshot,
        call: &analysis::CallContext,
    ) -> Option<analysis::SignatureHelp> {
        let declaration_index =
            snapshot
                .analysis
                .resolve_name(&call.name, call.name_span.start, false, None)?;
        let declaration = snapshot.analysis.declarations.get(declaration_index)?;
        let module_source = declaration.import_source.as_deref()?;
        let imported_name = declaration
            .imported_name
            .as_deref()
            .unwrap_or(&declaration.name);
        let module_uri = if tsp::stdlib::is_std_specifier(module_source) {
            stdlib_files::file_uri(module_source)?
        } else {
            self.resolve_module_uri(&snapshot.uri, module_source)?
        };
        let target_snapshot = self.snapshot(&module_uri)?;
        let mut declaration_indexes = target_snapshot
            .analysis
            .exports
            .iter()
            .filter(|binding| binding.name == imported_name && binding.module_source.is_none())
            .filter_map(|binding| binding.declaration_index)
            .collect::<Vec<_>>();
        declaration_indexes.sort_unstable();
        declaration_indexes.dedup();
        if declaration_indexes.is_empty() {
            return None;
        }
        let mut seen = HashSet::new();
        let signatures = declaration_indexes
            .into_iter()
            .flat_map(|index| self.signatures_for_declaration(target_snapshot, index, call))
            .filter(|signature| seen.insert(signature.label.clone()))
            .collect::<Vec<_>>();
        analysis::signature_help_for_signatures(call, signatures)
    }

    fn member_completions(
        &self,
        snapshot: &SymbolSnapshot,
        source: &str,
        offset: usize,
    ) -> Option<Vec<analysis::Completion>> {
        let prefix_start = analysis::word_prefix_start(source, offset);
        let prefix = source.get(prefix_start..offset)?;
        let (member, receiver) = analysis::completion_receiver(source, prefix_start);
        if !member {
            return None;
        }
        let inferred_receiver = snapshot
            .analysis
            .member_receivers
            .iter()
            .find(|site| !site.is_path && site.property.start == prefix_start)
            .and_then(|site| {
                let type_name = site.type_name.as_deref()?;
                let targets = self.resolve_type_targets_from_name(
                    snapshot,
                    type_name,
                    site.expression.start,
                    &mut HashSet::new(),
                );
                let (target, related) = targets.split_first()?;
                Some(ReceiverTarget::new(
                    target.clone(),
                    related.to_vec(),
                    ReceiverSide::Instance,
                    false,
                ))
            });
        let receiver_target = if let Some(receiver_target) = inferred_receiver {
            receiver_target
        } else {
            let receiver = receiver?;
            if receiver
                .split('.')
                .next()
                .is_some_and(|name| stdlib_files::is_prelude_class("std", name))
            {
                return None;
            }
            if let Some(completions) =
                self.namespace_receiver_completions(snapshot, offset, &receiver, prefix)
            {
                return Some(completions);
            }
            self.resolve_receiver_target(snapshot, offset, &receiver)?
        };
        let context = self.current_class_target(snapshot, offset);
        let mut completions = Vec::new();
        let mut seen = HashSet::new();
        for target in receiver_target.targets() {
            for member in self.collect_members(target, &mut HashSet::new()) {
                if !member.name.starts_with(prefix)
                    || member.is_static != (receiver_target.side == ReceiverSide::Static)
                    || !self.member_visible(&member, context.as_ref(), &receiver_target)
                    || !seen.insert(member.name.clone())
                {
                    continue;
                }
                completions.push(analysis::Completion {
                    label: member.name,
                    kind: member.kind.completion_kind(),
                    detail: member.detail,
                });
            }
        }
        completions.sort_by(|left, right| left.label.cmp(&right.label));
        Some(completions)
    }

    fn complete_prelude(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
        prefix: &str,
        completions: &mut Vec<analysis::Completion>,
    ) {
        for completion in completions
            .iter_mut()
            .filter(|completion| completion.kind == analysis::SymbolKind::Module.completion_kind())
        {
            let Some(index) =
                snapshot
                    .analysis
                    .resolve_name(&completion.label, offset, false, None)
            else {
                continue;
            };
            let declaration = &snapshot.analysis.declarations[index];
            let Some(SemanticTarget::Declaration(target)) =
                self.resolve_import_target(snapshot, declaration).target
            else {
                continue;
            };
            if stdlib_files::is_prelude_class("std", &target.name)
                && is_std_prelude_uri(&target.uri)
            {
                completion.kind = target.kind.completion_kind();
                completion.detail = target.detail;
            }
        }

        let seen = completions
            .iter()
            .map(|item| item.label.clone())
            .collect::<HashSet<_>>();
        completions.extend(tsp::stdlib::PRELUDE_VALUES.iter().filter_map(|&name| {
            if !name.starts_with(prefix) || seen.contains(name) {
                return None;
            }
            self.prelude_completion("std", name)
        }));
    }

    fn prelude_completion(&self, module: &str, name: &str) -> Option<analysis::Completion> {
        let target = self.std_prelude_type_target(module, name)?;
        let declaration =
            &self.snapshot(&target.uri)?.analysis.declarations[target.declaration_index];
        Some(analysis::Completion {
            label: name.to_owned(),
            kind: declaration.kind.completion_kind(),
            detail: declaration.detail.clone(),
        })
    }

    fn namespace_receiver_completions(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
        receiver: &str,
        prefix: &str,
    ) -> Option<Vec<analysis::Completion>> {
        if receiver
            .split('.')
            .next()
            .is_some_and(|name| stdlib_files::is_prelude_class("std", name))
        {
            return None;
        }
        let receiver = self.resolve_namespace_receiver(snapshot, offset, receiver)?;
        let mut completions = Vec::new();
        let mut seen = HashSet::new();
        match receiver {
            NamespaceReceiver::Module {
                uri: _,
                specifier: Some(module_source),
            } => {
                for export in tsp::stdlib::module_exports(&module_source)? {
                    if !export.name.starts_with(prefix) || !seen.insert(export.name.to_owned()) {
                        continue;
                    }
                    completions.push(
                        self.prelude_completion(&module_source, export.name)
                            .unwrap_or_else(|| analysis::Completion {
                                label: export.name.to_owned(),
                                kind: analysis::std_export_completion_kind(export),
                                detail: analysis::std_export_detail(&module_source, export),
                            }),
                    );
                }
            }
            NamespaceReceiver::Module {
                uri,
                specifier: None,
            } => {
                for name in self.export_names(&uri, &mut HashSet::new()) {
                    if !name.starts_with(prefix) || !seen.insert(name.clone()) {
                        continue;
                    }
                    let resolution = self.lookup_export(&uri, &name);
                    if resolution.ambiguous {
                        continue;
                    }
                    let Some(target) = resolution.target else {
                        continue;
                    };
                    match target {
                        SemanticTarget::Declaration(target) => {
                            completions.push(analysis::Completion {
                                label: name,
                                kind: target.kind.completion_kind(),
                                detail: target.detail,
                            });
                        }
                        SemanticTarget::Std(target) => {
                            completions.push(analysis::Completion {
                                label: name,
                                kind: std_completion_kind(&target.kind),
                                detail: target.detail,
                            });
                        }
                        SemanticTarget::Module { .. } => {
                            completions.push(analysis::Completion {
                                label: name,
                                kind: analysis::SymbolKind::Module.completion_kind(),
                                detail: format!("module {uri}"),
                            });
                        }
                    }
                }
            }
            NamespaceReceiver::Namespace { uri, path } => {
                let namespace_snapshot = self.snapshot(&uri)?;
                let prefix_start = analysis::word_prefix_start(&snapshot.text, offset);
                let type_position = analysis::is_type_position(
                    &snapshot.text,
                    analysis::receiver_start(&snapshot.text, prefix_start),
                );
                let std_file = stdlib_files::file_by_uri(&uri);
                if let Some(file) = std_file {
                    if file.has_declaration_of_kind(&path, stdlib_files::DeclarationKind::Enum) {
                        for (name, _) in file.enum_members(&path) {
                            if !name.starts_with(prefix) || !seen.insert(name.clone()) {
                                continue;
                            }
                            completions.push(analysis::Completion {
                                label: name.clone(),
                                kind: 20,
                                detail: format!("enum member {path}.{name}"),
                            });
                        }
                    }
                }
                for member in &namespace_snapshot.analysis.namespace_members {
                    if member.namespace != path
                        || !member.exported
                        || !member.name.starts_with(prefix)
                        || !seen.insert(member.name.clone())
                    {
                        continue;
                    }
                    let Some(declaration) = namespace_snapshot
                        .analysis
                        .declarations
                        .get(member.declaration_index)
                    else {
                        continue;
                    };
                    if type_position
                        && !matches!(
                            declaration.kind,
                            analysis::SymbolKind::Class
                                | analysis::SymbolKind::Interface
                                | analysis::SymbolKind::Enum
                                | analysis::SymbolKind::TypeAlias
                        )
                    {
                        continue;
                    }
                    completions.push(analysis::Completion {
                        label: member.name.clone(),
                        kind: declaration.kind.completion_kind(),
                        detail: declaration.detail.clone(),
                    });
                }
                if let Some(file) = std_file {
                    if !type_position && file.has_declared_type(&path) {
                        for member in file.type_members(&path) {
                            if !member.is_static
                                || !member.name.starts_with(prefix)
                                || !seen.insert(member.name.clone())
                            {
                                continue;
                            }
                            let (kind, detail) =
                                if member.kind == stdlib_files::StdTypeMemberKind::Method {
                                    (
                                        2,
                                        format!(
                                            "static method {}.{}",
                                            path,
                                            member.signature.trim_start_matches("static ").trim()
                                        ),
                                    )
                                } else {
                                    (
                                        5,
                                        format!(
                                            "property {}.{}",
                                            path,
                                            member.signature.trim_start_matches("static ").trim()
                                        ),
                                    )
                                };
                            completions.push(analysis::Completion {
                                label: member.name.clone(),
                                kind,
                                detail,
                            });
                        }
                    }
                }
            }
        }
        completions.sort_by(|left, right| left.label.cmp(&right.label));
        Some(completions)
    }

    fn member_target_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
        offset: usize,
    ) -> Option<SemanticTarget> {
        if !word.member {
            return None;
        }
        let receiver_target = self.receiver_target_for_word(snapshot, word, offset)?;
        let context = self.current_class_target(snapshot, offset);
        let member = receiver_target
            .targets()
            .into_iter()
            .flat_map(|target| self.collect_members(target, &mut HashSet::new()))
            .find(|member| {
                member.name == word.text
                    && member.is_static == (receiver_target.side == ReceiverSide::Static)
                    && self.member_visible(member, context.as_ref(), &receiver_target)
            })?;
        let member_snapshot = self.snapshot(&member.declaring_type.uri)?;
        self.declaration_target(member_snapshot, member.declaration_index)
    }

    fn receiver_target_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
        offset: usize,
    ) -> Option<ReceiverTarget> {
        if let Some(receiver) = word.receiver.as_deref() {
            if let Some(target) = self.resolve_receiver_target(snapshot, offset, receiver) {
                return Some(target);
            }
        }
        let site = snapshot
            .analysis
            .member_receivers
            .iter()
            .find(|site| site.property == word.span && !site.is_path)?;
        let type_name = site.type_name.as_deref()?;
        let targets = self.resolve_type_targets_from_name(
            snapshot,
            type_name,
            site.expression.start,
            &mut HashSet::new(),
        );
        let (target, related) = targets.split_first()?;
        Some(ReceiverTarget::new(
            target.clone(),
            related.to_vec(),
            ReceiverSide::Instance,
            false,
        ))
    }

    fn resolve_module_uri(&self, from_uri: &str, specifier: &str) -> Option<String> {
        relative_module_candidates(from_uri, specifier)?
            .into_iter()
            .find_map(|candidate| {
                let canonical = canonical_uri(&candidate);
                self.snapshot_uri_for_canonical(&canonical)
            })
    }

    fn occurrence_at(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
    ) -> Option<SemanticOccurrence> {
        let word = snapshot.word_at(offset)?;
        self.occurrence_for_word(snapshot, word)
    }

    fn occurrence_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticOccurrence> {
        if let Some(occurrence) = self.import_occurrence_for_word(snapshot, word) {
            return Some(occurrence);
        }
        if let Some(occurrence) = self.export_occurrence_for_word(snapshot, word) {
            return Some(occurrence);
        }
        if let Some(target) = self
            .std_definition_target(snapshot, word)
            .or_else(|| self.bare_prelude_target(snapshot, word))
        {
            return Some(SemanticOccurrence {
                uri: snapshot.uri.clone(),
                span: word.span,
                text: word.text.clone(),
                logical: Some(target),
                binding_key: None,
                binding_name: None,
                binding_span: None,
                local_alias: false,
                renamable: false,
                role: OccurrenceRole::Source,
            });
        }
        if let Some(target) = self.namespace_member_target(snapshot, word) {
            return Some(SemanticOccurrence {
                uri: snapshot.uri.clone(),
                span: word.span,
                text: word.text.clone(),
                logical: Some(target),
                binding_key: None,
                binding_name: None,
                binding_span: None,
                local_alias: false,
                renamable: is_renamable_word(word),
                role: OccurrenceRole::NamespaceMember,
            });
        }
        if let Some(target) = self.member_target_for_word(snapshot, word, word.span.start) {
            return Some(SemanticOccurrence {
                uri: snapshot.uri.clone(),
                span: word.span,
                text: word.text.clone(),
                logical: Some(target),
                binding_key: None,
                binding_name: None,
                binding_span: None,
                local_alias: false,
                renamable: is_renamable_word(word),
                role: OccurrenceRole::Source,
            });
        }
        let index = snapshot.analysis.resolve_word(word)?;
        let declaration = snapshot.analysis.declarations.get(index)?;
        if declaration.import_source.is_some() {
            return self.import_declaration_occurrence(snapshot, index, word);
        }
        let target = self.declaration_target(snapshot, index)?;
        Some(SemanticOccurrence {
            uri: snapshot.uri.clone(),
            span: word.span,
            text: word.text.clone(),
            logical: Some(target),
            binding_key: None,
            binding_name: Some(declaration.name.clone()),
            binding_span: Some(declaration.span),
            local_alias: false,
            renamable: is_renamable_word(word),
            role: OccurrenceRole::Source,
        })
    }

    fn std_definition_target(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticTarget> {
        let info = snapshot.analysis.std_word_info(word)?;
        let target = if let Some(member) = info.qualified_enum_member.as_ref() {
            analysis::std_qualified_enum_member_definition(&info.module, member)
        } else if let (Some(enum_name), Some(member)) =
            (info.enum_name.as_deref(), info.enum_member)
        {
            analysis::std_enum_member_definition(&info.module, enum_name, &member)
        } else if let Some(member) = info.namespace_member.as_ref() {
            analysis::std_namespace_member_definition(&info.module, member)
        } else if let Some(member) = info.prelude_member.as_ref() {
            analysis::std_prelude_member_definition(member)
        } else if let (Some(contract), Some(member)) = (info.contract, info.member) {
            analysis::std_contract_member_definition(contract, &member)
        } else {
            let export = info.export?;
            if !word.member && stdlib_files::is_prelude_class(&info.module, export.name) {
                return None;
            }
            return self.std_export_target(&info.module, export.name);
        };
        Some(SemanticTarget::Std(target))
    }

    fn bare_prelude_target(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticTarget> {
        if word.member
            || !stdlib_files::is_prelude_class("std", &word.text)
            || snapshot.analysis.resolve_word(word).is_some()
        {
            return None;
        }
        self.std_export_target("std", &word.text)
    }

    fn import_occurrence_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticOccurrence> {
        let declaration_index = snapshot.import_by_span.get(&word.span).copied();
        let source_index = snapshot.import_source_by_span.get(&word.span).copied();
        if let Some(index) = declaration_index {
            return self.import_declaration_occurrence(snapshot, index, word);
        }
        let index = source_index?;
        let declaration = snapshot.analysis.declarations.get(index)?;
        if declaration.import_source.is_none()
            || declaration.import_kind != Some(analysis::ImportKind::Named)
        {
            return None;
        }
        let resolution = self.resolve_import_target(snapshot, declaration);
        if resolution.ambiguous {
            return None;
        }
        let target = resolution.target?;
        Some(SemanticOccurrence {
            uri: snapshot.uri.clone(),
            span: word.span,
            text: word.text.clone(),
            logical: Some(target),
            binding_key: None,
            binding_name: None,
            binding_span: None,
            local_alias: false,
            renamable: is_renamable_word(word),
            role: OccurrenceRole::ImportSource,
        })
    }

    fn import_declaration_occurrence(
        &self,
        snapshot: &SymbolSnapshot,
        declaration_index: usize,
        word: &analysis::Word,
    ) -> Option<SemanticOccurrence> {
        let declaration = snapshot.analysis.declarations.get(declaration_index)?;
        declaration.import_source.as_ref()?;
        let resolution = self.resolve_import_target(snapshot, declaration);
        let namespace = declaration.import_kind == Some(analysis::ImportKind::Namespace);
        let imported_name = declaration.imported_name.as_deref();
        let local_alias = namespace
            || declaration.import_kind == Some(analysis::ImportKind::Default)
            || imported_name != Some(declaration.name.as_str())
            || resolution.target.is_none()
            || resolution.ambiguous;
        let role = if namespace {
            OccurrenceRole::NamespaceAlias
        } else if local_alias {
            OccurrenceRole::ImportAlias
        } else {
            OccurrenceRole::ImportSource
        };
        Some(SemanticOccurrence {
            uri: snapshot.uri.clone(),
            span: word.span,
            text: word.text.clone(),
            logical: if resolution.ambiguous {
                None
            } else {
                resolution.target
            },
            binding_key: Some(format!(
                "import:{}:{}:{}",
                snapshot.uri, declaration.span.start, declaration.span.end
            )),
            binding_name: Some(declaration.name.clone()),
            binding_span: Some(declaration.span),
            local_alias,
            renamable: is_renamable_word(word),
            role,
        })
    }

    fn export_occurrence_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticOccurrence> {
        let binding_index = snapshot.export_by_span.get(&word.span).copied();
        let source_index = snapshot.export_source_by_span.get(&word.span).copied();
        let use_source = match (binding_index, source_index) {
            (Some(binding), Some(source)) => source < binding,
            (None, Some(_)) => true,
            _ => false,
        };
        if use_source {
            let binding = snapshot.analysis.exports.get(source_index?)?;
            let source_span = word.span;
            let resolution = self.resolve_export_source_target(snapshot, binding, source_span);
            if resolution.ambiguous {
                return None;
            }
            let target = resolution.target?;
            return Some(SemanticOccurrence {
                uri: snapshot.uri.clone(),
                span: word.span,
                text: word.text.clone(),
                logical: Some(target),
                binding_key: None,
                binding_name: None,
                binding_span: None,
                local_alias: false,
                renamable: is_renamable_word(word),
                role: OccurrenceRole::ExportSource,
            });
        }
        let binding = snapshot.analysis.exports.get(binding_index?)?;
        if binding.name == "*" && binding.module_source.is_some() {
            return None;
        }
        let resolution = self.lookup_export(&snapshot.uri, &binding.name);
        if resolution.ambiguous {
            return None;
        }
        let target = resolution.target?;
        Some(SemanticOccurrence {
            uri: snapshot.uri.clone(),
            span: word.span,
            text: word.text.clone(),
            logical: Some(target),
            binding_key: None,
            binding_name: None,
            binding_span: None,
            local_alias: false,
            renamable: is_renamable_word(word),
            role: OccurrenceRole::ExportAlias,
        })
    }

    fn resolve_export_source_target(
        &self,
        snapshot: &SymbolSnapshot,
        binding: &analysis::ExportBinding,
        source_span: Span,
    ) -> ExportResolution {
        if binding.module_source.is_some() {
            return self.resolve_export_binding(snapshot, binding, &mut HashSet::new());
        }
        if let Some(index) = binding.declaration_index {
            return self.resolve_declaration_target_resolution(snapshot, index);
        }
        let Some(word) = snapshot.word_at(source_span.start) else {
            return ExportResolution::default();
        };
        let Some(index) = snapshot.analysis.resolve_word(word) else {
            return ExportResolution {
                target: self.bare_prelude_target(snapshot, word),
                ambiguous: false,
            };
        };
        self.resolve_declaration_target_resolution(snapshot, index)
    }

    fn namespace_member_target(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticTarget> {
        if !word.member {
            return None;
        }
        self.imported_namespace_member(
            snapshot,
            word.span.start,
            word.receiver.as_deref()?,
            &word.text,
        )
    }

    fn imported_namespace_member(
        &self,
        snapshot: &SymbolSnapshot,
        offset: usize,
        receiver: &str,
        name: &str,
    ) -> Option<SemanticTarget> {
        let receiver = self.resolve_namespace_receiver(snapshot, offset, receiver)?;
        match receiver {
            NamespaceReceiver::Module {
                uri: _,
                specifier: Some(module_source),
            } => self.std_export_target(&module_source, name),
            NamespaceReceiver::Module {
                uri,
                specifier: None,
            } => {
                let resolution = self.lookup_export(&uri, name);
                if resolution.ambiguous {
                    return None;
                }
                resolution.target
            }
            NamespaceReceiver::Namespace { uri, path } => {
                let snapshot = self.snapshot(&uri)?;
                let declaration_index = self.namespace_member_index(snapshot, &path, name)?;
                self.declaration_target(snapshot, declaration_index)
            }
        }
    }

    fn resolve_import_target(
        &self,
        snapshot: &SymbolSnapshot,
        declaration: &analysis::Declaration,
    ) -> ExportResolution {
        let Some(module_source) = declaration.import_source.as_deref() else {
            return ExportResolution::default();
        };
        if tsp::stdlib::is_std_specifier(module_source) {
            return ExportResolution {
                target: declaration
                    .imported_name
                    .as_deref()
                    .and_then(|name| self.std_export_target(module_source, name)),
                ambiguous: false,
            };
        }
        let Some(module_uri) = self.resolve_module_uri(&snapshot.uri, module_source) else {
            return ExportResolution::default();
        };
        if declaration.import_kind == Some(analysis::ImportKind::Namespace) {
            return ExportResolution {
                target: Some(module_target(&module_uri)),
                ambiguous: false,
            };
        }
        let imported_name = declaration.imported_name.as_deref().unwrap_or("default");
        self.lookup_export(&module_uri, imported_name)
    }

    fn std_export_target(&self, module: &str, name: &str) -> Option<SemanticTarget> {
        if stdlib_files::is_prelude_class(module, name) {
            let target = self.std_prelude_type_target(module, name)?;
            return self.declaration_target(self.snapshot(&target.uri)?, target.declaration_index);
        }
        let export = tsp::stdlib::export(module, name)?;
        Some(SemanticTarget::Std(analysis::std_export_definition(
            module, &export,
        )))
    }

    fn resolve_declaration_target_resolution(
        &self,
        snapshot: &SymbolSnapshot,
        index: usize,
    ) -> ExportResolution {
        let Some(declaration) = snapshot.analysis.declarations.get(index) else {
            return ExportResolution::default();
        };
        if declaration.import_source.is_some() {
            return self.resolve_import_target(snapshot, declaration);
        }
        ExportResolution {
            target: self.declaration_target(snapshot, index),
            ambiguous: false,
        }
    }

    fn declaration_target(
        &self,
        snapshot: &SymbolSnapshot,
        index: usize,
    ) -> Option<SemanticTarget> {
        let declaration = snapshot.analysis.declarations.get(index)?;
        Some(SemanticTarget::Declaration(DeclarationTarget {
            key: format!(
                "declaration:{}:{}:{}",
                snapshot.uri, declaration.span.start, declaration.span.end
            ),
            uri: snapshot.uri.clone(),
            span: declaration.span,
            name: declaration.name.clone(),
            kind: declaration.kind,
            detail: snapshot.declaration_detail(declaration),
        }))
    }

    fn declaration_hover_markdown(&self, target: &DeclarationTarget) -> String {
        let default = format!(
            "{} `{}`\n\n```tsp\n{}\n```",
            target.kind.label(),
            target.name,
            target.detail
        );
        let Some(snapshot) = self.snapshot(&target.uri) else {
            return default;
        };
        let Some(declaration_index) = snapshot
            .analysis
            .declaration_index_for_span(target.span, &target.name)
            .filter(|&index| snapshot.analysis.declarations[index].kind == target.kind)
        else {
            return default;
        };
        let signatures = snapshot.analysis.overload_signatures(declaration_index);
        if signatures.len() < 2 {
            return default;
        }
        let signatures = signatures
            .iter()
            .map(|signature| signature.label.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{} `{}`\n\n```tsp\n{signatures}\n```",
            target.kind.label(),
            target.name
        )
    }

    fn declaration_documentation(&self, target: &DeclarationTarget) -> Option<String> {
        let snapshot = self.snapshot(&target.uri)?;
        let index = snapshot
            .analysis
            .declaration_index_for_span(target.span, &target.name)
            .filter(|&index| snapshot.analysis.declarations[index].kind == target.kind)?;
        let declaration = snapshot.analysis.declarations.get(index)?;
        doc_comment_markdown(&snapshot.text, declaration.full_span.start)
    }

    fn lookup_export(&self, uri: &str, name: &str) -> ExportResolution {
        self.lookup_export_inner(uri, name, &mut HashSet::new())
    }

    fn lookup_export_inner(
        &self,
        uri: &str,
        name: &str,
        seen: &mut HashSet<String>,
    ) -> ExportResolution {
        let key = format!("{uri}#{name}");
        if !seen.insert(key.clone()) {
            return ExportResolution::default();
        }
        let result = self.lookup_export_body(uri, name, seen);
        seen.remove(&key);
        result
    }

    fn lookup_export_body(
        &self,
        uri: &str,
        name: &str,
        seen: &mut HashSet<String>,
    ) -> ExportResolution {
        let Some(snapshot) = self.snapshot(uri) else {
            return ExportResolution::default();
        };

        let mut targets = HashMap::new();
        let mut had_direct = false;
        let mut ambiguous = false;
        let mut unresolved = false;
        for binding in &snapshot.analysis.exports {
            if binding.name != name {
                continue;
            }
            if binding.name == "*" && binding.module_source.is_some() {
                continue;
            }
            had_direct = true;
            let resolution = self.resolve_export_binding(snapshot, binding, seen);
            ambiguous |= resolution.ambiguous;
            if let Some(target) = resolution.target {
                targets.insert(target.key().to_owned(), target);
            } else {
                unresolved = true;
            }
        }
        if had_direct {
            if ambiguous || unresolved || targets.len() != 1 {
                return ExportResolution {
                    target: None,
                    ambiguous: true,
                };
            }
            return ExportResolution {
                target: targets.into_values().next(),
                ambiguous: false,
            };
        }

        if name == "*" {
            return ExportResolution {
                target: Some(module_target(uri)),
                ambiguous: false,
            };
        }
        if name == "default" {
            return ExportResolution::default();
        }

        let mut star_targets = HashMap::new();
        let mut star_ambiguous = false;
        for binding in &snapshot.analysis.exports {
            if binding.name != "*" {
                continue;
            }
            let Some(module_source) = binding.module_source.as_deref() else {
                continue;
            };
            let resolution = self.resolve_reexport(&snapshot.uri, module_source, name, seen);
            star_ambiguous |= resolution.ambiguous;
            if let Some(target) = resolution.target {
                star_targets.insert(target.key().to_owned(), target);
            }
        }
        if star_ambiguous || star_targets.len() > 1 {
            return ExportResolution {
                target: None,
                ambiguous: true,
            };
        }
        ExportResolution {
            target: star_targets.into_values().next(),
            ambiguous: false,
        }
    }

    fn resolve_export_binding(
        &self,
        snapshot: &SymbolSnapshot,
        binding: &analysis::ExportBinding,
        seen: &mut HashSet<String>,
    ) -> ExportResolution {
        if let Some(module_source) = binding.module_source.as_deref() {
            if let Some(imported_name) = binding.imported_name.as_deref() {
                return self.resolve_reexport(&snapshot.uri, module_source, imported_name, seen);
            }
            if binding.name != "*" {
                let target = if module_source == "std" {
                    std_prelude_snapshot().map(|snapshot| module_target(&snapshot.uri))
                } else {
                    self.resolve_module_uri(&snapshot.uri, module_source)
                        .map(|uri| module_target(&uri))
                };
                return ExportResolution {
                    target,
                    ambiguous: false,
                };
            }
            return ExportResolution::default();
        }
        if let Some(index) = binding.declaration_index {
            return self.resolve_declaration_target_resolution(snapshot, index);
        }
        if let Some(source_span) = export_source_span(snapshot, binding) {
            return self.resolve_export_source_target(snapshot, binding, source_span);
        }
        ExportResolution::default()
    }

    fn resolve_reexport(
        &self,
        uri: &str,
        module_source: &str,
        name: &str,
        seen: &mut HashSet<String>,
    ) -> ExportResolution {
        if tsp::stdlib::is_std_specifier(module_source) {
            return ExportResolution {
                target: self.std_export_target(module_source, name),
                ambiguous: false,
            };
        }
        let Some(module_uri) = self.resolve_module_uri(uri, module_source) else {
            return ExportResolution::default();
        };
        self.lookup_export_inner(&module_uri, name, seen)
    }

    fn collect_occurrences(
        &self,
        occurrence: &SemanticOccurrence,
        prefer_logical: bool,
    ) -> Option<Vec<SemanticOccurrence>> {
        if occurrence.local_alias
            && (!prefer_logical || occurrence.role == OccurrenceRole::NamespaceAlias)
        {
            let binding_key = occurrence.binding_key.as_deref()?;
            let mut names = vec![occurrence.text.clone()];
            if let Some(name) = occurrence.binding_name.as_deref() {
                if name != occurrence.text {
                    names.push(name.to_owned());
                }
            }
            return Some(self.collect_matching(&names, |candidate| {
                candidate.binding_key.as_deref() == Some(binding_key)
            }));
        }
        let logical_key = occurrence.logical.as_ref()?.key().to_owned();
        let mut names = vec![occurrence.text.clone()];
        if let Some(target) = occurrence.logical.as_ref() {
            let target_name = match target {
                SemanticTarget::Declaration(target) => Some(target.name.as_str()),
                SemanticTarget::Std(target) => Some(target.name.as_str()),
                SemanticTarget::Module { .. } => None,
            };
            if let Some(name) = target_name {
                if !names.iter().any(|existing| existing == name) {
                    names.push(name.to_owned());
                }
            }
        }
        Some(self.collect_matching(&names, |candidate| {
            candidate
                .logical
                .as_ref()
                .is_some_and(|target| target.key() == logical_key)
        }))
    }

    fn collect_matching(
        &self,
        seed_names: &[String],
        matches: impl Fn(&SemanticOccurrence) -> bool,
    ) -> Vec<SemanticOccurrence> {
        let mut occurrences = Vec::new();
        for snapshot in self.snapshots.values() {
            let mut candidate_indices = Vec::new();
            let mut seen_indices = HashSet::new();
            for name in seed_names
                .iter()
                .map(String::as_str)
                .chain(["this", "super"])
                .chain(snapshot.alias_names.iter().map(String::as_str))
            {
                let Some(indices) = snapshot.words_by_text.get(name) else {
                    continue;
                };
                for &index in indices {
                    if seen_indices.insert(index) {
                        candidate_indices.push(index);
                    }
                }
            }
            candidate_indices.sort_unstable();
            for index in candidate_indices {
                let word = &snapshot.words[index];
                let Some(occurrence) = self.occurrence_for_word(snapshot, word) else {
                    continue;
                };
                if matches(&occurrence) {
                    occurrences.push(occurrence);
                }
            }
        }
        occurrences.sort_by(|left, right| {
            (&left.uri, left.span.start, left.span.end).cmp(&(
                &right.uri,
                right.span.start,
                right.span.end,
            ))
        });
        occurrences.dedup_by(|left, right| {
            left.uri == right.uri
                && left.span.start == right.span.start
                && left.span.end == right.span.end
        });
        occurrences
    }

    fn definition_json(&self, occurrence: &SemanticOccurrence) -> Option<Value> {
        match occurrence.logical.as_ref()? {
            SemanticTarget::Declaration(target) => {
                let snapshot = self.snapshot(&target.uri)?;
                Some(json!({
                    "uri": target.uri,
                    "range": snapshot.range_json(target.span)
                }))
            }
            SemanticTarget::Std(target) => Some(json!({
                "uri": target.uri,
                "range": std_range_json(target.span),
            })),
            SemanticTarget::Module { uri, .. } => {
                let snapshot = self.snapshot(uri)?;
                Some(json!({
                    "uri": uri,
                    "range": snapshot.range_json(Span::empty(0))
                }))
            }
        }
    }

    fn type_definition_json(&self, occurrence: &SemanticOccurrence) -> Option<Value> {
        if let Some(target) = occurrence.logical.as_ref()?.std() {
            return Some(json!({
                "uri": target.uri,
                "range": std_range_json(target.span),
            }));
        }
        let declaration = occurrence.logical.as_ref()?.declaration()?;
        let target =
            self.type_definition_target(&declaration.uri, declaration.span, &mut HashSet::new())?;
        let snapshot = self.snapshot(&target.uri)?;
        let declaration = snapshot
            .analysis
            .declarations
            .get(target.declaration_index)?;
        Some(json!({
            "uri": target.uri,
            "range": snapshot.range_json(declaration.span)
        }))
    }

    fn type_definition_target(
        &self,
        uri: &str,
        span: Span,
        seen: &mut HashSet<String>,
    ) -> Option<TypeTarget> {
        let snapshot = self.snapshot(uri)?;
        let declaration_index = snapshot
            .analysis
            .declarations
            .iter()
            .position(|declaration| declaration.span == span)?;
        let key = format!("{uri}:{declaration_index}");
        if !seen.insert(key.clone()) {
            return None;
        }
        let result = (|| {
            let declaration = snapshot.analysis.declarations.get(declaration_index)?;
            if declaration.import_source.is_some() {
                let resolution = self.resolve_import_target(snapshot, declaration);
                if resolution.ambiguous {
                    return None;
                }
                let SemanticTarget::Declaration(target) = resolution.target? else {
                    return None;
                };
                return self.type_definition_target(&target.uri, target.span, seen);
            }
            if analysis::is_type_declaration_kind(declaration.kind) {
                return Some(TypeTarget {
                    uri: snapshot.uri.clone(),
                    declaration_index,
                });
            }
            let type_index = snapshot.analysis.declared_type_index(declaration_index)?;
            let type_declaration = snapshot.analysis.declarations.get(type_index)?;
            self.type_definition_target(&snapshot.uri, type_declaration.span, seen)
        })();
        seen.remove(&key);
        result
    }

    fn references_json(
        &self,
        occurrence: &SemanticOccurrence,
        include_declaration: bool,
    ) -> Option<Vec<Value>> {
        let occurrences = self.collect_occurrences(occurrence, true)?;
        let definition = occurrence
            .logical
            .as_ref()
            .and_then(SemanticTarget::declaration)
            .map(|target| (target.uri.as_str(), target.span))
            .or_else(|| {
                occurrence
                    .binding_span
                    .map(|span| (occurrence.uri.as_str(), span))
            });
        let mut locations = occurrences
            .into_iter()
            .filter(|candidate| {
                include_declaration
                    || !definition
                        .is_some_and(|(uri, span)| candidate.uri == uri && candidate.span == span)
            })
            .filter_map(|candidate| {
                let snapshot = self.snapshot(&candidate.uri)?;
                Some(json!({
                    "uri": candidate.uri,
                    "range": snapshot.range_json(candidate.span)
                }))
            })
            .collect::<Vec<_>>();
        if include_declaration
            && occurrence
                .logical
                .as_ref()
                .is_some_and(SemanticTarget::is_prelude_declaration)
        {
            locations.extend(self.definition_json(occurrence));
        }
        locations.sort_by(|left, right| {
            let left_uri = left.get("uri").and_then(Value::as_str).unwrap_or("");
            let right_uri = right.get("uri").and_then(Value::as_str).unwrap_or("");
            left_uri.cmp(right_uri)
        });
        locations.dedup();
        Some(locations)
    }

    fn document_highlights_json(&self, occurrence: &SemanticOccurrence) -> Option<Vec<Value>> {
        let occurrences = self.collect_occurrences(occurrence, true)?;
        let mut highlights = occurrences
            .into_iter()
            .filter(|candidate| candidate.uri == occurrence.uri)
            .filter_map(|candidate| {
                let snapshot = self.snapshot(&candidate.uri)?;
                let declaration = candidate
                    .logical
                    .as_ref()
                    .and_then(SemanticTarget::declaration)
                    .is_some_and(|target| {
                        canonical_uri(&target.uri) == canonical_uri(&candidate.uri)
                            && target.span == candidate.span
                    });
                let kind = if declaration
                    || candidate.binding_span == Some(candidate.span)
                    || span_is_write(&snapshot.text, candidate.span)
                {
                    3
                } else {
                    2
                };
                Some(json!({
                    "range": snapshot.range_json(candidate.span),
                    "kind": kind
                }))
            })
            .collect::<Vec<_>>();
        highlights.dedup();
        Some(highlights)
    }

    fn rename_json(
        &self,
        occurrence: &SemanticOccurrence,
        new_name: &str,
    ) -> Result<Option<Value>, String> {
        if occurrence.rename_placeholder() == new_name {
            return Ok(None);
        }
        let Some(occurrences) = self.collect_occurrences(occurrence, false) else {
            return Ok(None);
        };
        self.assert_no_rename_conflicts(&occurrences, new_name)?;
        let mut changes: BTreeMap<String, Vec<(Span, Value)>> = BTreeMap::new();
        for candidate in occurrences
            .into_iter()
            .filter(SemanticOccurrence::can_rename)
        {
            let Some(snapshot) = self.snapshot(&candidate.uri) else {
                return Ok(None);
            };
            changes.entry(candidate.uri).or_default().push((
                candidate.span,
                json!({
                    "range": snapshot.range_json(candidate.span),
                    "newText": new_name
                }),
            ));
        }
        if changes.values().all(Vec::is_empty) {
            return Ok(None);
        }
        let mut serialized = Map::new();
        for (uri, mut edits) in changes {
            edits.sort_by_key(|(span, _)| (span.start, span.end));
            serialized.insert(
                uri,
                Value::Array(edits.into_iter().map(|(_, edit)| edit).collect()),
            );
        }
        Ok(Some(json!({ "changes": serialized })))
    }

    fn assert_no_rename_conflicts(
        &self,
        occurrences: &[SemanticOccurrence],
        new_name: &str,
    ) -> Result<(), String> {
        let mut by_uri: BTreeMap<&str, Vec<&SemanticOccurrence>> = BTreeMap::new();
        for occurrence in occurrences {
            by_uri
                .entry(occurrence.uri.as_str())
                .or_default()
                .push(occurrence);
        }

        for (uri, file_occurrences) in by_uri {
            let Some(snapshot) = self.snapshot(uri) else {
                return Err(format!("cannot verify rename safety for {uri}"));
            };
            for occurrence in &file_occurrences {
                let target = self.rename_target_declaration(occurrence);
                let lexical_conflict = snapshot.analysis.declarations.iter().any(|declaration| {
                    declaration.lexical
                        && !declaration.member
                        && declaration.name == new_name
                        && (span_contains(declaration.scope, occurrence.span.start)
                            || target.as_ref().is_some_and(|target| {
                                target.uri == uri
                                    && target.lexical
                                    && !target.member
                                    && same_span(declaration.scope, target.scope)
                            }))
                });
                if lexical_conflict {
                    return Err(format!(
                        "renaming to `{new_name}` conflicts with an existing declaration in {uri}"
                    ));
                }

                let Some(target) = target else {
                    continue;
                };
                if target.uri != uri || !target.member {
                    continue;
                }
                let member_conflict = snapshot.analysis.declarations.iter().any(|declaration| {
                    declaration.member
                        && declaration.name == new_name
                        && same_member_container(
                            declaration.container.as_deref(),
                            target.container.as_deref(),
                        )
                });
                if member_conflict {
                    return Err(format!(
                        "renaming to `{new_name}` conflicts with an existing member in {uri}"
                    ));
                }
            }

            let touches_exports = file_occurrences.iter().any(|occurrence| {
                matches!(
                    occurrence.role,
                    OccurrenceRole::ExportAlias | OccurrenceRole::ExportSource
                )
            });
            if touches_exports
                && snapshot
                    .analysis
                    .exports
                    .iter()
                    .any(|binding| binding.name == new_name)
            {
                return Err(format!(
                    "renaming to `{new_name}` conflicts with an existing export in {uri}"
                ));
            }
        }
        Ok(())
    }

    fn rename_target_declaration(
        &self,
        occurrence: &SemanticOccurrence,
    ) -> Option<RenameTargetDeclaration> {
        let (uri, span) = if occurrence.local_alias {
            (occurrence.uri.as_str(), occurrence.binding_span?)
        } else {
            let target = occurrence.logical.as_ref()?.declaration()?;
            (target.uri.as_str(), target.span)
        };
        let snapshot = self.snapshot(uri)?;
        let declaration = snapshot
            .analysis
            .declarations
            .iter()
            .find(|declaration| declaration.span == span && declaration.name == occurrence.text)
            .or_else(|| {
                snapshot
                    .analysis
                    .declarations
                    .iter()
                    .find(|declaration| declaration.span == span)
            })?;
        Some(RenameTargetDeclaration {
            uri: uri.to_owned(),
            scope: declaration.scope,
            container: declaration.container.clone(),
            lexical: declaration.lexical,
            member: declaration.member,
        })
    }
}

#[derive(Debug, Clone)]
struct RenameTargetDeclaration {
    uri: String,
    scope: Span,
    container: Option<String>,
    lexical: bool,
    member: bool,
}

fn module_target(uri: &str) -> SemanticTarget {
    SemanticTarget::Module {
        key: format!("module:{uri}"),
        uri: uri.to_owned(),
    }
}

fn std_range_json(span: Span) -> Value {
    let file = crate::stdlib_files::files()
        .find(|file| file.declaration_span_is_valid(span) || file.member_span_is_valid(span))
        .or_else(|| crate::stdlib_files::files().next());
    if let Some(file) = file {
        if let Some(range) = crate::stdlib_files::range_json(file.specifier, span) {
            return range;
        }
    }
    json!({
        "start": { "line": 0, "character": span.start },
        "end": { "line": 0, "character": span.end },
    })
}

fn std_completion_kind(kind: &analysis::StdDefinitionKind) -> u8 {
    match kind {
        analysis::StdDefinitionKind::Export => 7,
        analysis::StdDefinitionKind::EnumMember => 20,
        analysis::StdDefinitionKind::ContractMember => 2,
        analysis::StdDefinitionKind::NamespaceMember => 3,
    }
}

fn assert_local_rename_conflicts(
    analysis: &Analysis,
    target: usize,
    spans: &[Span],
    new_name: &str,
    uri: &str,
) -> Result<(), String> {
    let Some(declaration) = analysis.declarations.get(target) else {
        return Ok(());
    };
    let lexical_conflict = analysis.declarations.iter().any(|candidate| {
        candidate.lexical
            && !candidate.member
            && candidate.name == new_name
            && (spans
                .iter()
                .any(|span| span_contains(candidate.scope, span.start))
                || (declaration.lexical
                    && !declaration.member
                    && same_span(candidate.scope, declaration.scope)))
    });
    if lexical_conflict {
        return Err(format!(
            "renaming to `{new_name}` conflicts with an existing declaration in {uri}"
        ));
    }

    if declaration.member
        && analysis.declarations.iter().any(|candidate| {
            candidate.member
                && candidate.name == new_name
                && same_member_container(
                    candidate.container.as_deref(),
                    declaration.container.as_deref(),
                )
        })
    {
        return Err(format!(
            "renaming to `{new_name}` conflicts with an existing member in {uri}"
        ));
    }

    let touches_exports = analysis.exports.iter().any(|binding| {
        binding.declaration_index == Some(target)
            || (binding.span == declaration.span && binding.module_source.is_none())
    });
    if touches_exports
        && analysis
            .exports
            .iter()
            .any(|binding| binding.name == new_name)
    {
        return Err(format!(
            "renaming to `{new_name}` conflicts with an existing export in {uri}"
        ));
    }
    Ok(())
}

fn same_span(left: Span, right: Span) -> bool {
    left.start == right.start && left.end == right.end
}

fn span_contains(span: Span, offset: usize) -> bool {
    span.start <= offset && offset < span.end
}

fn same_member_container(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left == right
                || left.ends_with(&format!(".{right}"))
                || right.ends_with(&format!(".{left}"))
        }
        (None, None) => true,
        _ => false,
    }
}

fn is_renamable_word(word: &analysis::Word) -> bool {
    is_identifier(&word.text) && !analysis::is_reserved_word(&word.text)
}

fn document_module_references(document: &Document) -> Vec<String> {
    document
        .analysis
        .as_ref()
        .map(|analysis| {
            analysis
                .module_references
                .iter()
                .map(|reference| reference.source.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn uri_depends_on_canonical(
    from_uri: &str,
    target_canonical: &str,
    references_map: &HashMap<String, Vec<String>>,
) -> bool {
    let mut pending = vec![canonical_uri(from_uri)];
    let mut seen = HashSet::new();
    while let Some(uri) = pending.pop() {
        if !seen.insert(uri.clone()) {
            continue;
        }
        let Some(specifiers) = references_map.get(&uri) else {
            continue;
        };
        for specifier in specifiers {
            let Some(candidates) = relative_module_candidates(&uri, specifier) else {
                continue;
            };
            for candidate in candidates {
                let canonical = canonical_uri(&candidate);
                if canonical == target_canonical {
                    return true;
                }
                if references_map.contains_key(&canonical) {
                    pending.push(canonical);
                    break;
                }
            }
        }
    }
    false
}

pub(crate) fn canonical_uri(uri: &str) -> String {
    file_uri_path(uri)
        .map(|path| path_to_file_uri(&normalize_path(&path)))
        .unwrap_or_else(|| uri.to_owned())
}

fn relative_module_candidates(from_uri: &str, specifier: &str) -> Option<Vec<String>> {
    if !(specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/'))
    {
        return None;
    }
    let base_path = file_uri_path(from_uri)?;
    let path = if specifier.starts_with('/') {
        PathBuf::from(specifier)
    } else {
        base_path.parent()?.join(specifier)
    };
    let path = normalize_path(&path);
    let mut with_tsp = path.as_os_str().to_os_string();
    let mut with_declaration = with_tsp.clone();
    with_tsp.push(".tsp");
    with_declaration.push(".d.tsp");
    let index = path.join("index.tsp");
    let declaration_index = path.join("index.d.tsp");

    let mut candidates = Vec::new();
    for candidate in [
        path,
        PathBuf::from(with_tsp),
        PathBuf::from(with_declaration),
        index,
        declaration_index,
    ] {
        let uri = path_to_file_uri(&candidate);
        if !candidates.contains(&uri) {
            candidates.push(uri);
        }
    }
    Some(candidates)
}

pub(crate) fn relative_module_specifier(from_file: &Path, target_file: &Path) -> Option<String> {
    let from_directory = from_file.parent()?;
    let from_components = from_directory.components().collect::<Vec<_>>();
    let target_components = target_file.components().collect::<Vec<_>>();
    let common = from_components
        .iter()
        .zip(target_components.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let mut parts = Vec::new();
    for _ in common..from_components.len() {
        parts.push("..".to_owned());
    }
    for component in &target_components[common..] {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join("/");
    let stripped = joined
        .strip_suffix(".d.tsp")
        .or_else(|| joined.strip_suffix(".tsp"))
        .unwrap_or(&joined);
    let source = if stripped.starts_with("../") {
        stripped.to_owned()
    } else {
        format!("./{stripped}")
    };
    Some(source)
}

pub(crate) fn ends_with_word(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_suffix(word) else {
        return false;
    };
    rest.chars()
        .next_back()
        .is_none_or(|character| !is_identifier_continue(character))
}

pub(crate) fn doc_comment_markdown(source: &str, declaration_start: usize) -> Option<String> {
    let prefix = source.get(..declaration_start.min(source.len()))?;
    let close = prefix.rfind("*/")?;
    if !doc_comment_prefix_allows_declaration(&prefix[close + 2..]) {
        return None;
    }
    let open = prefix[..close].rfind("/*")?;
    if !prefix[open..].starts_with("/**") {
        return None;
    }
    let body = &prefix[open + 3..close];
    let markdown = body
        .lines()
        .map(|line| {
            let trimmed = line.trim_start_matches([' ', '\t']);
            match trimmed.strip_prefix('*') {
                Some(rest) => rest.strip_prefix(' ').unwrap_or(rest),
                None => line,
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let markdown = markdown.trim();
    (!markdown.is_empty()).then(|| markdown.to_owned())
}

fn doc_comment_prefix_allows_declaration(text: &str) -> bool {
    const MODIFIERS: &[&str] = &[
        "export",
        "default",
        "declare",
        "abstract",
        "static",
        "public",
        "private",
        "protected",
        "readonly",
        "override",
        "async",
        "class",
        "interface",
        "enum",
        "type",
        "function",
        "let",
        "const",
        "macro",
        "annotation",
        "namespace",
        "get",
        "set",
    ];
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return true;
        }
        if let Some(after) = rest.strip_prefix('@') {
            let index = after
                .char_indices()
                .find(|(_, character)| {
                    !(character.is_alphanumeric() || matches!(character, '_' | '$' | '.'))
                })
                .map(|(index, _)| index)
                .unwrap_or(after.len());
            if index == 0 {
                return false;
            }
            let mut remainder = &after[index..];
            if let Some(arguments) = remainder.strip_prefix('(') {
                let Some(close) = arguments.find(')') else {
                    return false;
                };
                if arguments[..close].contains(['(', ')', '\r', '\n']) {
                    return false;
                }
                remainder = &arguments[close + 1..];
            }
            rest = remainder;
            continue;
        }
        let mut matched = false;
        for keyword in MODIFIERS {
            if let Some(after) = rest.strip_prefix(keyword) {
                let boundary = after
                    .chars()
                    .next()
                    .is_none_or(|character| !is_identifier_continue(character));
                if boundary {
                    rest = after;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            return false;
        }
    }
}

fn import_source_span(
    snapshot: &SymbolSnapshot,
    declaration: &analysis::Declaration,
) -> Option<Span> {
    named_specifier_pairs(
        &snapshot.text,
        &snapshot.words,
        declaration.full_span,
        declaration.span,
    )
    .into_iter()
    .find_map(|(source, exported)| (exported == declaration.span).then_some(source))
}

fn export_source_span(
    snapshot: &SymbolSnapshot,
    binding: &analysis::ExportBinding,
) -> Option<Span> {
    let bounds = export_statement_bounds(&snapshot.text, &snapshot.words, binding.span);
    named_specifier_pairs(&snapshot.text, &snapshot.words, bounds, binding.span)
        .into_iter()
        .find_map(|(source, exported)| (exported == binding.span).then_some(source))
}

fn named_specifier_pairs(
    text: &str,
    words: &[analysis::Word],
    bounds: Span,
    marker: Span,
) -> Vec<(Span, Span)> {
    let Some(before_marker) = text.get(..marker.start.min(text.len())) else {
        return Vec::new();
    };
    let Some(brace_start) = before_marker.rfind('{') else {
        return Vec::new();
    };
    if brace_start < bounds.start || brace_start >= marker.start {
        return Vec::new();
    }
    let Some(after_marker) = text.get(marker.end.min(text.len())..) else {
        return Vec::new();
    };
    let Some(brace_end) = after_marker
        .find('}')
        .map(|relative| marker.end.min(text.len()) + relative)
    else {
        return Vec::new();
    };
    if brace_end > bounds.end.min(text.len()) {
        return Vec::new();
    }

    let mut segments = Vec::new();
    let mut segment_start = brace_start + 1;
    let Some(inner) = text.get(segment_start..brace_end) else {
        return Vec::new();
    };
    for (relative, character) in inner.char_indices() {
        if character == ',' {
            let end = segment_start + relative;
            segments.push((segment_start, end));
            segment_start = end + 1;
        }
    }
    segments.push((segment_start, brace_end));

    let mut pairs = Vec::new();
    for (segment_start, segment_end) in segments {
        let first_index = words.partition_point(|word| word.span.start < segment_start);
        let segment_words = words[first_index..]
            .iter()
            .take_while(|word| word.span.start < segment_end)
            .filter(|word| word.span.end <= segment_end)
            .collect::<Vec<_>>();
        let mut names = segment_words
            .iter()
            .filter(|word| word.text != "as")
            .copied()
            .collect::<Vec<_>>();
        if names.len() > 1 && names.first().is_some_and(|word| word.text == "type") {
            names.remove(0);
        }
        let (Some(first), Some(last)) = (names.first(), names.last()) else {
            continue;
        };
        pairs.push((first.span, last.span));
    }
    pairs
}

fn export_statement_bounds(text: &str, words: &[analysis::Word], marker: Span) -> Span {
    let mut start = marker.start.saturating_sub(200);
    let limit = words.partition_point(|word| word.span.end <= marker.start);
    for word in words[..limit].iter().rev() {
        if word.text != "export" || word.span.end > marker.start {
            continue;
        }
        let between = text
            .get(word.span.end.min(text.len())..marker.start.min(text.len()))
            .unwrap_or("");
        if !between.contains(';') {
            start = word.span.start;
        }
        break;
    }
    let end = text
        .get(marker.end.min(text.len())..)
        .and_then(|rest| rest.find(';'))
        .map(|relative| marker.end.min(text.len()) + relative + 1)
        .unwrap_or(text.len());
    Span::new(start, end)
}

fn range_offset(document: &Document, position: Option<&Value>) -> Option<usize> {
    position_offset(&document.text, &document.line_index, position)
}

fn is_unannotated_let_or_const(text: &str, declaration: &analysis::Declaration) -> bool {
    if !declaration.lexical
        || declaration.member
        || !matches!(
            declaration.kind,
            analysis::SymbolKind::Variable | analysis::SymbolKind::Constant
        )
        || !(declaration.detail.starts_with("let ") || declaration.detail.starts_with("const "))
    {
        return false;
    }
    let Some(rest) = text.get(declaration.span.end..) else {
        return false;
    };
    let rest = rest.trim_start();
    rest.starts_with('=')
        || rest.starts_with("of ")
        || rest.starts_with("of\n")
        || rest.starts_with("in ")
        || rest.starts_with("in\n")
}

fn hint_in_range(hint: &Value, document: &Document, start: usize, end: usize) -> bool {
    let Some(position) = hint.get("position") else {
        return false;
    };
    let Some(line) = position.get("line").and_then(Value::as_u64) else {
        return false;
    };
    let Some(character) = position.get("character").and_then(Value::as_u64) else {
        return false;
    };
    let offset = document
        .line_index
        .offset(&document.text, line as usize, character as usize);
    start <= offset && offset <= end
}

fn span_is_write(source: &str, span: Span) -> bool {
    let before = source
        .get(..span.start)
        .map(str::trim_end)
        .unwrap_or_default();
    let after = source
        .get(span.end..)
        .map(str::trim_start)
        .unwrap_or_default();
    if before.ends_with("++") || before.ends_with("--") {
        return true;
    }
    if after.starts_with("++") || after.starts_with("--") {
        return true;
    }
    [
        ">>>=", "<<=", ">>=", "**=", "&&=", "||=", "??=", "+=", "-=", "*=", "/=", "%=", "&=", "|=",
        "^=", "=",
    ]
    .into_iter()
    .any(|operator| {
        after.starts_with(operator)
            && !(operator == "=" && (after.starts_with("==") || after.starts_with("=>")))
    })
}

fn signature_argument_name(signature: &analysis::Signature, index: usize) -> Option<String> {
    let parameter = signature.parameters.get(index).or_else(|| {
        signature
            .parameters
            .last()
            .filter(|parameter| parameter.is_rest)
    })?;
    parameter_name_from_label(&parameter.label)
}

fn parameter_name_from_label(label: &str) -> Option<String> {
    let mut label = label.trim();
    loop {
        let stripped = ["public ", "private ", "protected ", "readonly "]
            .into_iter()
            .find_map(|prefix| label.strip_prefix(prefix));
        let Some(stripped) = stripped else {
            break;
        };
        label = stripped.trim_start();
    }
    let label = label.strip_prefix("...").unwrap_or(label).trim_start();
    let name = label.split_once(':')?.0.trim();
    let name = name.strip_suffix('?').unwrap_or(name).trim();
    is_identifier(name).then(|| name.to_owned())
}

fn argument_has_explicit_name(source: &str, offset: usize) -> bool {
    let Some(rest) = source.get(offset..) else {
        return false;
    };
    let rest = rest.trim_start();
    let mut characters = rest.char_indices();
    let Some((_, first)) = characters.next() else {
        return false;
    };
    if !is_identifier_start(first) {
        return false;
    }
    let end = characters
        .find(|(_, character)| !is_identifier_continue(*character))
        .map(|(index, _)| index)
        .unwrap_or(rest.len());
    rest[end..].trim_start().starts_with(':')
}

fn position_offset(text: &str, line_index: &LineIndex, position: Option<&Value>) -> Option<usize> {
    let position = position?;
    let line = usize::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = usize::try_from(position.get("character")?.as_u64()?).ok()?;
    Some(line_index.offset(text, line, character))
}

fn strict_position_offset(
    text: &str,
    line_index: &LineIndex,
    position: Option<&Value>,
) -> Option<usize> {
    let position = position?;
    let line = usize::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = usize::try_from(position.get("character")?.as_u64()?).ok()?;
    let offset = line_index.offset(text, line, character);
    (line_index.position(text, offset) == (line, character)).then_some(offset)
}

fn apply_content_changes(source: &str, changes: &[Value]) -> Option<String> {
    let mut updated = source.to_owned();
    for change in changes {
        let change = change.as_object()?;
        let text = change.get("text")?.as_str()?;
        if let Some(range_length) = change.get("rangeLength") {
            range_length.as_u64()?;
        }
        let Some(range) = change.get("range") else {
            updated = text.to_owned();
            continue;
        };
        let range = range.as_object()?;
        let line_index = LineIndex::new(&updated);
        let start = strict_position_offset(&updated, &line_index, range.get("start"))?;
        let end = strict_position_offset(&updated, &line_index, range.get("end"))?;
        if start > end {
            return None;
        }
        updated.replace_range(start..end, text);
    }
    Some(updated)
}

fn malformed_notification(message: &str) -> Vec<Value> {
    vec![notification(
        "window/logMessage",
        json!({
            "type": 1,
            "message": message,
        }),
    )]
}

fn append_std_documentation(module: &str, offset: usize, markdown: &mut String) {
    let Some(file) = stdlib_files::file(module) else {
        return;
    };
    let Some(documentation) = file.documentation_at(offset) else {
        return;
    };
    if !markdown.contains(&documentation) {
        markdown.push_str("\n\n");
        markdown.push_str(&documentation);
    }
}

/// Declaration line of a standard-library export, rendered the way
/// TypeScript renders a declaration: without the `export` keyword and without
/// the opening brace.
fn std_declaration_line(module: &str, name: &str) -> Option<String> {
    let file = stdlib_files::file(module)?;
    let span = file.declaration_span(name)?;
    let line = file.line_at(span.start).trim();
    let declaration = line
        .strip_prefix("export ")
        .unwrap_or(line)
        .strip_prefix("declare ")
        .unwrap_or_else(|| line.strip_prefix("export ").unwrap_or(line));
    let declaration = declaration.strip_suffix('{').unwrap_or(declaration);
    let declaration = declaration.trim_end();
    (!declaration.is_empty()).then(|| declaration.to_owned())
}

/// Documentation attached to a standard-library export. Only the
/// documentation of the declaration that matches the hovered context is
/// shown, so a merged interface and namespace never repeat their docs.
fn std_declaration_documentation(
    module: &str,
    name: &str,
    kind: Option<stdlib_files::DeclarationKind>,
) -> Option<String> {
    let file = stdlib_files::file(module)?;
    let spans = match kind {
        Some(kind) => file
            .declaration_span_of_kind(name, kind)
            .map(|span| vec![span])
            .unwrap_or_default(),
        None => file.declaration_spans_of(name),
    };
    let mut documentation: Vec<String> = Vec::new();
    for span in spans {
        if let Some(text) = file.documentation_at(span.start) {
            if !documentation.contains(&text) {
                documentation.push(text);
            }
        }
    }
    (!documentation.is_empty()).then(|| documentation.join("\n\n"))
}

fn std_export_markdown(
    module: &str,
    export: &tsp::stdlib::StdExport,
    type_position: bool,
    at_import_site: bool,
) -> String {
    let mut headers: Vec<String> = Vec::new();
    let mut chosen: Option<stdlib_files::DeclarationKind> = None;
    if let Some(file) = stdlib_files::file(module) {
        let class = file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Class);
        let interface =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Interface);
        let enumeration =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Enum);
        let namespace =
            file.has_declaration_of_kind(export.name, stdlib_files::DeclarationKind::Namespace);
        if at_import_site {
            if class {
                headers.push(format!("(alias) class {}", export.name));
                chosen = Some(stdlib_files::DeclarationKind::Class);
            }
            if interface {
                headers.push(format!("(alias) interface {}", export.name));
                chosen = chosen.or(Some(stdlib_files::DeclarationKind::Interface));
            }
            if enumeration {
                headers.push(format!("(alias) enum {}", export.name));
                chosen = chosen.or(Some(stdlib_files::DeclarationKind::Enum));
            }
            if namespace {
                headers.push(format!("(alias) namespace {}", export.name));
                chosen = chosen.or(Some(stdlib_files::DeclarationKind::Namespace));
            }
        } else if type_position {
            if class {
                headers.push(format!("class {}", export.name));
                chosen = Some(stdlib_files::DeclarationKind::Class);
            } else if interface {
                headers.push(format!("interface {}", export.name));
                chosen = Some(stdlib_files::DeclarationKind::Interface);
            } else if enumeration {
                headers.push(format!("enum {}", export.name));
                chosen = Some(stdlib_files::DeclarationKind::Enum);
            } else if namespace {
                headers.push(format!("namespace {}", export.name));
                chosen = Some(stdlib_files::DeclarationKind::Namespace);
            }
        } else if namespace {
            headers.push(format!("namespace {}", export.name));
            chosen = Some(stdlib_files::DeclarationKind::Namespace);
        } else if class {
            headers.push(format!("class {}", export.name));
            chosen = Some(stdlib_files::DeclarationKind::Class);
        } else if enumeration {
            headers.push(format!("enum {}", export.name));
            chosen = Some(stdlib_files::DeclarationKind::Enum);
        } else if interface {
            headers.push(format!("interface {}", export.name));
            chosen = Some(stdlib_files::DeclarationKind::Interface);
        }
    }
    if headers.is_empty() {
        if let Some(line) = std_declaration_line(module, export.name) {
            headers.push(line);
        }
    }
    if headers.is_empty() {
        headers.push(format!(
            "{} {}",
            analysis::std_export_kind_label(export),
            export.name
        ));
    }
    let mut markdown = format!("```tsp\n{}\n```", headers.join("\n"));
    if let Some(documentation) = std_declaration_documentation(module, export.name, chosen) {
        markdown.push_str("\n\n");
        markdown.push_str(&documentation);
    }
    markdown
}

fn std_namespace_member_markdown(
    module: &str,
    member: &analysis::StdNamespaceMemberInfo,
) -> String {
    let file = stdlib_files::file(module);
    let qualified = file
        .map(|file| {
            let declaration = if member.kind == stdlib_files::DeclarationKind::Function {
                file.source
                    .get(member.full_span.start..member.full_span.end)
                    .unwrap_or_default()
                    .trim()
            } else {
                file.line_at(member.span.start).trim()
            };
            let declaration = declaration.strip_prefix("export ").unwrap_or(declaration);
            let declaration = declaration.strip_prefix("declare ").unwrap_or(declaration);
            let declaration = declaration.strip_suffix('{').unwrap_or(declaration);
            let declaration = declaration.trim_end();
            let (keyword, rest) = declaration
                .split_once(|character: char| character.is_whitespace())
                .unwrap_or((declaration, ""));
            let rest = rest.trim_start();
            if rest.is_empty() {
                format!("{keyword} {}", member.namespace)
            } else {
                format!("{keyword} {}.{}", member.namespace, rest)
            }
        })
        .unwrap_or_else(|| member.name.clone());
    let mut markdown = format!("```tsp\n{qualified}\n```");
    if let Some(file) = file {
        if let Some(documentation) = file.documentation_at(member.span.start) {
            if !markdown.contains(&documentation) {
                markdown.push_str("\n\n");
                markdown.push_str(&documentation);
            }
        }
    }
    markdown
}

fn std_prelude_member_markdown(member: &analysis::PreludeMemberInfo) -> String {
    let signature = member.signature.trim();
    let mut markdown = format!("```tsp\n{signature}\n```");
    if let Some(file) = stdlib_files::file(&member.module) {
        if let Some(documentation) = file.documentation_at(member.span.start) {
            markdown.push_str("\n\n");
            markdown.push_str(&documentation);
        }
    }
    markdown
}

fn ast_member_markdown(member: &analysis::AstMemberInfo) -> String {
    let signature = member.signature.trim();
    let mut markdown = format!("```tsp\n{signature}\n```");
    if let Some(file) = stdlib_files::file("std/ast") {
        if let Some(span) = file.member_span(&member.contract_name, &member.name) {
            if let Some(documentation) = file.documentation_at(span.start) {
                markdown.push_str("\n\n");
                markdown.push_str(&documentation);
            }
        }
    }
    markdown
}

fn std_contract_member_markdown(
    contract: tsp::stdlib::StdTypeContract,
    member: tsp::stdlib::StdMember,
) -> String {
    let classification = match member.kind {
        tsp::stdlib::StdMemberKind::Method if member.is_static => "static method",
        tsp::stdlib::StdMemberKind::Method => "method",
        tsp::stdlib::StdMemberKind::Property => "property",
        tsp::stdlib::StdMemberKind::Constructor => "constructor",
    };
    let visibility = match member.visibility {
        tsp::stdlib::StdMemberVisibility::Public => "public",
    };
    let mut markdown = format!(
        "standard {classification} `{}.{}`\n\nModule: `{}`\n\nVisibility: `{visibility}`",
        contract.name, member.signature, contract.specifier
    );
    if let Some(file) = stdlib_files::file(contract.specifier) {
        if let Some(span) = file.member_span(contract.name, member.name) {
            append_std_documentation(contract.specifier, span.start, &mut markdown);
        }
    }
    markdown
}

fn std_enum_member_markdown(
    module: &str,
    enum_name: &str,
    member: &tsp::stdlib::StdEnumMember,
) -> String {
    let detail = match member.kind {
        tsp::stdlib::StdEnumMemberKind::Constant => member
            .value
            .map(|value| match value {
                tsp::stdlib::StdEnumMemberValue::Number(value) => format!(" = {value}"),
                tsp::stdlib::StdEnumMemberValue::String(value) => format!(" = {value:?}"),
            })
            .unwrap_or_default(),
        tsp::stdlib::StdEnumMemberKind::Tagged => {
            let fields = member
                .fields
                .iter()
                .map(|field| format!("{}: {}", field.name, field.type_name))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({fields})")
        }
    };
    format!(
        "standard enum member `{enum_name}.{}{detail}`\n\nModule: `{module}`",
        member.name
    )
}

fn std_qualified_enum_member_markdown(
    module: &str,
    member: &analysis::QualifiedEnumMemberInfo,
) -> String {
    let file = stdlib_files::file(module);
    let declaration = file
        .and_then(|file| file.enum_member_declaration(&member.enum_name, &member.member_name))
        .unwrap_or_else(|| member.member_name.clone());
    let mut markdown = format!(
        "standard enum member `{}.{}`\n\nModule: `{module}`",
        member.enum_name, declaration
    );
    if let Some(documentation) = file.and_then(|file| file.documentation_at(member.span.start)) {
        markdown.push_str("\n\n");
        markdown.push_str(&documentation);
    }
    markdown
}

fn std_module_markdown(module: &str) -> String {
    let Some(exports) = tsp::stdlib::module_exports(module) else {
        return format!("unknown standard library module `{module}`");
    };
    let names = exports
        .iter()
        .map(|export| {
            format!(
                "`{}` ({})",
                export.name,
                analysis::std_export_kind_label(export)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("standard library module `{module}`\n\nExports: {names}")
}

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "positionEncoding": "utf-16",
            "textDocumentSync": {
                "openClose": true,
                "change": 2,
                "save": {
                    "includeText": true
                }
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
                "triggerCharacters": ["@", ".", "?", "/", "\"", "'"]
            },
            "signatureHelpProvider": {
                "triggerCharacters": ["(", ","]
            },
            "inlayHintProvider": true,
            "renameProvider": {
                "prepareProvider": true
            },
            "documentSymbolProvider": true,
            "codeActionProvider": {
                "codeActionKinds": ["quickfix"]
            },
            "callHierarchyProvider": true,
            "typeHierarchyProvider": true,
            "workspaceSymbolProvider": true,
            "workspace": {
                "workspaceFolders": {
                    "supported": true,
                    "changeNotifications": true
                },
                "fileOperations": {
                    "didCreate": {
                        "filters": [{"pattern": {"glob": "**/*.tsp"}}]
                    },
                    "didRename": {
                        "filters": [{"pattern": {"glob": "**/*.tsp"}}]
                    },
                    "didDelete": {
                        "filters": [{"pattern": {"glob": "**/*.tsp"}}]
                    }
                }
            },
            "semanticTokensProvider": {
                "legend": {
                    "tokenTypes": analysis::SEMANTIC_TOKEN_TYPES.as_slice(),
                    "tokenModifiers": []
                },
                "full": true,
                "range": true
            }
        },
        "serverInfo": {
            "name": "tsp-lsp",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

fn compilation_target_from_config(value: Option<&Value>) -> Option<CompilationTarget> {
    let config = target_config_object(value?)?;
    let mut target = CompilationTarget::host();
    if let Some(platform) = config
        .get("platform")
        .and_then(Value::as_str)
        .and_then(|value| Platform::parse(value.trim()))
    {
        target.platform = platform;
    }
    if let Some(architecture) = config
        .get("architecture")
        .and_then(Value::as_str)
        .and_then(|value| Architecture::parse(value.trim()))
    {
        target.architecture = architecture;
    }
    if let Some(evaluation) = config
        .get("evaluation")
        .and_then(Value::as_str)
        .and_then(|value| EvaluationPhase::parse(value.trim()))
    {
        target.evaluation = evaluation;
    }
    Some(target)
}

fn target_config_object(value: &Value) -> Option<&Map<String, Value>> {
    let object = value.as_object()?;
    if has_target_keys(object) {
        return Some(object);
    }
    ["tsp", "compilationTarget", "target"]
        .into_iter()
        .filter_map(|key| object.get(key).and_then(Value::as_object))
        .find(|nested| has_target_keys(nested))
}

fn has_target_keys(object: &Map<String, Value>) -> bool {
    object.contains_key("platform")
        || object.contains_key("architecture")
        || object.contains_key("evaluation")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StdImportFix {
    title: String,
    span: Span,
    new_text: String,
}

fn edit_range_json(document: &Document, span: Span) -> Value {
    if span.start == span.end {
        let position = document.position_json(span.start);
        json!({
            "start": position,
            "end": position
        })
    } else {
        document.range_json(span)
    }
}

fn std_import_fix(document: &Document, offset: usize, code: &str) -> Option<StdImportFix> {
    let source = &document.text;
    let source_file = document.parse_syntax().ok()?;
    let mut imports = Vec::new();
    collect_imports(&source_file.statements, &mut imports);
    for import in imports {
        if !tsp::stdlib::is_std_specifier(&import.source.value) {
            continue;
        }
        let Some(specifier) = import.named_imports.iter().find(|specifier| {
            (specifier.span.start <= offset && offset <= specifier.span.end)
                || specifier.local.as_ref().is_some_and(|local| {
                    (local.span.start <= offset && offset <= local.span.end)
                        || local.span.end == offset
                })
                || (specifier.imported.span().start <= offset
                    && offset <= specifier.imported.span().end)
        }) else {
            continue;
        };
        return match code {
            "std-type-only-import" if !import.is_type_only && !specifier.is_type_only => {
                Some(StdImportFix {
                    title: "Add `type` to standard library import".to_owned(),
                    span: Span::empty(specifier.imported.span().start),
                    new_text: "type ".to_owned(),
                })
            }
            "std-value-only-type-import" if specifier.is_type_only => Some(StdImportFix {
                title: "Remove `type` from standard library import".to_owned(),
                span: keyword_prefix_span(
                    source,
                    specifier.span.start,
                    specifier.imported.span().start,
                    "type",
                )?,
                new_text: String::new(),
            }),
            "std-value-only-type-import" if import.is_type_only => {
                remove_type_import_fix(source, import, specifier).map(|fix| StdImportFix {
                    title: "Remove `type` from standard library import".to_owned(),
                    ..fix
                })
            }
            "unknown-std-export" => {
                let exported = module_export_name_text(&specifier.imported);
                let candidate = unique_std_export_candidate(&import.source.value, &exported)?;
                Some(StdImportFix {
                    title: format!("Import `{candidate}` from `{}`", import.source.value),
                    span: specifier.imported.span(),
                    new_text: candidate,
                })
            }
            _ => None,
        };
    }
    None
}

fn auto_import_diagnostic_target(
    code: &str,
    message: &str,
) -> Option<(String, crate::auto_import::AutoImportContext)> {
    use crate::auto_import::AutoImportContext;

    let backticked = |prefix: &str| -> Option<String> {
        let rest = message.strip_prefix(prefix)?;
        let end = rest.find('`')?;
        let name = &rest[..end];
        (!name.is_empty()).then(|| name.to_owned())
    };
    if matches!(code, "unknown-annotation" | "") {
        if let Some(name) = backticked("unknown annotation or macro `@")
            .or_else(|| backticked("unknown nested annotation `@"))
        {
            return Some((name, AutoImportContext::Annotation));
        }
    }
    if matches!(code, "unknown-type" | "") {
        if let Some(name) = backticked("cannot find type name `") {
            return Some((name, AutoImportContext::Type));
        }
    }
    if matches!(code, "semantic-error" | "unknown-name" | "") {
        if let Some(name) = backticked("cannot find name `") {
            return Some((name, AutoImportContext::Value));
        }
    }
    None
}

#[derive(Debug, Clone, Copy)]
struct UsingAwaitCandidate {
    span: Span,
    is_await: bool,
    await_allowed: bool,
}

const USING_AWAIT_FIX_TITLE: &str = "Change to `await using`";

fn using_await_fix(
    document: &Document,
    offset: usize,
    code: &str,
    message: &str,
) -> Option<StdImportFix> {
    if code != "using-resource-type"
        || !message.contains("only supports an asynchronous `dispose()` result")
    {
        return None;
    }
    let source_file = document.parse_syntax().ok()?;
    let using = find_using_statement(&source_file.statements, offset, true)?;
    if using.is_await || !using.await_allowed {
        return None;
    }
    Some(StdImportFix {
        title: USING_AWAIT_FIX_TITLE.to_owned(),
        span: Span::empty(using.span.start),
        new_text: "await ".to_owned(),
    })
}

fn override_member_fix(document: &Document, offset: usize, code: &str) -> Option<StdImportFix> {
    if code != "override-member-not-found" {
        return None;
    }
    let source = &document.text;
    let source_file = document.parse_syntax().ok()?;
    let member_span = find_override_member(&source_file.statements, offset)?;
    let tokens = tsp::lexer::tokenize(source).ok()?;
    let keyword = tokens
        .iter()
        .find(|token| {
            member_span.start <= token.span.start
                && token.span.end <= member_span.end
                && token.text == "override"
                && !source
                    .get(..token.span.start)
                    .is_some_and(|prefix| prefix.trim_end().ends_with('@'))
        })?
        .span;
    let mut end = keyword.end;
    while matches!(source.as_bytes().get(end), Some(b' ' | b'\t')) {
        end += 1;
    }
    if source[end..].starts_with("\r\n") {
        end += 2;
        while matches!(source.as_bytes().get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
    } else if source[end..].starts_with('\n') {
        end += 1;
        while matches!(source.as_bytes().get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
    }
    Some(StdImportFix {
        title: "Remove `override` modifier".to_owned(),
        span: Span::new(keyword.start, end),
        new_text: String::new(),
    })
}

fn find_override_member(statements: &[Statement], offset: usize) -> Option<Span> {
    statements.iter().find_map(|statement| {
        if !span_contains(statement.span, offset) {
            return None;
        }
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    find_override_member(std::slice::from_ref(declaration), offset)
                }
                ExportKind::DefaultExpression(_)
                | ExportKind::Named { .. }
                | ExportKind::All { .. } => None,
            },
            StatementKind::Class(class) => class.members.iter().find_map(|member| {
                if !span_contains(member.span, offset) {
                    return None;
                }
                if class_member_is_override(member) {
                    return Some(member.span);
                }
                find_override_member_in_class_member(member, offset)
            }),
            StatementKind::Namespace(namespace) => find_override_member(&namespace.body, offset),
            StatementKind::DeclareGlobal(declare_global) => {
                find_override_member(&declare_global.body, offset)
            }
            StatementKind::Function(function) => {
                find_override_member(&function.body.statements, offset)
            }
            _ => None,
        }
    })
}

fn find_override_member_in_class_member(member: &ClassMember, offset: usize) -> Option<Span> {
    let body = match &member.kind {
        ClassMemberKind::Method(method) => Some(&method.body),
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            accessor.body.as_ref()
        }
        ClassMemberKind::Constructor(constructor) => Some(&constructor.body),
        ClassMemberKind::StaticBlock(block) => Some(&block.body),
        ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => None,
    }?;
    find_override_member(&body.statements, offset)
}

fn class_member_is_override(member: &ClassMember) -> bool {
    match &member.kind {
        ClassMemberKind::Field(field) => field.modifiers.is_override,
        ClassMemberKind::Method(method) => method.modifiers.is_override,
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            accessor.modifiers.is_override
        }
        ClassMemberKind::Constructor(constructor) => constructor.modifiers.is_override,
        ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => false,
    }
}

fn non_exhaustive_match_fix(
    document: &Document,
    offset: usize,
    code: &str,
    message: &str,
) -> Option<StdImportFix> {
    if code != "non-exhaustive-match" {
        return None;
    }
    let analysis = document.analysis.as_ref()?;
    let match_expression = analysis
        .match_expressions
        .iter()
        .filter(|expression| span_contains(expression.span, offset))
        .min_by_key(|expression| expression.span.len())?;
    let missing = missing_match_patterns(message);
    if missing.is_empty() {
        return None;
    }
    let (span, new_text) = match_arm_insertion(&document.text, match_expression, &missing)?;
    Some(StdImportFix {
        title: if missing.len() == 1 {
            "Add missing match arm".to_owned()
        } else {
            "Add missing match arms".to_owned()
        },
        span,
        new_text,
    })
}

fn missing_match_patterns(message: &str) -> Vec<String> {
    let Some(missing) = message.split_once("missing ").map(|(_, missing)| missing) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    let mut rest = missing;
    while let Some(open) = rest.find('`') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('`') else {
            break;
        };
        let candidate = rest[..close].trim();
        rest = &rest[close + 1..];
        let candidate = if let Some((base, _)) = candidate.split_once('(') {
            let base = base.trim();
            valid_match_path(base).then(|| format!("{base}(_)"))
        } else {
            valid_match_pattern(candidate).then(|| candidate.to_owned())
        };
        if let Some(candidate) = candidate {
            if !patterns.contains(&candidate) {
                patterns.push(candidate);
            }
        }
    }
    patterns
}

fn valid_match_pattern(pattern: &str) -> bool {
    matches!(pattern, "true" | "false") || valid_match_path(pattern)
}

fn valid_match_path(pattern: &str) -> bool {
    !pattern.is_empty() && pattern.split('.').all(is_identifier)
}

fn match_arm_insertion(
    source: &str,
    match_expression: &tsp::ast::MatchExpression,
    patterns: &[String],
) -> Option<(Span, String)> {
    let close = match_expression.span.end.checked_sub(1)?;
    if source.as_bytes().get(close) != Some(&b'}') {
        return None;
    }
    let close_line_start = source[..close].rfind('\n').map_or(0, |newline| newline + 1);
    let close_indent = &source[close_line_start..close];
    let own_line = close_indent
        .chars()
        .all(|character| character == ' ' || character == '\t');
    if !own_line {
        let arms = patterns
            .iter()
            .map(|pattern| format!("{pattern} => {{}}"))
            .collect::<Vec<_>>()
            .join(" ");
        return Some((Span::empty(close), format!("{arms}, ")));
    }
    let arm_indent = match_expression
        .arms
        .last()
        .map(|arm| line_indent(source, arm.span.start).to_owned())
        .unwrap_or_else(|| format!("{}  ", line_indent(source, match_expression.span.start)));
    let arms = patterns
        .iter()
        .map(|pattern| format!("{arm_indent}{pattern} => {{}},"))
        .collect::<Vec<_>>()
        .join("\n");
    Some((Span::empty(close_line_start), format!("{arms}\n")))
}

fn line_indent(source: &str, offset: usize) -> &str {
    let line_start = source[..offset.min(source.len())]
        .rfind('\n')
        .map_or(0, |newline| newline + 1);
    let prefix = &source[line_start..offset.min(source.len())];
    let indent_len = prefix
        .char_indices()
        .find(|(_, character)| *character != ' ' && *character != '\t')
        .map(|(index, _)| index)
        .unwrap_or(prefix.len());
    &prefix[..indent_len]
}

fn find_using_statement(
    statements: &[Statement],
    offset: usize,
    await_allowed: bool,
) -> Option<UsingAwaitCandidate> {
    statements
        .iter()
        .find_map(|statement| find_using_in_statement(statement, offset, await_allowed))
}

fn find_using_in_statement(
    statement: &Statement,
    offset: usize,
    await_allowed: bool,
) -> Option<UsingAwaitCandidate> {
    if !span_contains(statement.span, offset) {
        return None;
    }
    match &statement.kind {
        StatementKind::Import(_) | StatementKind::TypeAlias(_) => None,
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                find_using_in_statement(declaration, offset, await_allowed)
            }
            ExportKind::DefaultExpression(expression) => {
                find_using_in_expression(expression, offset, await_allowed)
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => None,
        },
        StatementKind::Function(function) => {
            if span_contains(function.body.span, offset) {
                find_using_statement(&function.body.statements, offset, function.is_async)
            } else {
                None
            }
        }
        StatementKind::Class(class) => find_using_in_class_members(&class.members, offset),
        StatementKind::Enum(enum_declaration) => {
            enum_declaration.members.iter().find_map(|member| {
                member.initializer.as_ref().and_then(|initializer| {
                    find_using_in_expression(initializer, offset, await_allowed)
                })
            })
        }
        StatementKind::Interface(interface) => {
            find_using_in_interface_members(&interface.members, offset)
        }
        StatementKind::Namespace(namespace) => {
            find_using_statement(&namespace.body, offset, await_allowed)
        }
        StatementKind::Annotation(annotation) => {
            annotation.constructor.as_ref().and_then(|constructor| {
                if span_contains(constructor.body.span, offset) {
                    find_using_statement(&constructor.body.statements, offset, false)
                } else {
                    None
                }
            })
        }
        StatementKind::Macro(macro_declaration) => {
            if span_contains(macro_declaration.body.span, offset) {
                find_using_statement(&macro_declaration.body.statements, offset, false)
            } else {
                None
            }
        }
        StatementKind::DeclareGlobal(declare_global) => {
            find_using_statement(&declare_global.body, offset, await_allowed)
        }
        StatementKind::Variable(variable) => {
            find_using_in_variable(variable, offset, await_allowed)
        }
        StatementKind::Return(return_statement) => return_statement
            .argument
            .as_ref()
            .and_then(|argument| find_using_in_expression(argument, offset, await_allowed)),
        StatementKind::If(if_statement) => {
            find_using_in_expression(&if_statement.condition, offset, await_allowed)
                .or_else(|| {
                    find_using_in_statement(&if_statement.then_branch, offset, await_allowed)
                })
                .or_else(|| {
                    if_statement.else_branch.as_deref().and_then(|else_branch| {
                        find_using_in_statement(else_branch, offset, await_allowed)
                    })
                })
        }
        StatementKind::While(while_statement) => {
            find_using_in_expression(&while_statement.condition, offset, await_allowed)
                .or_else(|| find_using_in_statement(&while_statement.body, offset, await_allowed))
        }
        StatementKind::DoWhile(do_while_statement) => {
            find_using_in_statement(&do_while_statement.body, offset, await_allowed).or_else(|| {
                find_using_in_expression(&do_while_statement.condition, offset, await_allowed)
            })
        }
        StatementKind::For(for_statement) => {
            let initializer = match &for_statement.initializer {
                Some(ForInitializer::Variable(variable)) => {
                    find_using_in_variable(variable, offset, await_allowed)
                }
                Some(ForInitializer::Expression(expression)) => {
                    find_using_in_expression(expression, offset, await_allowed)
                }
                None => None,
            };
            initializer
                .or_else(|| {
                    for_statement.condition.as_ref().and_then(|condition| {
                        find_using_in_expression(condition, offset, await_allowed)
                    })
                })
                .or_else(|| {
                    for_statement
                        .update
                        .as_ref()
                        .and_then(|update| find_using_in_expression(update, offset, await_allowed))
                })
                .or_else(|| find_using_in_statement(&for_statement.body, offset, await_allowed))
        }
        StatementKind::ForIn(for_in_statement) => {
            let binding = match &for_in_statement.binding {
                ForEachBinding::Variable(variable) => {
                    find_using_in_variable(variable, offset, await_allowed)
                }
                ForEachBinding::Expression(expression) => {
                    find_using_in_expression(expression, offset, await_allowed)
                }
            };
            binding
                .or_else(|| {
                    find_using_in_expression(&for_in_statement.expression, offset, await_allowed)
                })
                .or_else(|| find_using_in_statement(&for_in_statement.body, offset, await_allowed))
        }
        StatementKind::ForOf(for_of_statement) => {
            let binding = match &for_of_statement.binding {
                ForEachBinding::Variable(variable) => {
                    find_using_in_variable(variable, offset, await_allowed)
                }
                ForEachBinding::Expression(expression) => {
                    find_using_in_expression(expression, offset, await_allowed)
                }
            };
            binding
                .or_else(|| {
                    find_using_in_expression(&for_of_statement.expression, offset, await_allowed)
                })
                .or_else(|| find_using_in_statement(&for_of_statement.body, offset, await_allowed))
        }
        StatementKind::Try(try_statement) => {
            let body = find_using_statement(&try_statement.body.statements, offset, await_allowed);
            body.or_else(|| {
                try_statement.catch_clauses.iter().find_map(|clause| {
                    clause
                        .parameter
                        .as_ref()
                        .and_then(|parameter| parameter.guard.as_ref())
                        .and_then(|guard| find_using_in_expression(guard, offset, await_allowed))
                        .or_else(|| {
                            find_using_statement(&clause.body.statements, offset, await_allowed)
                        })
                })
            })
            .or_else(|| {
                try_statement
                    .finally_body
                    .as_ref()
                    .and_then(|finally_body| {
                        find_using_statement(&finally_body.statements, offset, await_allowed)
                    })
            })
        }
        StatementKind::Using(using) => {
            for declaration in &using.declarations {
                if let Some(found) =
                    find_using_in_expression(&declaration.initializer, offset, await_allowed)
                {
                    return Some(found);
                }
            }
            span_contains(using.span, offset).then_some(UsingAwaitCandidate {
                span: using.span,
                is_await: using.is_await,
                await_allowed,
            })
        }
        StatementKind::Block(block) => {
            find_using_statement(&block.statements, offset, await_allowed)
        }
        StatementKind::Expression(expression_statement) => {
            find_using_in_expression(&expression_statement.expression, offset, await_allowed)
        }
        StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => None,
    }
}

fn find_using_in_variable(
    variable: &VariableStatement,
    offset: usize,
    await_allowed: bool,
) -> Option<UsingAwaitCandidate> {
    variable.declarations.iter().find_map(|declaration| {
        declaration
            .initializer
            .as_ref()
            .and_then(|initializer| find_using_in_expression(initializer, offset, await_allowed))
    })
}

fn find_using_in_class_members(
    members: &[ClassMember],
    offset: usize,
) -> Option<UsingAwaitCandidate> {
    for member in members {
        if !span_contains(member.span, offset) {
            continue;
        }
        let found = match &member.kind {
            ClassMemberKind::Field(field) => field
                .initializer
                .as_ref()
                .and_then(|initializer| find_using_in_expression(initializer, offset, false)),
            ClassMemberKind::Method(method) => {
                if span_contains(method.body.span, offset) {
                    find_using_statement(&method.body.statements, offset, method.is_async)
                } else {
                    None
                }
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => accessor
                .body
                .as_ref()
                .filter(|body| span_contains(body.span, offset))
                .and_then(|body| find_using_statement(&body.statements, offset, accessor.is_async)),
            ClassMemberKind::Constructor(constructor) => {
                if span_contains(constructor.body.span, offset) {
                    find_using_statement(&constructor.body.statements, offset, false)
                } else {
                    None
                }
            }
            ClassMemberKind::StaticBlock(block) => {
                find_using_statement(&block.body.statements, offset, false)
            }
            ClassMemberKind::IndexSignature(_) => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn find_using_in_interface_members(
    members: &[InterfaceMember],
    offset: usize,
) -> Option<UsingAwaitCandidate> {
    for member in members {
        if !span_contains(member.span, offset) {
            continue;
        }
        if let InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) = &member.kind
        {
            let found = method
                .body
                .as_ref()
                .filter(|body| span_contains(body.span, offset))
                .and_then(|body| find_using_statement(&body.statements, offset, method.is_async));
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

fn find_using_in_expression(
    expression: &Expression,
    offset: usize,
    await_allowed: bool,
) -> Option<UsingAwaitCandidate> {
    if !span_contains(expression.span, offset) {
        return None;
    }
    match &expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super => None,
        ExpressionKind::ArrayLiteral(elements) => {
            elements.iter().find_map(|element| match element {
                ArrayElement::Expression(expression) => {
                    find_using_in_expression(expression, offset, await_allowed)
                }
                ArrayElement::Spread(spread) => {
                    find_using_in_expression(&spread.argument, offset, await_allowed)
                }
                ArrayElement::Hole => None,
            })
        }
        ExpressionKind::Parenthesized(expression) => {
            find_using_in_expression(expression, offset, await_allowed)
        }
        ExpressionKind::Unary { operand, .. } | ExpressionKind::Update { operand, .. } => {
            find_using_in_expression(operand, offset, await_allowed)
        }
        ExpressionKind::Binary { left, right, .. } => {
            find_using_in_expression(left, offset, await_allowed)
                .or_else(|| find_using_in_expression(right, offset, await_allowed))
        }
        ExpressionKind::InstanceOf { value, .. } => {
            find_using_in_expression(value, offset, await_allowed)
        }
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => find_using_in_expression(condition, offset, await_allowed)
            .or_else(|| find_using_in_expression(when_true, offset, await_allowed))
            .or_else(|| find_using_in_expression(when_false, offset, await_allowed)),
        ExpressionKind::Assignment { target, value, .. } => {
            find_using_in_expression(target, offset, await_allowed)
                .or_else(|| find_using_in_expression(value, offset, await_allowed))
        }
        ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        } => find_using_in_expression(callee, offset, await_allowed)
            .or_else(|| find_using_in_call_arguments(arguments, offset, await_allowed))
            .or_else(|| {
                trailing_closure
                    .as_deref()
                    .and_then(|arrow| find_using_in_arrow(arrow, offset))
            }),
        ExpressionKind::Member { object, .. } => {
            find_using_in_expression(object, offset, await_allowed)
        }
        ExpressionKind::Index { object, index, .. } => {
            find_using_in_expression(object, offset, await_allowed)
                .or_else(|| find_using_in_expression(index, offset, await_allowed))
        }
        ExpressionKind::New {
            callee,
            arguments,
            trailing_closure,
            ..
        } => find_using_in_expression(callee, offset, await_allowed)
            .or_else(|| find_using_in_call_arguments(arguments, offset, await_allowed))
            .or_else(|| {
                trailing_closure
                    .as_deref()
                    .and_then(|arrow| find_using_in_arrow(arrow, offset))
            }),
        ExpressionKind::Await(expression) => {
            find_using_in_expression(expression, offset, await_allowed)
        }
        ExpressionKind::Yield(yield_expression) => yield_expression
            .argument
            .as_deref()
            .and_then(|argument| find_using_in_expression(argument, offset, await_allowed)),
        ExpressionKind::Arrow(arrow) => find_using_in_arrow(arrow, offset),
        ExpressionKind::Function(function) => {
            if span_contains(function.body.span, offset) {
                find_using_statement(&function.body.statements, offset, function.is_async)
            } else {
                None
            }
        }
        ExpressionKind::Class(class) => find_using_in_class_members(&class.members, offset),
        ExpressionKind::Import(import) => {
            find_using_in_expression(&import.argument, offset, await_allowed)
        }
        ExpressionKind::As { expression, .. } => {
            find_using_in_expression(expression, offset, await_allowed)
        }
        ExpressionKind::Match(match_expression) => find_using_in_expression(
            &match_expression.subject,
            offset,
            await_allowed,
        )
        .or_else(|| {
            match_expression.arms.iter().find_map(|arm| {
                arm.guard
                    .as_ref()
                    .and_then(|guard| find_using_in_expression(guard, offset, await_allowed))
                    .or_else(|| match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            find_using_in_expression(expression, offset, await_allowed)
                        }
                        MatchArmBody::Block(block) => {
                            find_using_statement(&block.statements, offset, await_allowed)
                        }
                    })
            })
        }),
        ExpressionKind::Template(template) => template
            .expressions
            .iter()
            .find_map(|expression| find_using_in_expression(expression, offset, await_allowed)),
        ExpressionKind::Quote(_) => None,
        ExpressionKind::Annotation(annotation) => {
            annotation
                .arguments
                .iter()
                .find_map(|argument| match argument {
                    AnnotationArgument::Expression(expression) => {
                        find_using_in_expression(expression, offset, await_allowed)
                    }
                    AnnotationArgument::Spread(spread) => {
                        find_using_in_expression(&spread.argument, offset, await_allowed)
                    }
                    AnnotationArgument::Type(_) => None,
                })
        }
    }
}

fn find_using_in_call_arguments(
    arguments: &[CallArgument],
    offset: usize,
    await_allowed: bool,
) -> Option<UsingAwaitCandidate> {
    arguments.iter().find_map(|argument| match argument {
        CallArgument::Expression(expression) => {
            find_using_in_expression(expression, offset, await_allowed)
        }
        CallArgument::Spread(spread) => {
            find_using_in_expression(&spread.argument, offset, await_allowed)
        }
    })
}

fn find_using_in_arrow(
    arrow: &tsp::ast::ArrowFunctionExpression,
    offset: usize,
) -> Option<UsingAwaitCandidate> {
    match &arrow.body {
        ArrowFunctionBody::Block(block) => {
            if span_contains(block.span, offset) {
                find_using_statement(&block.statements, offset, arrow.is_async)
            } else {
                None
            }
        }
        ArrowFunctionBody::Expression(expression) => {
            find_using_in_expression(expression, offset, arrow.is_async)
        }
    }
}

fn remove_type_import_fix(
    source: &str,
    import: &ImportDeclaration,
    specifier: &ImportSpecifier,
) -> Option<StdImportFix> {
    let span = if import.is_type_only {
        let first_binding = import
            .default_import
            .as_ref()
            .map(|identifier| identifier.span.start)
            .into_iter()
            .chain(
                import
                    .namespace_import
                    .as_ref()
                    .map(|identifier| identifier.span.start),
            )
            .chain(import.named_imports.iter().map(|item| item.span.start))
            .min()?;
        keyword_prefix_span(source, import.span.start, first_binding, "type")?
    } else if specifier.is_type_only {
        keyword_prefix_span(
            source,
            specifier.span.start,
            specifier.imported.span().start,
            "type",
        )?
    } else {
        return None;
    };
    Some(StdImportFix {
        title: "Remove `type` from import".to_owned(),
        span,
        new_text: String::new(),
    })
}

fn collect_imports<'statement>(
    statements: &'statement [Statement],
    imports: &mut Vec<&'statement ImportDeclaration>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => imports.push(import),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_imports(std::slice::from_ref(declaration.as_ref()), imports);
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_imports(&namespace.body, imports);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                collect_imports(&declare_global.body, imports);
            }
            _ => {}
        }
    }
}

fn module_export_name_text(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn keyword_prefix_span(source: &str, start: usize, end: usize, keyword: &str) -> Option<Span> {
    let slice = source.get(start..end)?;
    let relative = slice.find(keyword)?;
    let start = start + relative;
    let mut end = start + keyword.len();
    while let Some(character) = source.get(end..)?.chars().next() {
        if !character.is_whitespace() {
            break;
        }
        end += character.len_utf8();
    }
    Some(Span::new(start, end))
}

fn unique_std_export_candidate(module: &str, missing: &str) -> Option<String> {
    let names = tsp::stdlib::module_exports(module)?
        .iter()
        .map(|export| export.name)
        .collect::<Vec<_>>();
    unique_export_candidate(&names, missing)
}

fn unique_export_candidate(names: &[impl AsRef<str>], missing: &str) -> Option<String> {
    let mut candidates = names
        .iter()
        .map(|name| {
            let name = name.as_ref();
            (name, levenshtein(missing, name))
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|(_, distance)| *distance);
    let (best, distance) = candidates.first().copied()?;
    if distance == 0
        || candidates
            .get(1)
            .is_some_and(|(_, next_distance)| *next_distance == distance)
    {
        return None;
    }
    let threshold = 2usize.max(missing.len() / 3);
    (distance <= threshold).then(|| best.to_owned())
}

fn levenshtein(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (left_index, left_character) in left.chars().enumerate() {
        let mut current = Vec::with_capacity(right.len() + 1);
        current.push(left_index + 1);
        for (right_index, right_character) in right.iter().enumerate() {
            let substitution =
                previous[right_index] + usize::from(left_character != *right_character);
            current.push(
                substitution
                    .min(previous[right_index + 1] + 1)
                    .min(current[right_index] + 1),
            );
        }
        previous = current;
    }
    previous[right.len()]
}

fn collect_snapshot_workspace_symbols(
    snapshot: &SymbolSnapshot,
    outline: &[OutlineSymbol],
    query: &str,
    container: Option<&str>,
    output: &mut Vec<Value>,
) {
    for symbol in outline {
        if query.is_empty() || symbol.name.to_lowercase().contains(query) {
            let mut item = json!({
                "name": symbol.name,
                "kind": symbol.kind.lsp_kind(),
                "location": {
                    "uri": snapshot.uri,
                    "range": snapshot.range_json(symbol.selection_span)
                }
            });
            if let Some(container) = container {
                item["containerName"] = Value::String(container.to_owned());
            }
            output.push(item);
        }
        collect_snapshot_workspace_symbols(
            snapshot,
            &symbol.children,
            query,
            Some(&symbol.name),
            output,
        );
    }
}

fn selection_range_json(document: &Document, analysis: &Analysis, offset: usize) -> Value {
    let mut spans = Vec::new();
    if let Some(word) = document.navigation_word_at(offset) {
        spans.push(word.span);
    }
    collect_selection_spans(&analysis.outline, offset, &mut spans);
    spans.retain(|span| span.start <= offset && offset <= span.end);
    spans.sort_by_key(|span| std::cmp::Reverse(span.len()));
    spans.dedup();

    let mut chain = None;
    for span in spans {
        let mut item = json!({ "range": document.range_json(span) });
        if let Some(parent) = chain {
            item["parent"] = parent;
        }
        chain = Some(item);
    }
    chain.unwrap_or_else(|| {
        let empty = Span::empty(offset);
        json!({ "range": document.range_json(empty) })
    })
}

fn collect_selection_spans(outline: &[OutlineSymbol], offset: usize, spans: &mut Vec<Span>) {
    for symbol in outline {
        for span in [symbol.span, symbol.selection_span] {
            if span.start <= offset && offset <= span.end {
                spans.push(span);
            }
        }
        collect_selection_spans(&symbol.children, offset, spans);
    }
}

fn is_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    is_identifier_start(first) && characters.all(is_identifier_continue)
}

fn is_identifier_start(character: char) -> bool {
    character == '_' || character == '$' || is_xid_start(character)
}

fn is_identifier_continue(character: char) -> bool {
    character == '_' || character == '$' || is_xid_continue(character)
}

#[cfg(test)]
mod tests {
    use super::uri::{
        file_uri_path, file_uri_path_for_style, path_to_file_uri, path_to_file_uri_with_style,
        PathUriStyle,
    };
    use super::{apply_content_changes, strict_position_offset, Server};
    use crate::text::LineIndex;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn diagnostic_codes(messages: &[Value]) -> BTreeSet<String> {
        messages
            .iter()
            .filter(|message| {
                message.pointer("/method").and_then(Value::as_str)
                    == Some("textDocument/publishDiagnostics")
            })
            .flat_map(|message| {
                message
                    .pointer("/params/diagnostics")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            })
            .filter_map(|diagnostic| {
                if diagnostic.get("severity") == Some(&json!(4)) {
                    return None;
                }
                diagnostic
                    .get("code")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect()
    }

    fn semantic_token_texts(messages: &[Value], id: u64, source: &str) -> Vec<String> {
        let Some(data) = messages
            .iter()
            .find(|message| message.get("id") == Some(&json!(id)))
            .and_then(|message| message.pointer("/result/data"))
            .and_then(Value::as_array)
        else {
            return Vec::new();
        };

        let lines = source.lines().collect::<Vec<_>>();
        let mut line = 0usize;
        let mut character = 0usize;
        let mut texts = Vec::new();
        for index in (0..data.len()).step_by(5) {
            let Some(token) = data.get(index..index + 5) else {
                break;
            };
            let delta_line = token[0].as_u64().unwrap_or(0) as usize;
            let delta_character = token[1].as_u64().unwrap_or(0) as usize;
            let length = token[2].as_u64().unwrap_or(0) as usize;
            line += delta_line;
            character = if delta_line == 0 {
                character + delta_character
            } else {
                delta_character
            };
            let Some(line_text) = lines.get(line) else {
                continue;
            };
            let units = line_text.encode_utf16().collect::<Vec<_>>();
            let end = character.saturating_add(length).min(units.len());
            if character < end {
                texts.push(String::from_utf16_lossy(&units[character..end]));
            }
        }
        texts
    }

    #[test]
    fn reports_parse_diagnostics_and_capabilities() {
        let mut server = Server::new();
        let initialize = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }));
        assert_eq!(initialize.len(), 1);
        assert_eq!(
            initialize[0].pointer("/result/capabilities/textDocumentSync/change"),
            Some(&json!(2))
        );
        assert_eq!(
            initialize[0].pointer("/result/capabilities/completionProvider/triggerCharacters"),
            Some(&json!(["@", ".", "?", "/", "\"", "'"]))
        );
        assert_eq!(
            initialize[0].pointer("/result/capabilities/codeActionProvider/codeActionKinds"),
            Some(&json!(["quickfix"]))
        );
        assert_eq!(
            initialize[0].pointer(
                "/result/capabilities/workspace/fileOperations/didCreate/filters/0/pattern/glob"
            ),
            Some(&json!("**/*.tsp"))
        );
        assert!(
            initialize[0]
                .pointer("/result/capabilities/documentLinkProvider")
                .is_none(),
            "module specifiers must not advertise document links: {:?}",
            initialize[0]
        );

        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///test.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = ;"
                }
            }
        }));
        assert_eq!(opened.len(), 1);
        assert_eq!(
            opened[0]
                .pointer("/method")
                .and_then(|value| value.as_str()),
            Some("textDocument/publishDiagnostics")
        );
        let diagnostics = opened[0]
            .pointer("/params/diagnostics")
            .and_then(|value| value.as_array())
            .expect("diagnostics array");
        assert!(!diagnostics.is_empty());
        assert_eq!(diagnostics[0].pointer("/code"), Some(&json!("parse-error")));
        assert_eq!(diagnostics[0].pointer("/data/phase"), Some(&json!("parse")));
    }

    #[test]
    fn uses_declaration_context_for_diagnostics_and_hover() {
        let mut server = Server::new();
        let valid_uri = "file:///types%2Ed.tsp";
        let invalid_uri = "file:///implementation.d.tsp";
        let signature = "function create(value: Int): String";
        let valid_source = format!("export {signature}");
        let invalid_source = format!("export {signature} {{ return \"value\" }}");
        let open = |server: &mut Server, uri: &str, text: &str| {
            server.handle_message(json!({
                "jsonrpc": "2.0",
                "id": "__test_initialize__",
                "method": "initialize",
                "params": {}
            }));
            server.handle_message(json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": { "uri": uri, "version": 1, "languageId": "tsp", "text": text }
                }
            }))
        };

        let opened = open(&mut server, valid_uri, &valid_source);
        assert_eq!(
            opened[0].pointer("/params/diagnostics"),
            Some(&json!([])),
            "{opened:#?}"
        );

        let hover = language_request_at(
            &mut server,
            1,
            "textDocument/hover",
            valid_uri,
            &valid_source,
            valid_source.find("create").unwrap(),
        );
        assert!(
            hover
                .pointer("/result/contents/value")
                .and_then(Value::as_str)
                .is_some_and(|value| value.contains(signature)),
            "{hover:#?}"
        );

        let opened = open(&mut server, invalid_uri, &invalid_source);
        let diagnostics = opened
            .iter()
            .find(|message| message.pointer("/params/uri") == Some(&json!(invalid_uri)))
            .and_then(|message| message.pointer("/params/diagnostics"))
            .and_then(Value::as_array)
            .expect("diagnostics for the invalid declaration file");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
        assert_eq!(diagnostics[0]["code"], "declaration-context-implementation");
        assert_eq!(diagnostics[0]["data"]["phase"], "parse");
    }

    #[test]
    fn finds_definitions_in_unopened_declaration_files() {
        let directory = temporary_directory("tsp-lsp-declaration-definitions");
        let types_path = directory.join("types.d.tsp");
        let factory_path = directory.join("factory/index.d.tsp");
        let types_source = "export const defaultValue: Int";
        let factory_source = "export function create(value: Int): String";
        fs::create_dir_all(factory_path.parent().unwrap()).unwrap();
        fs::write(&types_path, types_source).unwrap();
        fs::write(&factory_path, factory_source).unwrap();
        let uri = path_to_file_uri(&directory.join("main.tsp"));
        let source = concat!(
            "import { defaultValue } from \"./types\"\n",
            "import { create } from \"./factory\"\n",
            "const result = create(defaultValue)",
        );
        let mut server = Server::new();
        open_document(&mut server, &uri, source);
        let definitions = [
            ("defaultValue", types_source, path_to_file_uri(&types_path)),
            ("create", factory_source, path_to_file_uri(&factory_path)),
        ]
        .map(|(name, declaration, target_uri)| {
            let response = language_request_at(
                &mut server,
                1,
                "textDocument/definition",
                &uri,
                source,
                source.rfind(name).unwrap(),
            );
            let start = declaration.find(name).unwrap();
            let expected = json!({
                "uri": target_uri,
                "range": {
                    "start": position_json(declaration, start),
                    "end": position_json(declaration, start + name.len())
                }
            });
            (response, expected)
        });
        fs::remove_dir_all(directory).unwrap();
        for (response, expected) in definitions {
            assert_eq!(response.get("result"), Some(&expected), "{response:#?}");
        }
    }

    #[test]
    fn registers_watched_files_when_the_client_supports_dynamic_registration() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "capabilities": {
                    "workspace": {
                        "didChangeWatchedFiles": {
                            "dynamicRegistration": true
                        }
                    }
                }
            }
        }));

        let initialized = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }));
        assert_eq!(initialized.len(), 1);
        assert_eq!(
            initialized[0].get("method"),
            Some(&json!("client/registerCapability"))
        );
        assert_eq!(
            initialized[0].pointer("/params/registrations/0/method"),
            Some(&json!("workspace/didChangeWatchedFiles"))
        );
        assert_eq!(
            initialized[0]
                .pointer("/params/registrations/0/registerOptions/watchers/0/globPattern"),
            Some(&json!("**/*.tsp"))
        );

        let request_id = initialized[0]
            .get("id")
            .cloned()
            .expect("registration request id");
        assert!(server
            .handle_message(json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "result": null
            }))
            .is_empty());

        let repeated = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }));
        assert!(repeated.is_empty());
    }

    #[test]
    fn applies_compilation_target_from_initialization_and_configuration() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "initializationOptions": {
                    "platform": "linux",
                    "architecture": "x64"
                }
            }
        }));

        let source = r#"import { Platform } from "std"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
import { missing } from "./missing"

@Platform(PlatformTarget.Windows)
function platformName(): Int {
  return "windows"
}

@Platform(PlatformTarget.Linux)
function platformName(): Int {
  return 1
}

platformName()
"#;
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///target-selection.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let linux = diagnostic_codes(&opened);
        assert!(linux.is_empty(), "{linux:?}");

        let changed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeConfiguration",
            "params": {
                "settings": {
                    "tsp": {
                        "platform": "windows",
                        "architecture": "x64"
                    }
                }
            }
        }));
        let windows = diagnostic_codes(&changed);
        assert!(windows.contains("return-type-mismatch"), "{windows:?}");
        assert!(windows.contains("module-not-found"), "{windows:?}");

        let restored = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeConfiguration",
            "params": {
                "settings": {
                    "platform": "linux",
                    "architecture": "x64"
                }
            }
        }));
        let linux = diagnostic_codes(&restored);
        assert!(linux.is_empty(), "{linux:?}");
    }

    #[test]
    fn filters_all_analysis_surfaces_for_platform_and_evaluation() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "initializationOptions": {
                    "platform": "linux",
                    "architecture": "x64",
                    "evaluation": "runtime"
                }
            }
        }));

        let source = r#"import { Evaluation, Platform } from "std"
import { EvaluationTarget, PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
import { missing } from "./missing"

@Evaluation(EvaluationTarget.CompileTime)
import { compileOnly } from "./compile-only"

@Platform(PlatformTarget.Windows)
function native(): Int {
  const windowsOnly = 1
  return windowsOnly
}

@Platform(PlatformTarget.Linux)
function native(): Int {
  const linuxOnly = 2
  return linuxOnly
}

native()
const selected = native
"#;
        let uri = "file:///target-e2e.tsp";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let runtime_codes = diagnostic_codes(&opened);
        assert!(
            !runtime_codes.contains("module-not-found"),
            "{runtime_codes:?}"
        );

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let names = symbols[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document symbols")
            .iter()
            .filter_map(|symbol| symbol.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(
            names.iter().filter(|name| **name == "native").count(),
            1,
            "{names:?}"
        );
        assert!(!names.contains(&"windowsOnly"), "{names:?}");

        let completion_offset = source.rfind("native").unwrap() + "native".len();
        let (line, character) = position_of(source, completion_offset);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        let labels = completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .expect("completion items")
            .iter()
            .filter_map(|item| item.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert!(labels.contains(&"native"), "{labels:?}");
        assert!(!labels.contains(&"windowsOnly"), "{labels:?}");

        let tokens = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let token_texts = semantic_token_texts(&tokens, 4, source);
        assert!(token_texts.iter().any(|text| text == "linuxOnly"));
        assert!(!token_texts.iter().any(|text| text == "windowsOnly"));
        assert_eq!(
            token_texts.iter().filter(|text| *text == "native").count(),
            3,
            "{token_texts:?}"
        );

        let workspace_symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "workspace/symbol",
            "params": {
                "query": "windowsOnly"
            }
        }));
        assert_eq!(
            workspace_symbols[0]
                .get("result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(0)
        );

        let (line, character) = position_of(source, source.find("windowsOnly").unwrap());
        let highlight = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/documentHighlight",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(highlight[0].get("result"), Some(&Value::Null));

        let (line, character) = position_of(source, source.rfind("native()").unwrap() + 1);
        let references = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/references",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "context": {"includeDeclaration": true}
            }
        }));
        assert_eq!(
            references[0]
                .get("result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3)
        );

        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "newName": "renamedNative"
            }
        }));
        assert_eq!(
            rename[0]
                .pointer("/result/changes")
                .and_then(|changes| changes.get(uri))
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3),
            "{rename:?}"
        );

        let changed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeConfiguration",
            "params": {
                "settings": {
                    "tsp": {
                        "platform": "linux",
                        "architecture": "x64",
                        "evaluation": "compile-time"
                    }
                }
            }
        }));
        let compile_time_codes = diagnostic_codes(&changed);
        assert!(
            compile_time_codes.contains("module-not-found"),
            "{compile_time_codes:?}"
        );
    }

    #[test]
    fn keeps_user_annotations_that_shadow_compiler_builtins() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "initializationOptions": {
                    "platform": "linux",
                    "architecture": "x64",
                    "evaluation": "runtime"
                }
            }
        }));
        let source = r#"annotation Platform {
  constructor() {}
}

@Platform
function customAnnotated(): Int {
  return 1
}

customAnnotated()
"#;
        let uri = "file:///shadowed-target-annotation.tsp";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        assert!(diagnostic_codes(&opened).is_empty());

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        assert!(symbols[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document symbols")
            .iter()
            .any(|symbol| symbol.get("name") == Some(&json!("customAnnotated"))));
    }

    #[test]
    fn keeps_analysis_for_validation_diagnostics() {
        let mut server = Server::new();
        let source = "class Box {\n  value: Int;\n  value: String;\n}\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///validation-error.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let diagnostics = opened[0]
            .pointer("/params/diagnostics")
            .and_then(Value::as_array)
            .expect("diagnostics array");
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.pointer("/code") == Some(&json!("duplicate-member"))));
        assert!(diagnostics
            .iter()
            .all(|diagnostic| diagnostic.pointer("/data/phase") == Some(&json!("validate"))));

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": "file:///validation-error.tsp"}
            }
        }));
        assert_eq!(symbols[0].pointer("/result/0/name"), Some(&json!("Box")));
    }

    #[test]
    fn resolves_hover_definition_and_references() {
        let mut server = Server::new();
        let source = "const answer = 42;\nconst copy = answer;\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///test.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///test.tsp"},
                "position": {"line": 1, "character": 14}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(|value| value.as_str())
            .is_some_and(|value| value.contains("answer")));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": "file:///test.tsp"},
                "position": {"line": 1, "character": 14}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(0))
        );

        let references = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/references",
            "params": {
                "textDocument": {"uri": "file:///test.tsp"},
                "position": {"line": 0, "character": 7},
                "context": {"includeDeclaration": true}
            }
        }));
        assert_eq!(
            references[0]
                .pointer("/result")
                .and_then(|value| value.as_array())
                .map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn completes_members_and_renames_references() {
        let mut server = Server::new();
        let source = concat!(
            "class User {\n",
            "  name: String;\n",
            "  greet(): String {\n",
            "    return this.name;\n",
            "  }\n",
            "}\n\n",
            "const user: User = new User();\n",
            "user.greet();\n",
        );
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///members.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///members.tsp"},
                "position": {"line": 8, "character": 5}
            }
        }));
        let labels = completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .expect("completion items")
            .iter()
            .filter_map(|item| item.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert!(labels.contains(&"greet"));
        assert!(labels.contains(&"name"));

        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": "file:///members.tsp"},
                "position": {"line": 8, "character": 7},
                "newName": "hello"
            }
        }));
        let edits = rename[0]
            .pointer("/result/changes")
            .and_then(Value::as_object)
            .and_then(|changes| changes.get("file:///members.tsp"))
            .and_then(Value::as_array)
            .expect("rename edits");
        assert_eq!(edits.len(), 2);
        assert!(edits
            .iter()
            .all(|edit| edit.get("newText") == Some(&json!("hello"))));

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": "file:///members.tsp"}
            }
        }));
        let outlines = symbols[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("document symbols");
        assert!(outlines
            .iter()
            .any(|symbol| symbol.get("name") == Some(&json!("User"))));

        let workspace = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "workspace/symbol",
            "params": {"query": "greet"}
        }));
        assert_eq!(
            workspace[0]
                .get("result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn applies_multiple_content_changes_with_updated_line_index() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///changes.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = 1;"
                }
            }
        }));

        let changed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": "file:///changes.tsp",
                    "version": 2
                },
                "contentChanges": [
                    {
                        "range": {
                            "start": {"line": 0, "character": 16},
                            "end": {"line": 0, "character": 16}
                        },
                        "text": "\nconst copy = 1;"
                    },
                    {
                        "range": {
                            "start": {"line": 1, "character": 13},
                            "end": {"line": 1, "character": 14}
                        },
                        "text": "value"
                    }
                ]
            }
        }));
        assert!(changed[0]
            .pointer("/params/diagnostics")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty));

        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///changes.tsp"},
                "position": {"line": 1, "character": 14}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("value")));
    }

    #[test]
    fn rejects_malformed_content_changes_atomically() {
        let mut server = Server::new();
        let uri = "file:///malformed-change.tsp";
        let source = "const value = 1;\n";
        open_document(&mut server, uri, source);

        let malformed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": uri, "version": 2},
                "contentChanges": [
                    {"text": "const value = 2;\n"},
                    {
                        "range": {
                            "start": {"line": 99, "character": 0},
                            "end": {"line": 99, "character": 0}
                        },
                        "text": ""
                    }
                ]
            }
        }));
        assert_eq!(
            malformed[0].pointer("/method"),
            Some(&json!("window/logMessage"))
        );
        assert_eq!(
            server
                .documents
                .get(uri)
                .map(|document| document.text.as_str()),
            Some(source)
        );
        assert_eq!(
            server.documents.get(uri).map(|document| document.version),
            Some(1)
        );

        let malformed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": uri, "version": 3},
                "contentChanges": [
                    {
                        "range": {
                            "start": {"line": 0, "character": 16},
                            "end": {"line": 0, "character": 15}
                        },
                        "text": ""
                    }
                ]
            }
        }));
        assert_eq!(
            malformed[0].pointer("/method"),
            Some(&json!("window/logMessage"))
        );
        assert_eq!(
            server
                .documents
                .get(uri)
                .map(|document| document.text.as_str()),
            Some(source)
        );
        assert_eq!(
            server.documents.get(uri).map(|document| document.version),
            Some(1)
        );
    }

    #[test]
    fn validates_utf16_change_positions_without_clamping() {
        let source = "const value = \"😀\";\n";
        let line_index = LineIndex::new(source);
        let emoji = source.find('😀').expect("emoji");

        assert_eq!(
            strict_position_offset(
                source,
                &line_index,
                Some(&json!({"line": 0, "character": 15}))
            ),
            Some(emoji)
        );
        assert_eq!(
            strict_position_offset(
                source,
                &line_index,
                Some(&json!({"line": 0, "character": 16}))
            ),
            None
        );
        assert_eq!(
            strict_position_offset(
                source,
                &line_index,
                Some(&json!({"line": 0, "character": 17}))
            ),
            Some(emoji + '😀'.len_utf8())
        );
        assert_eq!(
            strict_position_offset(
                source,
                &line_index,
                Some(&json!({"line": 0, "character": 999}))
            ),
            None
        );
        assert_eq!(
            strict_position_offset(
                source,
                &line_index,
                Some(&json!({"line": 1, "character": 0}))
            ),
            Some(source.len())
        );
        assert_eq!(
            apply_content_changes(
                source,
                &[json!({
                    "range": {
                        "start": {"line": 0, "character": 15},
                        "end": {"line": 0, "character": 17}
                    },
                    "text": "ok"
                })]
            ),
            Some("const value = \"ok\";\n".to_owned())
        );
    }

    #[test]
    fn clears_analysis_after_a_parse_failure() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///stale.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = 1;\n"
                }
            }
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": "file:///stale.tsp",
                    "version": 2
                },
                "contentChanges": [
                    {"text": "const value = \"\n"}
                ]
            }
        }));

        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///stale.tsp"},
                "position": {"line": 0, "character": 7}
            }
        }));
        assert_eq!(hover[0].pointer("/result"), Some(&Value::Null));

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": "file:///stale.tsp"}
            }
        }));
        assert_eq!(symbols[0].pointer("/result"), Some(&json!([])));

        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": "file:///stale.tsp"},
                "position": {"line": 0, "character": 7},
                "newName": "renamed"
            }
        }));
        assert_eq!(rename[0].pointer("/result"), Some(&Value::Null));
    }

    #[test]
    fn rejects_reserved_words_and_guards_prepare_rename() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///rename.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = 1;\nclass User {}\n"
                }
            }
        }));

        let prepare = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/prepareRename",
            "params": {
                "textDocument": {"uri": "file:///rename.tsp"},
                "position": {"line": 0, "character": 7}
            }
        }));
        assert_eq!(
            prepare[0].pointer("/result/range/start"),
            Some(&json!({"line": 0, "character": 6}))
        );

        let keyword_prepare = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/prepareRename",
            "params": {
                "textDocument": {"uri": "file:///rename.tsp"},
                "position": {"line": 1, "character": 1}
            }
        }));
        assert_eq!(keyword_prepare[0].get("result"), Some(&Value::Null));

        let rejected = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": "file:///rename.tsp"},
                "position": {"line": 0, "character": 7},
                "newName": "class"
            }
        }));
        assert_eq!(rejected[0].pointer("/error/code"), Some(&json!(-32602)));
        assert!(rejected[0]
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains("reserved")));

        let contextual = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": "file:///rename.tsp"},
                "position": {"line": 0, "character": 7},
                "newName": "type"
            }
        }));
        assert!(contextual[0].pointer("/result/changes").is_some());
    }

    #[test]
    fn resolves_qualified_namespace_members() {
        let mut server = Server::new();
        let source = concat!(
            "namespace Models {\n",
            "  export class User {\n",
            "    name: String;\n",
            "  }\n",
            "  class Hidden {}\n",
            "}\n",
            "namespace Models {\n",
            "  export const version = 1;\n",
            "}\n",
            "namespace Models.Admin {\n",
            "  export class Role {}\n",
            "}\n",
            "const user: Models.User = new Models.User();\n",
            "const role: Models.Admin.Role = new Models.Admin.Role();\n",
            "type Missing = Models.Hidden;\n",
        );
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///namespace.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let user_offset = source.find("Models.User").unwrap() + "Models.".len();
        let (user_line, user_character) = position_of(source, user_offset);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///namespace.tsp"},
                "position": {"line": user_line, "character": user_character}
            }
        }));
        let labels = completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .expect("completion items")
            .iter()
            .filter_map(|item| item.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert!(labels.contains(&"User"));
        assert!(labels.contains(&"version"));
        assert!(labels.contains(&"Admin"));
        assert!(!labels.contains(&"Hidden"));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": "file:///namespace.tsp"},
                "position": {"line": user_line, "character": user_character}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(1))
        );

        let hidden_offset = source.find("Models.Hidden").unwrap() + "Models.".len();
        let (hidden_line, hidden_character) = position_of(source, hidden_offset);
        let hidden = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": "file:///namespace.tsp"},
                "position": {"line": hidden_line, "character": hidden_character}
            }
        }));
        assert_eq!(hidden[0].get("result"), Some(&Value::Null));

        let role_offset = source.find("Models.Admin.Role").unwrap() + "Models.Admin.".len();
        let (role_line, role_character) = position_of(source, role_offset);
        let role_completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///namespace.tsp"},
                "position": {"line": role_line, "character": role_character}
            }
        }));
        assert!(role_completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("label") == Some(&json!("Role")))));
    }

    #[test]
    fn resolves_type_aliases_and_document_highlights() {
        let mut server = Server::new();
        let source = concat!(
            "type Value = Int;\n",
            "const first: Value = 1;\n",
            "const second: Value = first;\n",
        );
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///types.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///types.tsp"},
                "position": {"line": 1, "character": 14}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("type alias `Value`")));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": "file:///types.tsp"},
                "position": {"line": 2, "character": 14}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/range/start"),
            Some(&json!({"line": 0, "character": 5}))
        );

        let highlights = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "textDocument/documentHighlight",
            "params": {
                "textDocument": {"uri": "file:///types.tsp"},
                "position": {"line": 2, "character": 14}
            }
        }));
        assert_eq!(
            highlights[0]
                .pointer("/result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3)
        );

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": "file:///types.tsp"}
            }
        }));
        assert_eq!(symbols[0].pointer("/result/0/name"), Some(&json!("Value")));
        assert_eq!(symbols[0].pointer("/result/0/kind"), Some(&json!(11)));
    }

    #[test]
    fn distinguishes_document_highlight_reads_and_writes() {
        let source = concat!("let value = 1\n", "value = 2\n", "const copy = value\n",);
        let uri = "file:///highlight-read-write.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let (line, character) = position_of(source, source.find("value = 2").unwrap());
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/documentHighlight",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        let highlights = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document highlights");
        assert_eq!(highlights.len(), 3, "{highlights:?}");
        assert_eq!(
            highlights
                .iter()
                .filter_map(|highlight| highlight.get("kind").and_then(Value::as_u64))
                .collect::<Vec<_>>(),
            [3, 3, 2],
            "{highlights:?}"
        );
    }

    #[test]
    fn reports_folding_ranges_and_module_links() {
        let mut server = Server::new();
        let source = concat!(
            "import { Value } from \"./types\";\n",
            "\n",
            "class Box {\n",
            "  value: Value = 1;\n",
            "}\n",
        );
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///main.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let folding = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "textDocument/foldingRange",
            "params": {
                "textDocument": {"uri": "file:///main.tsp"}
            }
        }));
        assert_eq!(
            folding[0].pointer("/result/0"),
            Some(&json!({
                "startLine": 2,
                "endLine": 4,
                "kind": "region"
            }))
        );

        let links = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "textDocument/documentLink",
            "params": {
                "textDocument": {"uri": "file:///main.tsp"}
            }
        }));
        assert_eq!(links[0].pointer("/result"), Some(&json!([])));

        let selection = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "textDocument/selectionRange",
            "params": {
                "textDocument": {"uri": "file:///main.tsp"},
                "positions": [{"line": 3, "character": 4}]
            }
        }));
        assert_eq!(
            selection[0].pointer("/result/0/range/start"),
            Some(&json!({"line": 3, "character": 2}))
        );
        assert!(selection[0].pointer("/result/0/parent/range").is_some());
    }

    #[test]
    fn resolves_relative_module_targets_and_preserves_utf16_ranges() {
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {
                "capabilities": {
                    "textDocument": {
                        "definition": {
                            "linkSupport": true
                        }
                    }
                }
            }
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///workspace/%F0%9F%98%80/types.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": "export const Value = 1"
                }
            }
        }));
        let source = "import { Value } from \"./😀/types\";\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///workspace/main.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let links = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/documentLink",
            "params": {
                "textDocument": {"uri": "file:///workspace/main.tsp"}
            }
        }));
        assert_eq!(links[0].pointer("/result"), Some(&json!([])));

        let quote_start = source.find('"').unwrap();
        let quote_end = source.rfind('"').unwrap() + 1;
        let expected_origin = json!({
            "start": {
                "line": 0,
                "character": source[..quote_start].encode_utf16().count()
            },
            "end": {
                "line": 0,
                "character": source[..quote_end].encode_utf16().count()
            }
        });
        assert_eq!(expected_origin["start"]["character"], json!(22));
        assert_eq!(expected_origin["end"]["character"], json!(34));
        for offset in [
            quote_start,
            source.find("./😀/types").unwrap(),
            source.find("😀").unwrap(),
            quote_end - 1,
        ] {
            let definition = language_request_at(
                &mut server,
                2,
                "textDocument/definition",
                "file:///workspace/main.tsp",
                source,
                offset,
            );
            assert_eq!(
                definition.pointer("/result/0/originSelectionRange"),
                Some(&expected_origin),
                "definition did not cover the quoted specifier: {definition}"
            );
            assert_eq!(
                definition.pointer("/result/0/targetUri"),
                Some(&json!("file:///workspace/%F0%9F%98%80/types.tsp"))
            );
        }
    }

    #[test]
    fn rejects_requests_before_initialize_and_duplicate_initialize() {
        let mut server = Server::new();
        let early = server.handle_message(json!({
            "jsonrpc": "2.0", "id": 1, "method": "textDocument/hover",
            "params": {"textDocument": {"uri": "file:///x.tsp"}, "position": {"line": 0, "character": 0}}
        }));
        assert_eq!(early[0].pointer("/error/code"), Some(&json!(-32002)));
        // Notifications before initialize are ignored, not answered.
        assert!(server
            .handle_message(json!({
                "jsonrpc": "2.0", "method": "initialized", "params": {}
            }))
            .is_empty());
        // An initialize notification must not start the session.
        assert!(server
            .handle_message(json!({
                "jsonrpc": "2.0", "method": "initialize", "params": {}
            }))
            .is_empty());
        assert_eq!(server.exit_code(), 0);
        let init = server.handle_message(json!({
            "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {}
        }));
        assert_eq!(init.len(), 1);
        let duplicate = server.handle_message(json!({
            "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {}
        }));
        assert_eq!(duplicate[0].pointer("/error/code"), Some(&json!(-32600)));
        // Exit without shutdown => exit code 1; with shutdown => 0.
        server.handle_message(json!({"jsonrpc": "2.0", "method": "exit"}));
        assert_eq!(server.exit_code(), 1);

        let mut clean = Server::new();
        clean.handle_message(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        );
        clean.handle_message(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}));
        clean.handle_message(json!({"jsonrpc": "2.0", "method": "exit"}));
        assert_eq!(clean.exit_code(), 0);
    }

    #[test]
    fn survives_malformed_frames_and_answers_parse_errors() {
        use crate::protocol::write_message;
        use std::io::Cursor;
        let mut input = Vec::new();
        // Garbage header line, then a valid initialize frame.
        input.extend_from_slice(b"garbage-header\r\n");
        write_message(
            &mut input,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
            }),
        )
        .unwrap();
        // Bad JSON body with a correct Content-Length, then shutdown.
        let bad_body = b"{not json";
        input.extend_from_slice(format!("Content-Length: {}\r\n\r\n", bad_body.len()).as_bytes());
        input.extend_from_slice(bad_body);
        write_message(
            &mut input,
            &json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
        )
        .unwrap();
        write_message(&mut input, &json!({"jsonrpc": "2.0", "method": "exit"})).unwrap();
        let mut server = Server::new();
        let mut output = Vec::new();
        server.run(Cursor::new(input), &mut output).unwrap();
        let mut reader = Cursor::new(output);
        let mut messages = Vec::new();
        while let Some(message) = crate::protocol::read_message(&mut reader).unwrap() {
            messages.push(message);
        }
        assert!(
            messages
                .iter()
                .any(|m| m.pointer("/error/code") == Some(&json!(-32700))),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.get("id") == Some(&json!(1))
                    && m.pointer("/result/capabilities").is_some()),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.get("id") == Some(&json!(2))),
            "{messages:?}"
        );
        assert_eq!(server.exit_code(), 0);
    }

    #[test]
    fn converts_file_uris_across_platform_styles() {
        struct Case {
            label: &'static str,
            uri: &'static str,
            posix: &'static str,
            windows: &'static str,
        }

        let cases = [
            Case {
                label: "unix path with spaces and Unicode",
                uri: "file:///home/naily/My%20File/%E6%96%87%E4%BB%B6.tsp",
                posix: "/home/naily/My File/文件.tsp",
                windows: r"\home\naily\My File\文件.tsp",
            },
            Case {
                label: "windows drive with spaces and Unicode",
                uri: "file:///C:/Users/Jane%20Doe/%F0%9F%98%80.tsp",
                posix: "C:/Users/Jane Doe/😀.tsp",
                windows: r"C:\Users\Jane Doe\😀.tsp",
            },
            Case {
                label: "windows drive root",
                uri: "file:///c:/",
                posix: "c:/",
                windows: r"c:\",
            },
            Case {
                label: "localhost drive URI",
                uri: "file://localhost/C:/work/file.tsp",
                posix: "C:/work/file.tsp",
                windows: r"C:\work\file.tsp",
            },
            Case {
                label: "encoded windows separators",
                uri: "file:///C:%5CUsers%5CJane%20Doe",
                posix: "C:/Users/Jane Doe",
                windows: r"C:\Users\Jane Doe",
            },
            Case {
                label: "UNC authority with spaces",
                uri: "file://file%20server/share/Jane%20Doe/%F0%9F%98%80.tsp",
                posix: "//file server/share/Jane Doe/😀.tsp",
                windows: r"\\file server\share\Jane Doe\😀.tsp",
            },
            Case {
                label: "UNC share root",
                uri: "file://server/share",
                posix: "//server/share",
                windows: r"\\server\share",
            },
            Case {
                label: "query and fragment are ignored",
                uri: "file:///workspace/main.tsp?line=2#L2",
                posix: "/workspace/main.tsp",
                windows: r"\workspace\main.tsp",
            },
        ];

        for case in cases {
            assert_eq!(
                file_uri_path_for_style(case.uri, PathUriStyle::Posix),
                Some(PathBuf::from(case.posix)),
                "{} (posix)",
                case.label
            );
            assert_eq!(
                file_uri_path_for_style(case.uri, PathUriStyle::Windows),
                Some(PathBuf::from(case.windows)),
                "{} (windows)",
                case.label
            );
            let native = if cfg!(windows) {
                case.windows
            } else {
                case.posix
            };
            assert_eq!(
                file_uri_path(case.uri),
                Some(PathBuf::from(native)),
                "{} (native)",
                case.label
            );
        }
    }

    #[test]
    fn encodes_paths_as_file_uris_without_escaping_windows_separators() {
        struct Case {
            label: &'static str,
            path: &'static str,
            style: PathUriStyle,
            uri: &'static str,
        }

        let cases = [
            Case {
                label: "unix path with spaces and Unicode",
                path: "/home/naily/My File/😀.tsp",
                style: PathUriStyle::Posix,
                uri: "file:///home/naily/My%20File/%F0%9F%98%80.tsp",
            },
            Case {
                label: "windows drive with spaces and Unicode",
                path: r"C:\Users\Jane Doe\😀.tsp",
                style: PathUriStyle::Windows,
                uri: "file:///C:/Users/Jane%20Doe/%F0%9F%98%80.tsp",
            },
            Case {
                label: "windows drive root",
                path: r"C:\",
                style: PathUriStyle::Windows,
                uri: "file:///C:/",
            },
            Case {
                label: "UNC path with spaces and Unicode",
                path: r"\\file server\share\Jane Doe\😀.tsp",
                style: PathUriStyle::Windows,
                uri: "file://file%20server/share/Jane%20Doe/%F0%9F%98%80.tsp",
            },
            Case {
                label: "URI delimiters in path segments",
                path: r"/workspace/a%20b#c?.tsp",
                style: PathUriStyle::Posix,
                uri: "file:///workspace/a%2520b%23c%3F.tsp",
            },
        ];

        for case in cases {
            let path = Path::new(case.path);
            let uri = path_to_file_uri_with_style(path, case.style);
            assert_eq!(uri, case.uri, "{} (encode)", case.label);
            if case.style == PathUriStyle::Windows {
                assert!(
                    !uri.contains("%5C"),
                    "{} encoded a Windows separator: {uri}",
                    case.label
                );
            }
            assert_eq!(
                file_uri_path_for_style(&uri, case.style),
                Some(path.to_path_buf()),
                "{} (round trip)",
                case.label
            );
        }

        assert_eq!(
            path_to_file_uri_with_style(Path::new(r"/tmp/a\b.tsp"), PathUriStyle::Posix),
            "file:///tmp/a%5Cb.tsp"
        );
    }

    #[test]
    fn rejects_invalid_file_uris() {
        for uri in [
            "https://example.com/file.tsp",
            "file://",
            "file://server",
            "file:///broken%2",
            "file:///broken%GG",
        ] {
            assert_eq!(file_uri_path(uri), None, "{uri}");
        }
    }

    #[test]
    fn hover_uses_the_current_word_and_describes_std_imports() {
        let mut server = Server::new();
        let source = concat!(
            "import { Array as List } from \"std/collections\";\n",
            "const value = List;\n",
        );
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///std-hover.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));

        let use_offset = source.rfind("List").unwrap();
        let (line, character) = position_of(source, use_offset);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///std-hover.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.starts_with("```tsp")
                    && value.contains("Array")
                    && !value.contains("standard library type and value export")
            }));
        assert_eq!(
            hover[0].pointer("/result/range/start"),
            Some(&json!({"line": line, "character": character}))
        );
        assert_eq!(
            hover[0].pointer("/result/range/end"),
            Some(&json!({"line": line, "character": character + 4}))
        );

        let import_offset = source.find("List").unwrap();
        let (line, character) = position_of(source, import_offset);
        let import_hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///std-hover.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(import_hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.contains("Array") && !value.contains("standard library type and value export")
            }));
        assert_eq!(
            import_hover[0].pointer("/result/range/end"),
            Some(&json!({"line": line, "character": character + 4}))
        );

        let module_offset = source.find("\"std/collections\"").unwrap() + 1;
        let (line, character) = position_of(source, module_offset);
        let module_hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///std-hover.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(module_hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.starts_with("```tsp\nmodule \"std/collections\"\n```")));

        let source = "import { Value } from \"./types\";\nconst copy = Value;\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///local-hover.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let offset = source.rfind("Value").unwrap();
        let (line, character) = position_of(source, offset);
        let local_hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": "file:///local-hover.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(local_hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("imported from")));
        assert_eq!(
            local_hover[0].pointer("/result/range/start"),
            Some(&json!({"line": line, "character": character}))
        );
    }

    #[test]
    fn hovers_standard_contract_members_with_their_owner_and_module() {
        let source = concat!(
            "import { Array } from \"std/collections\";\n",
            "import { Promise } from \"std/async\";\n",
            "const values: Array<Int> = [];\n",
            "const pending: Promise<Int> = Promise.resolve(1);\n",
            "const at = values.at;\n",
            "const then = pending.then;\n",
            "const all = Promise.all;\n",
        );
        let uri = "file:///std-contract-hover.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        for (id, marker, expected, documentation) in [
            (
                38,
                "values.at",
                "at(index: Int): Optional<T>",
                "Looks up an element without trapping on an invalid index.",
            ),
            (
                39,
                "pending.then",
                "then<U, V>(",
                "Registers independent handlers for both outcomes.",
            ),
            (
                40,
                "Promise.all",
                "all<T, R = void>(",
                "Consumes a synchronous iterable and adopts each yielded value.",
            ),
        ] {
            let offset = source.find(marker).expect("member marker")
                + marker.rfind('.').expect("member separator")
                + 1;
            let hover =
                language_request_at(&mut server, id, "textDocument/hover", uri, source, offset);
            let value = hover
                .pointer("/result/contents/value")
                .and_then(Value::as_str)
                .expect("standard member hover");
            assert!(value.contains(expected), "{marker}: {value}");
            assert!(value.starts_with("```tsp\n"), "{marker}: {value}");
            assert!(value.contains(documentation), "{marker}: {value}");
        }
    }

    #[test]
    fn completes_std_imports_namespace_members_and_module_specifiers() {
        let mut server = Server::new();
        let source = "import {  } from \"std\";\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///std-completion.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let offset = source.find('{').unwrap() + 1;
        let (line, character) = position_of(source, offset);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///std-completion.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        let items = completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .expect("completion items");
        assert!(items.iter().any(|item| {
            item.get("label") == Some(&json!("Int")) && item.get("kind") == Some(&json!(7))
        }));
        assert!(!items
            .iter()
            .any(|item| item.get("label") == Some(&json!("Array"))));

        let source = "import { Value } from \"std\";\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///std-specifier.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let offset = source.find("\"std\"").unwrap() + 1 + "std".len();
        let (line, character) = position_of(source, offset);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///std-specifier.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| {
                item.get("label") == Some(&json!("std/collections"))
                    && item.get("kind") == Some(&json!(9))
            })));

        let source = "import * as Std from \"std/collections\";\nStd.";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///std-namespace.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let (line, character) = position_of(source, source.len());
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///std-namespace.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| {
                item.get("label") == Some(&json!("Array")) && item.get("kind") == Some(&json!(7))
            })));

        let source = "import {  } from \"std/unknown\";\n";
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///std-unknown.tsp",
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let offset = source.find('{').unwrap() + 1;
        let (line, character) = position_of(source, offset);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": "file:///std-unknown.tsp"},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(
            completion[0]
                .pointer("/result/items")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(0)
        );
    }

    #[test]
    fn disables_recovered_symbols_after_a_parse_failure() {
        let mut server = Server::new();
        let uri = "file:///stale-recovered.tsp";
        open_document(&mut server, uri, "const value = 1;\nclass Box {}\n");
        let changed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": 2
                },
                "contentChanges": [
                    {"text": "const value = 1;\nclass Box {\n"}
                ]
            }
        }));
        assert!(changed[0]
            .pointer("/params/diagnostics/0/data/phase")
            .is_some_and(|phase| phase == "parse"));

        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 7}
            }
        }));
        assert_eq!(hover[0].get("result"), Some(&Value::Null));

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        assert_eq!(symbols[0].get("result"), Some(&json!([])));

        let prepare = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/prepareRename",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 7}
            }
        }));
        assert_eq!(prepare[0].get("result"), Some(&Value::Null));

        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 7},
                "newName": "renamed"
            }
        }));
        assert_eq!(rename[0].get("result"), Some(&Value::Null));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 7}
            }
        }));
        assert_eq!(definition[0].get("result"), Some(&Value::Null));
    }

    #[test]
    fn resolves_named_default_and_reexported_symbols_across_files() {
        let directory = temporary_directory("tsp-lsp-cross-file");
        let base_path = directory.join("base.tsp");
        let barrel_path = directory.join("barrel.tsp");
        let main_path = directory.join("main.tsp");
        let consumer_path = directory.join("consumer.tsp");
        let base_text = concat!(
            "export const answer = 42;\n",
            "export default function create(): Int { return answer; }\n",
        );
        let barrel_text = concat!(
            "export { answer as renamed } from \"./base\";\n",
            "export { default as make } from \"./base\";\n",
        );
        let main_text = concat!(
            "import { answer } from \"./base\";\n",
            "import make from \"./base\";\n",
            "import { renamed } from \"./barrel\";\n",
            "import * as models from \"./barrel\";\n",
            "const values = [answer, make, renamed, models.renamed];\n",
        );
        let consumer_text = concat!(
            "import { answer as local } from \"./base\";\n",
            "const second = local;\n",
        );
        fs::write(&base_path, base_text).expect("write base");
        fs::write(&barrel_path, barrel_text).expect("write barrel");
        fs::write(&main_path, main_text).expect("write main");
        fs::write(&consumer_path, consumer_text).expect("write consumer");
        let base_uri = path_to_file_uri(&base_path);
        let barrel_uri = path_to_file_uri(&barrel_path);
        let main_uri = path_to_file_uri(&main_path);
        let consumer_uri = path_to_file_uri(&consumer_path);

        let mut server = Server::new();
        for (uri, text) in [
            (base_uri.as_str(), base_text),
            (barrel_uri.as_str(), barrel_text),
            (main_uri.as_str(), main_text),
            (consumer_uri.as_str(), consumer_text),
        ] {
            open_document(&mut server, uri, text);
        }

        for (id, offset, expected_uri, expected_line) in [
            (
                10,
                main_text.rfind("renamed").expect("renamed use"),
                &base_uri,
                0,
            ),
            (
                11,
                main_text.rfind("make").expect("default use"),
                &base_uri,
                1,
            ),
            (
                12,
                main_text.rfind("answer").expect("named use"),
                &base_uri,
                0,
            ),
        ] {
            let (line, character) = position_of(main_text, offset);
            let definition = server.handle_message(json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "textDocument/definition",
                "params": {
                    "textDocument": {"uri": main_uri},
                    "position": {"line": line, "character": character}
                }
            }));
            assert_eq!(
                definition[0].pointer("/result/uri").and_then(Value::as_str),
                Some(expected_uri.as_str())
            );
            assert_eq!(
                definition[0].pointer("/result/range/start/line"),
                Some(&json!(expected_line))
            );
        }

        let (line, character) =
            position_of(main_text, main_text.rfind("answer").expect("answer use"));
        let references = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "textDocument/references",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character},
                "context": {"includeDeclaration": true}
            }
        }));
        let locations = references[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("cross-file references");
        assert_eq!(locations.len(), 12);
        let uris = locations
            .iter()
            .filter_map(|location| location.get("uri").and_then(Value::as_str))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            uris,
            BTreeSet::from([
                base_uri.as_str(),
                barrel_uri.as_str(),
                main_uri.as_str(),
                consumer_uri.as_str(),
            ])
        );

        let (line, character) = position_of(
            main_text,
            main_text.rfind("renamed").expect("namespace member"),
        );
        let references = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "textDocument/references",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character},
                "context": {"includeDeclaration": false}
            }
        }));
        assert_eq!(
            references[0]
                .pointer("/result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(11)
        );

        let (line, character) = position_of(base_text, base_text.find("answer").expect("answer"));
        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": base_uri},
                "position": {"line": line, "character": character},
                "newName": "total"
            }
        }));
        let changes = rename[0]
            .pointer("/result/changes")
            .and_then(Value::as_object)
            .expect("cross-file rename changes");
        assert_eq!(
            changes.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            BTreeSet::from([
                base_uri.as_str(),
                barrel_uri.as_str(),
                main_uri.as_str(),
                consumer_uri.as_str(),
            ])
        );
        for (uri, expected) in [
            (&base_uri, 2),
            (&barrel_uri, 2),
            (&main_uri, 5),
            (&consumer_uri, 3),
        ] {
            let edits = changes
                .get(uri)
                .and_then(Value::as_array)
                .expect("file edits");
            assert_eq!(edits.len(), expected, "{uri}");
            assert!(edits
                .iter()
                .all(|edit| edit.get("newText") == Some(&json!("total"))));
        }

        let (line, character) = position_of(
            consumer_text,
            consumer_text.rfind("local").expect("local use"),
        );
        let alias_rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": consumer_uri},
                "position": {"line": line, "character": character},
                "newName": "renamedLocal"
            }
        }));
        let alias_changes = alias_rename[0]
            .pointer("/result/changes")
            .and_then(Value::as_object)
            .expect("alias rename changes");
        assert_eq!(alias_changes.len(), 1);
        assert_eq!(
            alias_changes
                .get(&consumer_uri)
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );

        let (line, character) = position_of(
            main_text,
            main_text.rfind("make").expect("default alias use"),
        );
        let default_alias_rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character},
                "newName": "createLocal"
            }
        }));
        let default_alias_changes = default_alias_rename[0]
            .pointer("/result/changes")
            .and_then(Value::as_object)
            .expect("default alias changes");
        assert_eq!(default_alias_changes.len(), 1);
        assert_eq!(
            default_alias_changes
                .get(&main_uri)
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn keeps_ambiguous_relative_exports_unresolved() {
        let directory = temporary_directory("tsp-lsp-ambiguous");
        let first_path = directory.join("first.tsp");
        let second_path = directory.join("second.tsp");
        let star_path = directory.join("star.tsp");
        let conflict_path = directory.join("conflict.tsp");
        let resolved_path = directory.join("resolved.tsp");
        let main_path = directory.join("main.tsp");
        fs::write(
            &first_path,
            "export const shared = 1;\nexport default function first(): Int { return shared; }\n",
        )
        .expect("write first");
        fs::write(&second_path, "export const shared = 2;\n").expect("write second");
        fs::write(&star_path, "export * from \"./first\";\n").expect("write star");
        fs::write(
            &conflict_path,
            "export * from \"./first\";\nexport * from \"./second\";\n",
        )
        .expect("write conflict");
        fs::write(
            &resolved_path,
            concat!(
                "export * from \"./first\";\n",
                "export * from \"./second\";\n",
                "export { shared } from \"./first\";\n",
            ),
        )
        .expect("write resolved");
        let main_text = concat!(
            "import starDefault from \"./star\";\n",
            "import { shared as conflictShared } from \"./conflict\";\n",
            "import { shared as resolvedShared } from \"./resolved\";\n",
            "const values = [starDefault, conflictShared, resolvedShared];\n",
        );
        fs::write(&main_path, main_text).expect("write main");
        let main_uri = path_to_file_uri(&main_path);
        let first_uri = path_to_file_uri(&first_path);
        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);

        for (id, name, expected_uri) in [
            (20, "starDefault", None),
            (21, "conflictShared", None),
            (22, "resolvedShared", Some(first_uri.as_str())),
        ] {
            let offset = main_text.find(name).expect("import binding");
            let (line, character) = position_of(main_text, offset);
            let definition = server.handle_message(json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "textDocument/definition",
                "params": {
                    "textDocument": {"uri": main_uri},
                    "position": {"line": line, "character": character}
                }
            }));
            assert_eq!(
                definition[0].pointer("/result/uri").and_then(Value::as_str),
                expected_uri,
                "{name}"
            );
        }

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn completes_and_hovers_std_contexts_in_all_import_forms() {
        let mut server = Server::new();
        let partial_uri = "file:///std-partial.tsp";
        let partial = "import { Value } from \"s\";\n";
        open_document(&mut server, partial_uri, partial);
        let (line, character) = position_of(partial, partial.find("\"s\"").unwrap() + 2);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": partial_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| {
                item.get("label") == Some(&json!("std/collections"))
                    && item.pointer("/textEdit/newText") == Some(&json!("std/collections"))
            })));

        let partial_st_uri = "file:///std-partial-st.tsp";
        let partial_st = "import { Value } from \"st\";\n";
        open_document(&mut server, partial_st_uri, partial_st);
        let (line, character) = position_of(partial_st, partial_st.find("\"st\"").unwrap() + 3);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": partial_st_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("label") == Some(&json!("std")))));

        let side_effect_uri = "file:///std-side-effect.tsp";
        let side_effect = "import \"std/collections\";\n";
        open_document(&mut server, side_effect_uri, side_effect);
        let specifier_start = side_effect.find("\"std/collections\"").unwrap() + 1;
        let (line, character) = position_of(side_effect, specifier_start + 2);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": side_effect_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.starts_with("```tsp\nmodule \"std/collections\"\n```")));
        let (line, character) = position_of(side_effect, specifier_start + "std/c".len());
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 33,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": side_effect_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("label") == Some(&json!("std/collections")))));

        let dynamic_uri = "file:///std-dynamic.tsp";
        let dynamic = "const loaded = import(\"std/ast\");\n";
        open_document(&mut server, dynamic_uri, dynamic);
        let dynamic_start = dynamic.find("\"std/ast\"").unwrap() + 1;
        let (line, character) = position_of(dynamic, dynamic_start + 2);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 34,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": dynamic_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.starts_with("```tsp\nmodule \"std/ast\"\n```")));
        let (line, character) = position_of(dynamic, dynamic_start + "std/a".len());
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 35,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": dynamic_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("label") == Some(&json!("std/async")))));

        let export_uri = "file:///std-export-context.tsp";
        let export_source = "export { } from \"std/async\";\n";
        open_document(&mut server, export_uri, export_source);
        let (line, character) = position_of(export_source, export_source.find('{').unwrap() + 1);
        let completion = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 36,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": export_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(completion[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("label") == Some(&json!("Promise")))));
        let export_start = export_source.find("\"std/async\"").unwrap() + 1;
        let (line, character) = position_of(export_source, export_start + 2);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 37,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": export_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.starts_with("```tsp\nmodule \"std/async\"\n```")));
    }

    #[test]
    fn rejects_rename_conflicts_with_members_locals_and_exports() {
        let directory = temporary_directory("tsp-lsp-rename-conflicts");
        let base_path = directory.join("base.tsp");
        let main_path = directory.join("main.tsp");
        let base_text = concat!(
            "export const answer = 42;\n",
            "export const amount = 1;\n",
            "export class User {\n",
            "  name: String;\n",
            "  age: Int;\n",
            "}\n",
            "function read(user: User): String {\n",
            "  return user.name;\n",
            "}\n",
            "const secret = 1;\n",
            "export { secret as publicSecret };\n",
        );
        let main_text = concat!(
            "import * as models from \"./base\";\n",
            "import { User } from \"./base\";\n",
            "const user = new User();\n",
            "const value = models.answer;\n",
            "function compute(limit: Int) {\n",
            "  const total = 1;\n",
            "}\n",
        );
        fs::write(&base_path, base_text).expect("write base");
        fs::write(&main_path, main_text).expect("write main");
        let base_uri = path_to_file_uri(&base_path);
        let main_uri = path_to_file_uri(&main_path);

        let mut server = Server::new();
        open_document(&mut server, &base_uri, base_text);
        open_document(&mut server, &main_uri, main_text);

        let requests = [
            (
                2,
                main_uri.as_str(),
                main_text,
                main_text.find("models.answer").unwrap() + "models.".len(),
                "amount",
            ),
            (
                3,
                base_uri.as_str(),
                base_text,
                base_text.find("user.name").unwrap() + "user.".len(),
                "age",
            ),
            (
                4,
                main_uri.as_str(),
                main_text,
                main_text.find("limit").unwrap(),
                "total",
            ),
            (
                5,
                base_uri.as_str(),
                base_text,
                base_text.find("publicSecret").unwrap(),
                "amount",
            ),
        ];

        for (id, uri, text, offset, new_name) in requests {
            let (line, character) = position_of(text, offset);
            let response = server.handle_message(json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "textDocument/rename",
                "params": {
                    "textDocument": {"uri": uri},
                    "position": {"line": line, "character": character},
                    "newName": new_name
                }
            }));
            assert_eq!(
                response[0].pointer("/error/code"),
                Some(&json!(-32602)),
                "rename {id} should fail"
            );
            assert!(
                response[0]
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains("conflicts")),
                "rename {id} should report a conflict"
            );
        }

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn completes_inferred_alias_inherited_and_this_members() {
        let source = concat!(
            "class Base {\n",
            "  inherited: Int = 0;\n",
            "  private baseSecret: Int = 1;\n",
            "  protected baseGuarded: Int = 2;\n",
            "  static baseStatic: Int = 3;\n",
            "  static baseHidden(): void {}\n",
            "  protected static baseGuardedStatic: Int = 4;\n",
            "  private static basePrivate(): void {}\n",
            "}\n",
            "class Derived extends Base {\n",
            "  own: String = \"\";\n",
            "  private secret: Int = 5;\n",
            "  protected guarded: Int = 6;\n",
            "  static ownStatic: Int = 7;\n",
            "  private static hidden(): void {}\n",
            "  static make(): Derived { return new Derived() }\n",
            "  read(): Int {\n",
            "    return this.__complete;\n",
            "  }\n",
            "  write(): Int {\n",
            "    return super.__complete;\n",
            "  }\n",
            "  static readStatic(): Int {\n",
            "    return this.__complete;\n",
            "  }\n",
            "  static readSuper(): Int {\n",
            "    return super.__complete;\n",
            "  }\n",
            "}\n",
            "const inferred = new Derived();\n",
            "const direct: Derived = inferred;\n",
            "type Alias = Derived;\n",
            "const aliased: Alias = inferred;\n",
            "const ownValue = inferred.own;\n",
            "inferred.__complete;\n",
            "direct.__complete;\n",
            "aliased.__complete;\n",
            "Derived.__complete;\n",
        );
        let uri = "file:///member-intelligence.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let labels = completion_labels_at(
            &mut server,
            uri,
            source,
            nth_offset(source, "this.__complete", 0) + "this.".len(),
            1,
        );
        assert_members(
            &labels,
            &["own", "secret", "inherited", "guarded", "baseGuarded"],
        );
        assert_missing_members(
            &labels,
            &["baseSecret", "baseStatic", "ownStatic", "hidden"],
        );

        let labels = completion_labels_at(
            &mut server,
            uri,
            source,
            nth_offset(source, "super.__complete", 0) + "super.".len(),
            1,
        );
        assert_members(&labels, &["inherited", "baseGuarded"]);
        assert_missing_members(&labels, &["own", "baseSecret", "baseStatic", "baseHidden"]);

        let labels = completion_labels_at(
            &mut server,
            uri,
            source,
            nth_offset(source, "this.__complete", 1) + "this.".len(),
            1,
        );
        assert_members(
            &labels,
            &["ownStatic", "hidden", "baseStatic", "baseHidden"],
        );
        assert_missing_members(&labels, &["own", "secret", "baseSecret", "basePrivate"]);

        let labels = completion_labels_at(
            &mut server,
            uri,
            source,
            nth_offset(source, "super.__complete", 1) + "super.".len(),
            1,
        );
        assert_members(&labels, &["baseStatic", "baseGuardedStatic"]);
        assert_missing_members(&labels, &["ownStatic", "hidden", "basePrivate"]);

        for receiver in ["inferred.", "direct.", "aliased."] {
            let offset = source.find(&format!("{receiver}__complete")).unwrap() + receiver.len();
            let labels = completion_labels_at(&mut server, uri, source, offset, 1);
            assert_members(&labels, &["own", "inherited"]);
            assert_missing_members(
                &labels,
                &[
                    "secret",
                    "guarded",
                    "baseSecret",
                    "baseGuarded",
                    "ownStatic",
                    "baseStatic",
                    "hidden",
                ],
            );
        }

        let offset = source.rfind("Derived.").unwrap() + "Derived.".len();
        let labels = completion_labels_at(&mut server, uri, source, offset, 1);
        assert_members(&labels, &["make", "ownStatic", "baseStatic", "baseHidden"]);
        assert_missing_members(
            &labels,
            &[
                "own",
                "inherited",
                "secret",
                "hidden",
                "basePrivate",
                "baseGuardedStatic",
            ],
        );

        let own_offset = source.find("inferred.own").unwrap() + "inferred.".len();
        let (line, character) = position_of(source, own_offset);
        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        let expected_line = source[..source.find("own: String").unwrap()]
            .matches('\n')
            .count();
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(expected_line))
        );
    }

    #[test]
    fn completes_and_defines_imported_class_members() {
        let directory = temporary_directory("tsp-lsp-imported-members");
        let base_path = directory.join("base.tsp");
        let main_path = directory.join("main.tsp");
        let base_text = concat!(
            "export class Imported {\n",
            "  field: Int = 1;\n",
            "  method(): Int { return this.field; }\n",
            "  private hidden: Int = 2;\n",
            "}\n",
        );
        let main_text = concat!(
            "import { Imported } from \"./base\";\n",
            "const imported = new Imported();\n",
            "const value = imported.field;\n",
            "const extra = imported.__complete;\n",
        );
        fs::write(&base_path, base_text).expect("write base");
        fs::write(&main_path, main_text).expect("write main");
        let base_uri = path_to_file_uri(&base_path);
        let main_uri = path_to_file_uri(&main_path);

        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);
        let offset = main_text.rfind("imported.").unwrap() + "imported.".len();
        let labels = completion_labels_at(&mut server, &main_uri, main_text, offset, 1);
        assert_members(&labels, &["field", "method"]);
        assert_missing_members(&labels, &["hidden"]);

        let field_offset = main_text.find("imported.field").unwrap() + "imported.".len();
        let (line, character) = position_of(main_text, field_offset);
        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/uri").and_then(Value::as_str),
            Some(base_uri.as_str())
        );
        let expected_line = base_text[..base_text.find("field").unwrap()]
            .matches('\n')
            .count();
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(expected_line))
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn resolves_named_imported_namespace_members() {
        let directory = temporary_directory("tsp-lsp-named-namespace");
        let dependency_path = directory.join("dep.tsp");
        let main_path = directory.join("main.tsp");
        let dependency_text = concat!(
            "export namespace Models {\n",
            "  export function make(): User {\n",
            "    return new User();\n",
            "  }\n",
            "  export interface User {\n",
            "    name: String;\n",
            "  }\n",
            "  function hidden(): void {}\n",
            "}\n",
        );
        let main_text = concat!(
            "import { Models } from \"./dep\";\n",
            "const user = Models.make();\n",
            "type Name = Models.User;\n",
        );
        fs::write(&dependency_path, dependency_text).expect("write dependency");
        fs::write(&main_path, main_text).expect("write main");
        let dependency_uri = path_to_file_uri(&dependency_path);
        let main_uri = path_to_file_uri(&main_path);

        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);
        let make_offset = main_text.find("Models.make").unwrap() + "Models.".len();
        let (line, character) = position_of(main_text, make_offset);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("function `make`")));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/uri").and_then(Value::as_str),
            Some(dependency_uri.as_str())
        );
        let expected_line = dependency_text[..dependency_text.find("make").unwrap()]
            .matches('\n')
            .count();
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(expected_line))
        );

        let incomplete_text = format!("{main_text}Models.");
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": main_uri, "version": 2},
                "contentChanges": [{"text": incomplete_text}]
            }
        }));
        let labels = completion_labels_at(
            &mut server,
            &main_uri,
            &incomplete_text,
            incomplete_text.len(),
            4,
        );
        assert_members(&labels, &["make", "User"]);
        assert_missing_members(&labels, &["hidden"]);

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn resolves_module_namespace_members_through_the_same_receiver_path() {
        let directory = temporary_directory("tsp-lsp-module-namespace");
        let dependency_path = directory.join("dep.tsp");
        let main_path = directory.join("main.tsp");
        let dependency_text = concat!(
            "export namespace Models {\n",
            "  export function make(): User {\n",
            "    return new User();\n",
            "  }\n",
            "  export interface User {\n",
            "    name: String;\n",
            "  }\n",
            "}\n",
            "export function direct(): Int { return 1 }\n",
        );
        let main_text = concat!(
            "import * as dep from \"./dep\";\n",
            "const nested = dep.Models.make();\n",
            "const direct = dep.direct();\n",
            "const complete = dep.Models.__complete;\n",
        );
        fs::write(&dependency_path, dependency_text).expect("write dependency");
        fs::write(&main_path, main_text).expect("write main");
        let dependency_uri = path_to_file_uri(&dependency_path);
        let main_uri = path_to_file_uri(&main_path);

        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);
        let completion_offset =
            main_text.find("dep.Models.__complete").unwrap() + "dep.Models.".len();
        let labels = completion_labels_at(&mut server, &main_uri, main_text, completion_offset, 1);
        assert_members(&labels, &["make", "User"]);

        let make_offset = main_text.find("dep.Models.make").unwrap() + "dep.Models.".len();
        let (line, character) = position_of(main_text, make_offset);
        let hover = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(hover[0]
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("function `make`")));

        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(
            definition[0].pointer("/result/uri").and_then(Value::as_str),
            Some(dependency_uri.as_str())
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn selects_overloads_by_argument_type() {
        let numeric = concat!(
            "function pick(value: String): String { return value }\n",
            "function pick(value: Int): Int { return value }\n",
            "pick(1",
        );
        let mut numeric_server = Server::new();
        let numeric_uri = "file:///overload-number.tsp";
        open_document(&mut numeric_server, numeric_uri, numeric);
        let (line, character) = position_of(numeric, numeric.len());
        let help = numeric_server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "textDocument/signatureHelp",
            "params": {
                "textDocument": {"uri": numeric_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(
            help[0]
                .pointer("/result/signatures")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        assert_eq!(help[0].pointer("/result/activeSignature"), Some(&json!(1)));

        let string = concat!(
            "function pick(value: String): String { return value }\n",
            "function pick(value: Int): Int { return value }\n",
            "pick(\"x\"",
        );
        let mut string_server = Server::new();
        let string_uri = "file:///overload-string.tsp";
        open_document(&mut string_server, string_uri, string);
        let (line, character) = position_of(string, string.len());
        let help = string_server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "textDocument/signatureHelp",
            "params": {
                "textDocument": {"uri": string_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert_eq!(help[0].pointer("/result/activeSignature"), Some(&json!(0)));
    }

    #[test]
    fn serves_annotation_constructor_signature_help() {
        let source = concat!(
            "annotation Route {\n",
            "  constructor(public path: String, public method: String = \"GET\", ...tags: String[]) {}\n",
            "}\n",
            "@Route(\"x\")\n",
            "class First {}\n",
            "@Route(\"x\", \"POST\")\n",
            "class Second {}\n",
        );
        let uri = "file:///annotation-signature.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        for (id, marker, active_parameter) in [(45, "@Route(", 0), (46, "@Route(\"x\", ", 1)] {
            let offset = source.find(marker).expect("annotation use") + marker.len();
            let help = language_request_at(
                &mut server,
                id,
                "textDocument/signatureHelp",
                uri,
                source,
                offset,
            );
            assert_eq!(
                help.pointer("/result/signatures/0/label")
                    .and_then(Value::as_str),
                Some(
                    "@Route(public path: String, public method: String = \"GET\", ...tags: String[])"
                )
            );
            assert_eq!(
                help.pointer("/result/activeParameter"),
                Some(&json!(active_parameter))
            );
        }
    }

    #[test]
    fn hovers_every_function_overload_at_declarations_and_calls() {
        let source = concat!(
            "function convert(value: String): Int { return 1 }\n",
            "function convert(value: Int): String { return String(value) }\n",
            "const result = convert(\"one\")\n",
        );
        let uri = "file:///overload-hover.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        for (id, offset) in [
            (43, source.find("convert").expect("declaration")),
            (44, source.rfind("convert").expect("call")),
        ] {
            let hover =
                language_request_at(&mut server, id, "textDocument/hover", uri, source, offset);
            let value = hover
                .pointer("/result/contents/value")
                .and_then(Value::as_str)
                .expect("overload hover");
            assert!(
                value.contains("function convert(value: String): Int"),
                "{value}"
            );
            assert!(
                value.contains("function convert(value: Int): String"),
                "{value}"
            );
        }
    }

    #[test]
    fn resolves_chained_signature_receivers_and_bare_trailing_closures() {
        let chained = concat!(
            "class User { greet(name: String): void {} }\n",
            "class Service { user: User = new User(); }\n",
            "const service: Service = new Service();\n",
            "service.user.greet(",
        );
        let mut chained_server = Server::new();
        let chained_uri = "file:///signature-chain.tsp";
        open_document(&mut chained_server, chained_uri, chained);
        let (line, character) = position_of(chained, chained.len());
        let help = chained_server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "textDocument/signatureHelp",
            "params": {
                "textDocument": {"uri": chained_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(help[0]
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str)
            .is_some_and(|label| label.contains("greet(name: String")));

        let trailing = concat!(
            "function execute(callback: () => void): void {}\n",
            "execute {\n",
            "}\n",
        );
        let mut trailing_server = Server::new();
        let trailing_uri = "file:///signature-trailing.tsp";
        open_document(&mut trailing_server, trailing_uri, trailing);
        let offset = trailing.find("execute {").unwrap() + "execute {".len();
        let (line, character) = position_of(trailing, offset);
        let help = trailing_server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 43,
            "method": "textDocument/signatureHelp",
            "params": {
                "textDocument": {"uri": trailing_uri},
                "position": {"line": line, "character": character}
            }
        }));
        assert!(help[0]
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str)
            .is_some_and(|label| label.contains("execute(callback:")));
        assert_eq!(help[0].pointer("/result/activeParameter"), Some(&json!(0)));
    }

    #[test]
    fn highlights_namespace_import_members_in_the_current_document() {
        let directory = temporary_directory("tsp-lsp-namespace-highlights");
        let base_path = directory.join("base.tsp");
        let main_path = directory.join("main.tsp");
        let base_text = "export const answer = 42;\n";
        let main_text = concat!(
            "import * as models from \"./base\";\n",
            "import { answer as named } from \"./base\";\n",
            "const first = models.answer;\n",
            "const second = models.answer;\n",
            "const third = named;\n",
        );
        fs::write(&base_path, base_text).expect("write base");
        fs::write(&main_path, main_text).expect("write main");
        let main_uri = path_to_file_uri(&main_path);

        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);
        let member_offset = main_text.find("models.answer").unwrap() + "models.".len();
        let (line, character) = position_of(main_text, member_offset);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 50,
            "method": "textDocument/documentHighlight",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": line, "character": character}
            }
        }));
        let highlights = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("highlights");
        assert_eq!(highlights.len(), 5);
        for (needle, occurrence, kind) in [
            ("answer", 0, 2),
            ("named", 0, 3),
            ("answer", 1, 2),
            ("answer", 2, 2),
            ("named", 1, 2),
        ] {
            let offset = nth_offset(main_text, needle, occurrence);
            let (line, character) = position_of(main_text, offset);
            assert!(
                highlights.iter().any(|highlight| {
                    highlight.pointer("/range/start/line") == Some(&json!(line))
                        && highlight.pointer("/range/start/character") == Some(&json!(character))
                        && highlight.pointer("/kind") == Some(&json!(kind))
                }),
                "missing kind {kind} highlight for {needle} #{occurrence}: {highlights:?}"
            );
        }

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn completes_and_renames_members_of_generic_intersections() {
        let source = concat!(
            "interface Named {\n",
            "  name: String;\n",
            "}\n",
            "interface Aged {\n",
            "  age: Int;\n",
            "}\n",
            "@Transparent\n",
            "interface Both<A, B> extends A, B {}\n",
            "function inspect(both: Named & Aged, generic: Both<Named, Aged>): String {\n",
            "  both.__complete\n",
            "  generic.__complete\n",
            "  return both.name;\n",
            "}\n",
        );
        let uri = "file:///generic-members.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        for receiver in ["both.", "generic."] {
            let offset = source.find(&format!("{receiver}__complete")).unwrap() + receiver.len();
            let labels = completion_labels_at(&mut server, uri, source, offset, 1);
            assert_members(&labels, &["name", "age"]);
        }

        let target = source.find("both.name").unwrap() + "both.".len();
        let (line, character) = position_of(source, target);
        let definition = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 60,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        let expected_line = source[..source.find("name: String").unwrap()]
            .matches('\n')
            .count();
        assert_eq!(
            definition[0].pointer("/result/range/start/line"),
            Some(&json!(expected_line))
        );

        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 61,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "newName": "fullName"
            }
        }));
        let edits = rename[0]
            .pointer("/result/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .expect("rename edits");
        assert_eq!(edits.len(), 2);
    }

    #[test]
    fn serves_inferred_type_inlay_hints_and_filters_ranges() {
        let source = concat!(
            "const count = 1; const emoji = \"😀\"; let after = count;\n",
            "let explicit: Int = 1;\n",
        );
        let uri = "file:///inlay-hints.tsp";
        let mut server = Server::new();
        let initialize = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }));
        assert_eq!(
            initialize[0].pointer("/result/capabilities/inlayHintProvider"),
            Some(&json!(true))
        );
        open_document(&mut server, uri, source);

        let (end_line, end_character) = position_of(source, source.len());
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": end_line, "character": end_character}
                }
            }
        }));
        let hints = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("inlay hints");
        let labels = hints
            .iter()
            .filter_map(|hint| hint.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(labels, [": Int", ": String", ": Int"]);
        assert!(hints.iter().all(|hint| hint.get("kind") == Some(&json!(1))));

        for (hint, needle) in hints.iter().zip(["count", "emoji", "after"]) {
            let (line, character) = position_of(
                source,
                source.find(needle).expect("declaration") + needle.len(),
            );
            assert_eq!(
                hint.get("position"),
                Some(&json!({"line": line, "character": character})),
                "unexpected hint position for {needle}"
            );
        }
        assert!(hints
            .iter()
            .all(|hint| hint.pointer("/position/line") != Some(&json!(1))));

        let (explicit_line, _) = position_of(
            source,
            source.find("let explicit").expect("explicit declaration"),
        );
        let filtered = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": explicit_line, "character": 0},
                    "end": {"line": end_line, "character": end_character}
                }
            }
        }));
        assert_eq!(
            filtered[0].pointer("/result"),
            Some(&json!([])),
            "explicitly annotated declarations must not be hinted"
        );
    }

    #[test]
    fn serves_parameter_name_inlay_hints_for_calls() {
        let source = concat!(
            "function format(value: Int, prefix?: String, ...rest: Boolean[]): String { return \"\" }\n",
            "format(1, \"x\", true, false)\n",
            "class Box {\n",
            "  constructor(value: Int = 1, label?: String) {}\n",
            "  render(value: Int, suffix?: String) {}\n",
            "}\n",
            "new Box(1, \"x\")\n",
            "const box: Box = new Box()\n",
            "box.render(1, \"x\")\n",
            "function execute(callback: () => void): void { callback() }\n",
            "execute(() => {})\n",
            "function pair(first: Int, second: Int): void {}\n",
            "const values: Int[] = [1, 2]\n",
            "pair(...values)\n",
        );
        let uri = "file:///parameter-inlay-hints.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                }
            }
        }));
        let hints = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("inlay hints");
        let labels = hints
            .iter()
            .filter_map(|hint| hint.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "value:",
                "prefix:",
                "rest:",
                "rest:",
                "value:",
                "label:",
                "value:",
                "suffix:",
                "callback:"
            ],
            "{hints:?}"
        );
        assert!(hints
            .iter()
            .filter(|hint| hint.get("kind") == Some(&json!(2)))
            .all(|hint| hint.get("paddingRight") == Some(&json!(true))));

        let positions = [
            source.find("format(1").unwrap() + "format(".len(),
            nth_offset(source, "\"x\"", 0),
            source.find("true").unwrap(),
            source.find("false").unwrap(),
            source.find("new Box(1").unwrap() + "new Box(".len(),
            nth_offset(source, "\"x\"", 1),
            source.find("render(1").unwrap() + "render(".len(),
            nth_offset(source, "\"x\"", 2),
            source.rfind("() =>").unwrap(),
        ];
        for (hint, argument_offset) in hints.iter().zip(positions) {
            assert_eq!(
                hint.get("position"),
                Some(&position_json(source, argument_offset)),
                "unexpected argument position for {argument_offset}"
            );
        }

        let (format_line, _) = position_of(source, source.find("format(1").unwrap());
        let filtered = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": format_line, "character": 0},
                    "end": {"line": format_line + 1, "character": 0}
                }
            }
        }));
        let filtered_labels = filtered[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("filtered inlay hints")
            .iter()
            .filter_map(|hint| hint.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(filtered_labels, ["value:", "prefix:", "rest:", "rest:"]);
    }

    #[test]
    fn serves_empty_inlay_hints_for_invalid_missing_and_closed_documents() {
        let source = "const count = 1;\n";
        let invalid_source = "const broken = ;\n";
        let uri = "file:///inlay-hints-valid.tsp";
        let invalid_uri = "file:///inlay-hints-invalid.tsp";
        let missing_uri = "file:///inlay-hints-missing.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        open_document(&mut server, invalid_uri, invalid_source);

        let invalid = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": invalid_uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 1, "character": 0}
                }
            }
        }));
        assert_eq!(invalid[0].pointer("/result"), Some(&json!([])));

        let missing = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": missing_uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 0, "character": 0}
                }
            }
        }));
        assert_eq!(missing[0].pointer("/result"), Some(&json!([])));

        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let closed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 1, "character": 0}
                }
            }
        }));
        assert_eq!(closed[0].pointer("/result"), Some(&json!([])));
    }

    #[test]
    fn serves_quote_syntax_and_interpolations() {
        let source = concat!(
            "class PlainOnly {}\n",
            "class Interpolated {}\n",
            "const members = []\n",
            "const plain: TypeNode = quote { PlainOnly }\n",
            "const node: ClassDeclaration = quote { class ${Interpolated} { ${...members} } }\n",
        );
        let uri = "file:///quote-navigation.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let plain_offset = nth_offset(source, "PlainOnly", 1);
        let hover = language_request_at(
            &mut server,
            70,
            "textDocument/hover",
            uri,
            source,
            plain_offset,
        );
        assert!(hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("PlainOnly")));
        let definition = language_request_at(
            &mut server,
            71,
            "textDocument/definition",
            uri,
            source,
            plain_offset,
        );
        assert!(definition.pointer("/result/uri").is_some());
        let references = language_request_at(
            &mut server,
            72,
            "textDocument/references",
            uri,
            source,
            plain_offset,
        );
        assert_eq!(
            references
                .pointer("/result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        let highlight = language_request_at(
            &mut server,
            73,
            "textDocument/documentHighlight",
            uri,
            source,
            plain_offset,
        );
        assert_eq!(
            highlight
                .pointer("/result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        let prepare_rename = language_request_at(
            &mut server,
            74,
            "textDocument/prepareRename",
            uri,
            source,
            plain_offset,
        );
        assert!(prepare_rename.pointer("/result/placeholder").is_some());
        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 75,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": uri},
                "position": position_json(source, plain_offset),
                "newName": "Renamed"
            }
        }));
        assert!(rename[0].pointer("/result/changes").is_some());
        let completions = completion_labels_at(
            &mut server,
            uri,
            source,
            plain_offset + "PlainOnly".len(),
            76,
        );
        assert!(
            completions.is_empty() || completions.contains(&"PlainOnly".to_owned()),
            "{completions:?}"
        );

        let tokens = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let token_texts = semantic_token_texts(&tokens, 77, source);
        assert_eq!(
            token_texts
                .iter()
                .filter(|text| *text == "PlainOnly")
                .count(),
            2,
            "{token_texts:?}"
        );
        assert_eq!(
            token_texts
                .iter()
                .filter(|text| *text == "Interpolated")
                .count(),
            2,
            "{token_texts:?}"
        );
        assert_eq!(
            token_texts.iter().filter(|text| *text == "members").count(),
            2,
            "{token_texts:?}"
        );

        let interpolated_offset = nth_offset(source, "Interpolated", 1);
        let hover = language_request_at(
            &mut server,
            78,
            "textDocument/hover",
            uri,
            source,
            interpolated_offset,
        );
        assert!(hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("Interpolated")));
        let definition = language_request_at(
            &mut server,
            79,
            "textDocument/definition",
            uri,
            source,
            interpolated_offset,
        );
        assert_eq!(
            definition.pointer("/result/range/start/line"),
            Some(&json!(1))
        );
        let references = language_request_at(
            &mut server,
            80,
            "textDocument/references",
            uri,
            source,
            interpolated_offset,
        );
        assert_eq!(
            references
                .pointer("/result")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        let rename = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 81,
            "method": "textDocument/rename",
            "params": {
                "textDocument": {"uri": uri},
                "position": position_json(source, interpolated_offset),
                "newName": "Renamed"
            }
        }));
        assert_eq!(
            rename[0]
                .pointer("/result/changes")
                .and_then(|changes| changes.get(uri))
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );

        let spread_offset = nth_offset(source, "members", 1);
        let definition = language_request_at(
            &mut server,
            82,
            "textDocument/definition",
            uri,
            source,
            spread_offset,
        );
        assert_eq!(
            definition.pointer("/result/range/start/line"),
            Some(&json!(2))
        );
    }

    #[test]
    fn serves_lsp_features_inside_quote_bodies() {
        let source = concat!(
            "class User { name: String = \"\" }\n",
            "function helper(): void {}\n",
            "macro Test(): ExportDeclaration {\n",
            "  return quote {\n",
            "    class User { age: Int = 0 }\n",
            "    function helper(x: String): void {}\n",
            "    function test(text: String) {\n",
            "      const u: User = new User()\n",
            "      helper(text)\n",
            "      u.age\n",
            "    }\n",
            "  }\n",
            "}\n",
        );
        let uri = "file:///quote-lsp.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let helper_call = source.find("helper(text)").unwrap();
        let text_offset = helper_call + "helper(".len();
        let hover = language_request_at(
            &mut server,
            201,
            "textDocument/hover",
            uri,
            source,
            text_offset,
        );
        assert!(
            hover
                .pointer("/result/contents/value")
                .and_then(Value::as_str)
                .is_some_and(|value| value.contains("text") && value.contains("parameter")),
            "{hover:?}"
        );

        let quoted_user = source.find("new User()").unwrap() + "new ".len();
        let definition = language_request_at(
            &mut server,
            202,
            "textDocument/definition",
            uri,
            source,
            quoted_user,
        );
        assert_eq!(
            definition.pointer("/result/range/start/line"),
            Some(&json!(4)),
            "{definition:?}"
        );

        let completion_offset = source.find("u.age").unwrap() + "u.ag".len();
        let labels = completion_labels_at(&mut server, uri, source, completion_offset, 203);
        assert!(labels.iter().any(|label| label == "age"), "{labels:?}");
        assert!(!labels.iter().any(|label| label == "name"), "{labels:?}");

        let signature = language_request_at(
            &mut server,
            204,
            "textDocument/signatureHelp",
            uri,
            source,
            text_offset,
        );
        assert!(
            signature
                .pointer("/result/signatures/0/label")
                .and_then(Value::as_str)
                .is_some_and(|label| label.contains("x: String")),
            "{signature:?}"
        );

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 205,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let names = symbols[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document symbols")
            .iter()
            .filter_map(|symbol| symbol.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert!(names.contains(&"Test"), "{names:?}");
        assert!(!names.contains(&"test"), "{names:?}");
        assert!(!names.contains(&"age"), "{names:?}");
    }

    #[test]
    fn reports_annotations_and_macros_with_distinct_symbol_identities() {
        let source = concat!(
            "import { Architecture, Evaluation, Inherited, Platform, Repeatable, Retention, Target } from \"std\"\n",
            "annotation Marker { constructor() {} }\n",
            "macro Rewrite(declaration: ClassDeclaration): ClassDeclaration {\n",
            "  return declaration\n",
            "}\n",
            "@Marker\n",
            "@Rewrite\n",
            "class Decorated {}\n",
            "@__tsp_completion\n",
            "class Pending {}\n",
        );
        let uri = "file:///annotation-macro.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 83,
            "method": "textDocument/documentSymbol",
            "params": {
                "textDocument": {"uri": uri}
            }
        }));
        let symbols = symbols[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document symbols");
        assert!(symbols
            .iter()
            .any(|symbol| symbol.get("name") == Some(&json!("Marker"))
                && symbol.get("kind") == Some(&json!(27))));
        assert!(symbols
            .iter()
            .any(|symbol| symbol.get("name") == Some(&json!("Rewrite"))
                && symbol.get("kind") == Some(&json!(28))));

        let marker_hover = language_request_at(
            &mut server,
            84,
            "textDocument/hover",
            uri,
            source,
            source.find("@Marker").unwrap(),
        );
        assert_eq!(marker_hover.pointer("/result"), Some(&Value::Null));
        let rewrite_hover = language_request_at(
            &mut server,
            85,
            "textDocument/hover",
            uri,
            source,
            source.find("@Rewrite").unwrap() + 1,
        );
        assert!(
            rewrite_hover.pointer("/result/contents").is_some(),
            "{rewrite_hover}"
        );

        let completion = completion_labels_at(
            &mut server,
            uri,
            source,
            source.find("@__tsp_completion").unwrap() + 1,
            86,
        );
        for expected in [
            "Marker",
            "Rewrite",
            "Target",
            "Retention",
            "Repeatable",
            "Inherited",
            "Evaluation",
            "Platform",
            "Architecture",
        ] {
            assert!(
                completion.iter().any(|label| label == expected),
                "missing `@{expected}` completion in {completion:?}"
            );
        }
        assert!(!completion.iter().any(|label| label == "Decorated"));

        for (id, query, name, kind) in
            [(87, "Marker", "Marker", 27), (88, "Rewrite", "Rewrite", 28)]
        {
            let response = server.handle_message(json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "workspace/symbol",
                "params": {"query": query}
            }));
            assert!(response[0]
                .pointer("/result")
                .and_then(Value::as_array)
                .is_some_and(|symbols| symbols.iter().any(|symbol| {
                    symbol.get("name") == Some(&json!(name))
                        && symbol.get("kind") == Some(&json!(kind))
                })));
        }
    }

    #[test]
    fn serves_macro_context_members_hover_and_signature_help() {
        let source = concat!(
            "import { useMacroContext } from \"std/ast\"\n",
            "macro M(declaration: TypeNode, diagnostic: Diagnostic): TypeNode {\n",
            "  const context = useMacroContext()\n",
            "  const checker = context.getTypeChecker()\n",
            "  const sourceFile = context.getSourceFile()\n",
            "  context.report(diagnostic)\n",
            "  return declaration\n",
            "}\n",
        );
        let uri = "file:///macro-context.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let member_offset = source.find("context.getTypeChecker").unwrap() + "context.".len();
        let labels = completion_labels_at(&mut server, uri, source, member_offset, 90);
        for expected in ["getTypeChecker", "getSourceFile", "report"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing MacroContext member `{expected}` in {labels:?}"
            );
        }

        let report_hover = language_request_at(
            &mut server,
            91,
            "textDocument/hover",
            uri,
            source,
            source.find("context.report").unwrap() + "context.".len(),
        );
        assert!(report_hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.contains("```tsp\nreport(diagnostic: Diagnostic): void\n```")
                    && value
                        .contains("Reports a diagnostic through the compiler diagnostics channel.")
                    && !value.contains("Return type:")
            }));

        let checker_hover = language_request_at(
            &mut server,
            92,
            "textDocument/hover",
            uri,
            source,
            source.find("context.getTypeChecker").unwrap() + "context.".len(),
        );
        assert!(checker_hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.contains("```tsp\ngetTypeChecker(): TypeChecker\n```")
                    && value.contains("Returns the semantic type checker for read-only queries.")
                    && !value.contains("Return type:")
            }));

        for (id, marker, expected) in [
            (
                93,
                "useMacroContext(",
                "function useMacroContext(): MacroContext",
            ),
            (
                94,
                "context.report(",
                "MacroContext.report(diagnostic: Diagnostic): void",
            ),
            (
                95,
                "context.getTypeChecker(",
                "MacroContext.getTypeChecker(): TypeChecker",
            ),
            (
                96,
                "context.getSourceFile(",
                "MacroContext.getSourceFile(): SourceFile",
            ),
        ] {
            let offset = source.find(marker).unwrap() + marker.len();
            let help = language_request_at(
                &mut server,
                id,
                "textDocument/signatureHelp",
                uri,
                source,
                offset,
            );
            assert_eq!(
                help.pointer("/result/signatures/0/label")
                    .and_then(Value::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn serves_cross_file_signatures_from_unopened_disk_dependencies() {
        let directory = temporary_directory("tsp-lsp-cross-file-signatures");
        let base_path = directory.join("base.tsp");
        let main_path = directory.join("main.tsp");
        let base_text = concat!(
            "export function greet(name: String, times?: Int): void { return }\n",
            "export function pick(value: String): String { return value }\n",
            "export function pick(value: Int): Int { return value }\n",
            "export class User {\n",
            "  constructor(name: String, age?: Int) {}\n",
            "}\n",
        );
        let main_text = concat!(
            "import { greet, pick, User } from \"./base\"\n",
            "const emoji = \"😀\"\n",
            "greet(\"😀\", 1)\n",
            "pick(1)\n",
            "new User(\"a\", 1)\n",
        );
        fs::write(&base_path, base_text).expect("write base");
        fs::write(&main_path, main_text).expect("write main");
        let main_uri = path_to_file_uri(&main_path);
        let mut server = Server::new();
        open_document(&mut server, &main_uri, main_text);

        let greet_offset = main_text.find("greet(\"😀\",").unwrap() + "greet(\"😀\",".len();
        let greet = language_request_at(
            &mut server,
            94,
            "textDocument/signatureHelp",
            &main_uri,
            main_text,
            greet_offset,
        );
        assert_eq!(
            greet
                .pointer("/result/signatures/0/label")
                .and_then(Value::as_str),
            Some("function greet(name: String, times?: Int): void")
        );
        assert_eq!(greet.pointer("/result/activeParameter"), Some(&json!(1)));

        let pick_offset = main_text.find("pick(1)").unwrap() + "pick(1".len();
        let pick = language_request_at(
            &mut server,
            95,
            "textDocument/signatureHelp",
            &main_uri,
            main_text,
            pick_offset,
        );
        assert_eq!(
            pick.pointer("/result/signatures")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        assert_eq!(pick.pointer("/result/activeSignature"), Some(&json!(1)));

        let user_offset = main_text.find("new User(\"a\",").unwrap() + "new User(\"a\",".len();
        let constructor = language_request_at(
            &mut server,
            96,
            "textDocument/signatureHelp",
            &main_uri,
            main_text,
            user_offset,
        );
        assert!(constructor
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str)
            .is_some_and(|label| label.contains("new User(name: String, age?: Int)")));
        assert_eq!(
            constructor.pointer("/result/activeParameter"),
            Some(&json!(1))
        );

        let incomplete_text = "import { greet } from \"./base\"\ngreet(";
        let mut incomplete_server = Server::new();
        open_document(&mut incomplete_server, &main_uri, incomplete_text);
        let incomplete = language_request_at(
            &mut incomplete_server,
            97,
            "textDocument/signatureHelp",
            &main_uri,
            incomplete_text,
            incomplete_text.len(),
        );
        assert_eq!(
            incomplete
                .pointer("/result/signatures/0/label")
                .and_then(Value::as_str),
            Some("function greet(name: String, times?: Int): void")
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn resolves_literal_dynamic_imports_and_indexes_their_dependencies() {
        let directory = temporary_directory("tsp-lsp-dynamic-import");
        let lazy_path = directory.join("lazy.tsp");
        let main_path = directory.join("main.tsp");
        let lazy_text = "export const lazyValue = 1\n";
        let main_text = concat!(
            "const lazy = import(\"./lazy\")\n",
            "const path = \"./lazy\"\n",
            "const dynamic = import(path)\n",
        );
        fs::write(&lazy_path, lazy_text).expect("write lazy module");
        fs::write(&main_path, main_text).expect("write main");
        let lazy_uri = path_to_file_uri(&lazy_path);
        let main_uri = path_to_file_uri(&main_path);
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {
                "capabilities": {
                    "textDocument": {
                        "definition": {
                            "linkSupport": true
                        }
                    }
                }
            }
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": main_text
                }
            }
        }));

        let links = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 97,
            "method": "textDocument/documentLink",
            "params": {
                "textDocument": {"uri": main_uri}
            }
        }));
        assert_eq!(links[0]["result"], json!([]));

        let literal = "\"./lazy\"";
        let literal_start = main_text.find(literal).unwrap();
        let expected_origin = json!({
            "start": {"line": 0, "character": literal_start},
            "end": {"line": 0, "character": literal_start + literal.len()}
        });
        for offset in [
            literal_start,
            literal_start + 1,
            literal_start + literal.len() / 2,
            literal_start + literal.len() - 1,
        ] {
            let definition = language_request_at(
                &mut server,
                98,
                "textDocument/definition",
                &main_uri,
                main_text,
                offset,
            );
            assert_eq!(
                definition.pointer("/result/0/originSelectionRange"),
                Some(&expected_origin),
                "dynamic import definition did not cover the quoted specifier: {definition}"
            );
            assert_eq!(
                definition.pointer("/result/0/targetUri"),
                Some(&json!(lazy_uri))
            );
        }

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "workspace/symbol",
            "params": {"query": "lazyValue"}
        }));
        assert!(symbols[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .is_some_and(|symbols| symbols.iter().any(|symbol| {
                symbol.get("name") == Some(&json!("lazyValue"))
                    && symbol.pointer("/location/uri").and_then(Value::as_str)
                        == Some(lazy_uri.as_str())
            })));

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn reloads_disk_dependencies_after_watched_file_changes() {
        let directory = temporary_directory("tsp-lsp-watched-files");
        let dependency_path = directory.join("dependency.tsp");
        let main_path = directory.join("main.tsp");
        let main_text = concat!(
            "import { value } from \"./dependency\"\n",
            "const use = value\n",
        );
        fs::write(&dependency_path, "export const other = 1\n").expect("write dependency");
        fs::write(&main_path, main_text).expect("write main");
        let dependency_uri = path_to_file_uri(&dependency_path);
        let main_uri = path_to_file_uri(&main_path);
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": main_text
                }
            }
        }));
        let initial = diagnostic_codes(&opened);
        assert!(
            initial.contains("module-export-missing"),
            "initial diagnostics: {initial:?}"
        );

        fs::write(&dependency_path, "export const value = 1\n").expect("rewrite dependency");
        let changed = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "workspace/didChangeWatchedFiles",
            "params": {
                "changes": [
                    {
                        "uri": dependency_uri,
                        "type": 2
                    }
                ]
            }
        }));
        let refreshed = diagnostic_codes(&changed);
        assert!(
            !refreshed.contains("module-export-missing"),
            "refreshed diagnostics: {refreshed:?}"
        );

        let invalid = "/* 🌲 */ export const value = {}";
        fs::write(&dependency_path, invalid).unwrap();
        let watched = json!({
            "jsonrpc": "2.0", "method": "workspace/didChangeWatchedFiles",
            "params": { "changes": [{ "uri": dependency_uri, "type": 2 }] },
        });
        let broken = server.handle_message(watched.clone());
        let issues_for = |messages: &[Value], uri: &str| {
            messages
                .iter()
                .find(|message| message.pointer("/params/uri").and_then(Value::as_str) == Some(uri))
                .unwrap()
                .pointer("/params/diagnostics")
                .unwrap()
                .clone()
        };
        assert_eq!(issues_for(&broken, &main_uri), json!([]));
        let issues = issues_for(&broken, &dependency_uri);
        let column = invalid[..invalid.find('{').unwrap()].encode_utf16().count();
        assert_eq!(issues.as_array().unwrap().len(), 1);
        assert_eq!(issues[0]["code"], "parse-error");
        assert_eq!(issues[0]["data"]["phase"], "parse");
        assert_eq!(
            issues[0]["range"],
            json!({
                "start": {"line": 0, "character": column}, "end": {"line": 0, "character": column + 1}
            })
        );

        fs::write(&dependency_path, "export const value = 2").unwrap();
        assert_eq!(
            issues_for(&server.handle_message(watched), &dependency_uri),
            json!([])
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn offers_std_import_quick_fixes_with_minimal_ranges() {
        let source = concat!(
            "import { TypeNode } from \"std/ast\"\n",
            "import type { useMacroContext } from \"std/ast\"\n",
            "import { TypeChekcer } from \"std/ast\"\n",
            "import { MatchExpressio } from \"std/ast\"\n",
            "import { type Base64 } from \"std/encoding\"\n",
            "const marker = 1\n",
        );
        let uri = "file:///quick-fixes.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let diagnostics = [
            ("std-type-only-import", "TypeNode"),
            ("std-value-only-type-import", "useMacroContext"),
            ("std-value-only-type-import", "Base64"),
            ("unknown-std-export", "TypeChekcer"),
            ("unknown-std-export", "MatchExpressio"),
        ]
        .into_iter()
        .map(|(code, needle)| {
            json!({
                "range": range_for(source, needle, 0),
                "severity": 1,
                "source": "tsp",
                "code": code,
                "message": "import diagnostic"
            })
        })
        .collect::<Vec<_>>();
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let actions = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("code actions");
        assert_eq!(actions.len(), 5, "{actions:?}");

        assert_eq!(
            actions[0].get("title"),
            Some(&json!("Add `type` to standard library import"))
        );
        let add_range = actions[0]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("add type edit");
        let type_node_position = position_json(source, source.find("TypeNode").unwrap());
        assert_eq!(
            add_range.get("range"),
            Some(&json!({
                "start": type_node_position,
                "end": type_node_position
            }))
        );
        assert_eq!(add_range.get("newText"), Some(&json!("type ")));

        assert_eq!(
            actions[1].get("title"),
            Some(&json!("Remove `type` from standard library import"))
        );
        let remove_range = actions[1]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("remove type edit");
        let type_start = source.find("type {").unwrap();
        assert_eq!(
            remove_range.get("range"),
            Some(&json!({
                "start": position_json(source, type_start),
                "end": position_json(source, type_start + "type ".len())
            }))
        );
        assert_eq!(remove_range.get("newText"), Some(&json!("")));

        assert_eq!(
            actions[2].get("title"),
            Some(&json!("Remove `type` from standard library import"))
        );
        let inline_type_start = source.find("type Base64").unwrap();
        let inline_remove_range = actions[2]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("remove inline type edit");
        assert_eq!(
            inline_remove_range.get("range"),
            Some(&json!({
                "start": position_json(source, inline_type_start),
                "end": position_json(source, inline_type_start + "type ".len())
            }))
        );
        assert_eq!(inline_remove_range.get("newText"), Some(&json!("")));

        assert_eq!(
            actions[3].get("title"),
            Some(&json!("Import `TypeChecker` from `std/ast`"))
        );
        let replace_range = actions[3]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("replace import edit");
        assert_eq!(
            replace_range.get("range"),
            Some(&range_for(source, "TypeChekcer", 0))
        );
        assert_eq!(replace_range.get("newText"), Some(&json!("TypeChecker")));

        assert_eq!(
            actions[4].get("title"),
            Some(&json!("Import `MatchExpression` from `std/ast`"))
        );
        let match_range = actions[4]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("replace misspelled import edit");
        assert_eq!(
            match_range.get("range"),
            Some(&range_for(source, "MatchExpressio", 0))
        );
        assert_eq!(match_range.get("newText"), Some(&json!("MatchExpression")));
    }

    #[test]
    fn offers_await_using_quick_fix_only_in_await_contexts() {
        let source = concat!(
            "import { Promise } from \"std/async\"\n",
            "\n",
            "class AsyncResource {\n",
            "  dispose(): Promise<void> {\n",
            "    return Promise.resolve()\n",
            "  }\n",
            "}\n",
            "\n",
            "class InvalidResource {\n",
            "  dispose(): Int {\n",
            "    return 1\n",
            "  }\n",
            "}\n",
            "\n",
            "async function topLevelAsync(): Promise<void> {\n",
            "  using asyncResource = new AsyncResource()\n",
            "  function nestedSync(): void {\n",
            "    using nestedSyncOnlyResource = new AsyncResource()\n",
            "  }\n",
            "}\n",
            "\n",
            "function syncFunction(): void {\n",
            "  using syncOnlyResource = new AsyncResource()\n",
            "  const runAsync = async (): Promise<void> => {\n",
            "    using arrowResource = new AsyncResource()\n",
            "  }\n",
            "}\n",
            "\n",
            "class Owner {\n",
            "  async run(): Promise<void> {\n",
            "    using methodResource = new AsyncResource()\n",
            "  }\n",
            "}\n",
            "\n",
            "class ScopedOwner {\n",
            "  constructor() {\n",
            "    using constructorResource = new AsyncResource()\n",
            "  }\n",
            "  static {\n",
            "    using staticResource = new AsyncResource()\n",
            "  }\n",
            "  field = async (): Promise<void> => {\n",
            "    using fieldResource = new AsyncResource()\n",
            "  }\n",
            "}\n",
            "\n",
            "class FieldMatchOwner {\n",
            "  value = match (1) {\n",
            "    _ => {\n",
            "      using fieldMatchResource = new AsyncResource()\n",
            "    }\n",
            "  }\n",
            "}\n",
            "\n",
            "async function matchAsync(value: Int): Promise<void> {\n",
            "  match (value) {\n",
            "    _ => {\n",
            "      using matchResource = new AsyncResource()\n",
            "    }\n",
            "  }\n",
            "}\n",
            "\n",
            "function matchSync(value: Int): void {\n",
            "  match (value) {\n",
            "    _ => {\n",
            "      using matchSyncOnlyResource = new AsyncResource()\n",
            "    }\n",
            "  }\n",
            "}\n",
            "\n",
            "namespace Resources {\n",
            "  using namespaceResource = new AsyncResource()\n",
            "}\n",
            "\n",
            "async function invalidContext(): Promise<void> {\n",
            "  using invalidResource = new InvalidResource()\n",
            "}\n",
            "\n",
            "async function alreadyAsync(): Promise<void> {\n",
            "  await using alreadyResource = new AsyncResource()\n",
            "}\n",
            "\n",
            "using moduleResource = new AsyncResource()\n",
        );
        let async_message =
            "using resource type `AsyncResource` only supports an asynchronous `dispose()` result";
        let invalid_message =
            "using resource type `InvalidResource` does not provide a compatible public `dispose()` method";
        let diagnostics = [
            ("asyncResource", async_message),
            ("syncOnlyResource", async_message),
            ("arrowResource", async_message),
            ("nestedSyncOnlyResource", async_message),
            ("methodResource", async_message),
            ("constructorResource", async_message),
            ("staticResource", async_message),
            ("fieldResource", async_message),
            ("fieldMatchResource", async_message),
            ("matchResource", async_message),
            ("matchSyncOnlyResource", async_message),
            ("namespaceResource", async_message),
            ("invalidResource", invalid_message),
            ("alreadyResource", async_message),
            ("moduleResource", async_message),
        ]
        .into_iter()
        .map(|(needle, message)| {
            json!({
                "range": range_for(source, needle, 0),
                "severity": 1,
                "source": "tsp",
                "code": "using-resource-type",
                "message": message
            })
        })
        .collect::<Vec<_>>();
        let uri = "file:///using-await-quick-fix.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let actions = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("using code actions");
        assert_eq!(actions.len(), 7, "{actions:?}");

        let expected = [
            "asyncResource",
            "arrowResource",
            "methodResource",
            "fieldResource",
            "matchResource",
            "namespaceResource",
            "moduleResource",
        ];
        for (action, name) in actions.iter().zip(expected) {
            assert_eq!(action.get("title"), Some(&json!("Change to `await using`")));
            assert_eq!(action.get("kind"), Some(&json!("quickfix")));
            assert_eq!(action.get("isPreferred"), Some(&json!(true)));
            let name_start = source.find(name).expect("resource name");
            let using_start = source[..name_start].rfind("using").expect("using keyword");
            let edit = action
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .expect("await using edit");
            let position = position_json(source, using_start);
            assert_eq!(
                edit.get("range"),
                Some(&json!({
                    "start": position,
                    "end": position
                }))
            );
            assert_eq!(edit.get("newText"), Some(&json!("await ")));
        }
    }

    #[test]
    fn offers_override_removal_and_match_exhaustiveness_quick_fixes() {
        let source = concat!(
            "class Base { greet(): void {} }\n",
            "class Child extends Base {\n",
            "  override missing(): void {}\n",
            "}\n",
            "enum Direction { Up = 0, Down = 1 }\n",
            "function choose(value: Direction): Int {\n",
            "  return match (value) {\n",
            "    Direction.Up => 1\n",
            "  }\n",
            "}\n",
            "function chooseFlag(flag: Boolean): Int {\n",
            "  return match (flag) {\n",
            "    true => 1\n",
            "  }\n",
            "}\n",
            "import { AnnotationTarget } from \"std\"\n",
            "function chooseTarget(target: AnnotationTarget): Int {\n",
            "  return match (target) {\n",
            "    AnnotationTarget.ClassDeclaration => 1\n",
            "  }\n",
            "}\n",
        );
        let diagnostics = [
            json!({
                "range": range_for(source, "override", 0),
                "severity": 1,
                "source": "tsp",
                "code": "override-member-not-found",
                "message": "`override` member `missing` does not exist on a base class"
            }),
            json!({
                "range": range_for(source, "match (value)", 0),
                "severity": 1,
                "source": "tsp",
                "code": "non-exhaustive-match",
                "message": "match is not exhaustive; missing `Direction.Down`"
            }),
            json!({
                "range": range_for(source, "match (flag)", 0),
                "severity": 1,
                "source": "tsp",
                "code": "non-exhaustive-match",
                "message": "match is not exhaustive; missing `false`"
            }),
            json!({
                "range": range_for(source, "match (target)", 0),
                "severity": 1,
                "source": "tsp",
                "code": "non-exhaustive-match",
                "message": "match is not exhaustive; missing `AnnotationTarget.FunctionDeclaration`"
            }),
        ];
        let uri = "file:///semantic-quick-fixes.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 102,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let actions = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("semantic code actions");
        assert_eq!(actions.len(), 4, "{actions:?}");

        let override_edit = actions[0]
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("override edit");
        assert_eq!(
            actions[0].get("title"),
            Some(&json!("Remove `override` modifier"))
        );
        assert_eq!(
            override_edit.get("range"),
            Some(&range_for(source, "override ", 0))
        );
        assert_eq!(override_edit.get("newText"), Some(&json!("")));

        let expected_match_arms = [
            "    Direction.Down => {},\n",
            "    false => {},\n",
            "    AnnotationTarget.FunctionDeclaration => {},\n",
        ];
        for (action, expected) in actions[1..].iter().zip(expected_match_arms) {
            assert_eq!(action.get("title"), Some(&json!("Add missing match arm")));
            let edit = action
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .expect("match edit");
            assert_eq!(edit.get("newText"), Some(&json!(expected)));
        }
    }

    #[test]
    fn removes_override_modifier_without_touching_annotations_or_line_breaks() {
        let source = concat!(
            "class Base { greet(): void {} }\n",
            "class Child extends Base {\n",
            "  @override\n",
            "  public   override\n",
            "  missing(): void {}\n",
            "}\n",
        );
        let override_offset = nth_offset(source, "override", 1);
        let diagnostics = [json!({
            "range": range_for(source, "override", 1),
            "severity": 1,
            "source": "tsp",
            "code": "override-member-not-found",
            "message": "`override` member `missing` does not exist on a base class"
        })];
        let uri = "file:///override-modifier-edit.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 103,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let action = response[0]
            .pointer("/result/0")
            .expect("override code action");
        let edit = action
            .pointer("/edit/changes")
            .and_then(|changes| changes.get(uri))
            .and_then(Value::as_array)
            .and_then(|edits| edits.first())
            .expect("override edit");
        assert_eq!(
            edit.get("range"),
            Some(&json!({
                "start": position_json(source, override_offset),
                "end": position_json(source, override_offset + "override\n  ".len())
            }))
        );
        assert_eq!(edit.get("newText"), Some(&json!("")));
    }

    #[test]
    fn offers_match_fixes_from_published_diagnostics() {
        let source = concat!(
            "enum Direction { Up = 0, Down = 1 }\n",
            "function choose(value: Direction): Int {\n",
            "  return match (value) {\n",
            "    Direction.Up => 1\n",
            "  }\n",
            "}\n",
        );
        let uri = "file:///published-match-diagnostic.tsp";
        let mut server = Server::new();
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        let opened = server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }
        }));
        let diagnostics = opened
            .iter()
            .filter(|message| {
                message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
            })
            .flat_map(|message| {
                message
                    .pointer("/params/diagnostics")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            })
            .filter(|diagnostic| diagnostic.get("code") == Some(&json!("non-exhaustive-match")))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 104,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let action = response[0]
            .pointer("/result/0")
            .expect("published diagnostic code action");
        assert_eq!(action.get("title"), Some(&json!("Add missing match arm")));
        assert_eq!(
            action
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .and_then(|edit| edit.get("newText")),
            Some(&json!("    Direction.Down => {},\n"))
        );
    }

    #[test]
    fn offers_relative_module_import_quick_fixes() {
        let directory = temporary_directory("tsp-lsp-module-quick-fixes");
        let models_path = directory.join("models.tsp");
        let main_path = directory.join("main.tsp");
        let main_uri = path_to_file_uri(&main_path);
        let source = concat!(
            "import { Plain, runtimeValu } from \"./models\"\n",
            "import type { calculate } from \"./models\"\n",
            "const marker = 1\n",
        );
        fs::write(
            &models_path,
            concat!(
                "export interface Plain {}\n",
                "export const runtimeValue = 1\n",
                "export function calculate(): Int { return 1 }\n",
            ),
        )
        .expect("write models");
        fs::write(&main_path, source).expect("write main");
        let mut server = Server::new();
        open_document(&mut server, &main_uri, source);

        let diagnostics = [
            (
                "module-export-kind",
                "Plain",
                "`Plain` from `models.tsp` is not exported as a value export for import `Plain`",
            ),
            (
                "module-export-missing",
                "runtimeValu",
                "module `models.tsp` does not export `runtimeValu` for import `runtimeValu`",
            ),
            (
                "module-export-kind",
                "calculate",
                "`calculate` from `models.tsp` is not exported as a type export for import `calculate`",
            ),
        ]
        .into_iter()
        .map(|(code, needle, message)| {
            json!({
                "range": range_for(source, needle, 0),
                "severity": 1,
                "source": "tsp",
                "code": code,
                "message": message
            })
        })
        .collect::<Vec<_>>();
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": {"uri": main_uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": position_json(source, source.len())
                },
                "context": {"diagnostics": diagnostics}
            }
        }));
        let actions = response[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("module code actions");
        assert_eq!(actions.len(), 3, "{actions:?}");
        assert_eq!(
            actions[0].get("title"),
            Some(&json!("Add `type` to import"))
        );
        assert_eq!(
            actions[0]
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(&main_uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .and_then(|edit| edit.get("newText")),
            Some(&json!("type "))
        );
        assert_eq!(
            actions[1].get("title"),
            Some(&json!("Replace with `runtimeValue`"))
        );
        assert_eq!(
            actions[1]
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(&main_uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .and_then(|edit| edit.get("newText")),
            Some(&json!("runtimeValue"))
        );
        assert_eq!(
            actions[2].get("title"),
            Some(&json!("Remove `type` from import"))
        );
        let remove_start = source.find("type { calculate }").expect("type import");
        assert_eq!(
            actions[2]
                .pointer("/edit/changes")
                .and_then(|changes| changes.get(&main_uri))
                .and_then(Value::as_array)
                .and_then(|edits| edits.first())
                .and_then(|edit| edit.get("range")),
            Some(&json!({
                "start": position_json(source, remove_start),
                "end": position_json(source, remove_start + "type ".len())
            }))
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn exposes_call_hierarchy_for_functions_and_methods() {
        let source = r#"
function helper(value: Int): Int {
  return value
}

function caller(): Int {
  return helper(1)
}

class Service {
  run(): Int {
    return helper(2)
  }
}
"#;
        let uri = "file:///call-hierarchy.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let prepared = language_request_at(
            &mut server,
            1,
            "textDocument/prepareCallHierarchy",
            uri,
            source,
            source.find("helper(value").expect("helper declaration"),
        );
        let item = prepared
            .pointer("/result/0")
            .expect("prepared call hierarchy item");
        assert_eq!(item.get("name"), Some(&json!("helper")));
        assert_eq!(item.get("kind"), Some(&json!(12)));

        let incoming = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "callHierarchy/incomingCalls",
            "params": {"item": item}
        }));
        let incoming = incoming[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("incoming calls");
        let mut names = incoming
            .iter()
            .filter_map(|call| call.pointer("/from/name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(names, ["caller", "run"]);

        let caller_prepared = language_request_at(
            &mut server,
            3,
            "textDocument/prepareCallHierarchy",
            uri,
            source,
            source.find("caller()").expect("caller declaration"),
        );
        let caller_item = caller_prepared
            .pointer("/result/0")
            .expect("caller hierarchy item");
        let outgoing = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "callHierarchy/outgoingCalls",
            "params": {"item": caller_item}
        }));
        let outgoing = outgoing[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("outgoing calls");
        assert_eq!(outgoing.len(), 1, "{outgoing:?}");
        assert_eq!(
            outgoing[0].pointer("/to/name").and_then(Value::as_str),
            Some("helper")
        );
    }

    #[test]
    fn exposes_direct_type_supertypes_and_subtypes() {
        let source = r#"
interface Named {
  name: String
}

interface Entity extends Named {}

class User implements Entity {
  name: String = "user"
}

class Admin extends User {}
"#;
        let uri = "file:///type-hierarchy.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let user = language_request_at(
            &mut server,
            1,
            "textDocument/prepareTypeHierarchy",
            uri,
            source,
            source.find("User implements").expect("user class"),
        );
        let user_item = user.pointer("/result/0").expect("user hierarchy item");
        assert_eq!(user_item.get("name"), Some(&json!("User")));
        assert_eq!(user_item.get("kind"), Some(&json!(5)));

        let supertypes = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "typeHierarchy/supertypes",
            "params": {"item": user_item}
        }));
        let supertypes = supertypes[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("user supertypes");
        assert_eq!(supertypes.len(), 1, "{supertypes:?}");
        assert_eq!(
            supertypes[0].get("name"),
            Some(&json!("Entity")),
            "{supertypes:?}"
        );

        let entity_item = supertypes[0].clone();
        let named = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "typeHierarchy/supertypes",
            "params": {"item": entity_item}
        }));
        let named = named[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("entity supertypes");
        assert_eq!(named.len(), 1, "{named:?}");
        assert_eq!(named[0].get("name"), Some(&json!("Named")));

        let subtypes = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "typeHierarchy/subtypes",
            "params": {"item": user_item}
        }));
        let subtypes = subtypes[0]
            .get("result")
            .and_then(Value::as_array)
            .expect("user subtypes");
        assert_eq!(subtypes.len(), 1, "{subtypes:?}");
        assert_eq!(subtypes[0].get("name"), Some(&json!("Admin")));
    }

    #[test]
    fn resolves_call_sites_and_explicit_constructors_across_modules() {
        let mut server = Server::new();
        let dep = "export function helper(): void {}\nexport class Service { public constructor() { helper() } run(): void {} }\nexport class Empty {}";
        let source = "import { Service, Empty, helper } from \"./dep\"\nfunction caller(obj: Service): void { helper(); obj.run(); new Service(); new Empty() }";
        let uri = "file:///calls/main.tsp";
        let dep_uri = "file:///calls/dep.tsp";
        open_document(&mut server, dep_uri, dep);
        open_document(&mut server, uri, source);
        let mut prepare = |needle: &str| {
            language_request_at(
                &mut server,
                1,
                "textDocument/prepareCallHierarchy",
                uri,
                source,
                source.rfind(needle).unwrap(),
            )
        };
        for (call, name) in [
            ("helper()", "helper"),
            ("run()", "run"),
            ("Service()", "constructor"),
            ("new Service()", "constructor"),
        ] {
            let result = prepare(call);
            assert_eq!(result["result"][0]["name"], name, "{result}");
            assert_eq!(result["result"][0]["uri"], dep_uri);
        }
        assert_eq!(prepare("Empty()")["result"], json!([]));
        let constructor = prepare("Service()")["result"][0].clone();
        assert_eq!(
            constructor["selectionRange"],
            range_for(dep, "constructor", 0)
        );
        let caller = prepare("caller(")["result"][0].clone();
        let mut calls = |method, item| {
            server.handle_message(json!({
                "jsonrpc":"2.0", "id":2, "method":method, "params":{"item":item}
            }))[0]["result"]
                .clone()
        };
        let outgoing = calls("callHierarchy/outgoingCalls", caller);
        let names: BTreeSet<_> = outgoing
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["to"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, BTreeSet::from(["constructor", "helper", "run"]));
        let incoming = calls("callHierarchy/incomingCalls", constructor.clone());
        assert_eq!(incoming[0]["from"]["name"], "caller");
        assert_eq!(
            incoming[0]["fromRanges"][0],
            range_for(source, "Service", 2)
        );
        assert_eq!(
            calls("callHierarchy/outgoingCalls", constructor)[0]["to"]["name"],
            "helper"
        );
    }

    #[test]
    fn indexes_workspace_roots_and_direct_implementations() {
        let directory = temporary_directory("tsp-lsp-folders");
        let first = directory.join("first");
        let second = directory.join("second");
        fs::create_dir_all(first.join("nested")).unwrap();
        fs::create_dir_all(&second).unwrap();
        let dep = "export interface Base {}\nexport class Parent {}";
        let source = "import { Base as Contract } from \"../../second/dep\"\nimport * as Models from \"../../second/dep\"\ninterface Child extends Contract {}\nclass Direct extends Models.Parent implements Contract {}\nclass Indirect extends Direct {}";
        let path = first.join("nested/main.tsp");
        fs::write(&path, source).unwrap();
        fs::write(second.join("dep.tsp"), dep).unwrap();
        fs::write(second.join("unrelated.tsp"), "class Other {}").unwrap();
        for name in ["node_modules", "target", "dist", "server", ".git"] {
            let excluded = first.join(name);
            fs::create_dir(&excluded).unwrap();
            fs::write(excluded.join("ignored.tsp"), "class Ignored {}").unwrap();
        }
        let uri = path_to_file_uri(&path);
        let dep_uri = path_to_file_uri(&second.join("dep.tsp"));
        let query = |server: &mut Server, name| {
            server.handle_message(json!({
                "id":1,"method":"workspace/symbol","params":{"query":name}
            }))[0]["result"]
                .clone()
        };
        let mut server = Server::new();
        let first_folder = json!({"uri":path_to_file_uri(&first),"name":"first"});
        let second_folder = json!({"uri":path_to_file_uri(&second),"name":"second"});
        let params = json!({"workspaceFolders":[first_folder,second_folder]});
        let init = server.handle_message(json!({"id":1,"method":"initialize","params":params}));
        assert_eq!(
            init[0]["result"]["capabilities"]["implementationProvider"],
            true
        );
        assert_eq!(query(&mut server, "Ignored"), json!([]));
        assert_eq!(query(&mut server, "Other").as_array().unwrap().len(), 1);
        let direct_location = json!({"uri":uri,"range":range_for(source,"Direct",0)});
        let symbols = query(&mut server, "Direct");
        assert_eq!(
            symbols
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["name"] == "Direct")
                .unwrap()["location"],
            direct_location
        );
        for (position_uri, text, name, expected) in [
            (&dep_uri, dep, "Base", 2),
            (&dep_uri, dep, "Parent", 1),
            (&uri, source, "Contract {}", 2),
        ] {
            let result = language_request_at(
                &mut server,
                3,
                "textDocument/implementation",
                position_uri,
                text,
                text.find(name).unwrap(),
            );
            let locations = result["result"].as_array().unwrap();
            assert_eq!(locations.len(), expected, "{result}");
            assert!(locations.contains(&direct_location));
            if expected == 2 {
                assert!(locations.contains(&json!({"uri":uri,"range":range_for(source,"Child",0)})));
            }
        }
        let definition = language_request_at(
            &mut server,
            4,
            "textDocument/definition",
            &uri,
            source,
            source.find("../../second").unwrap(),
        );
        assert_eq!(definition["result"]["uri"], dep_uri);
        let links = server.handle_message(json!({"id":5,"method":"textDocument/documentLink","params":{"textDocument":{"uri":uri}}}));
        assert_eq!(links[0]["result"], json!([]));
        server.handle_message(json!({"method":"workspace/didChangeWorkspaceFolders","params":{"event":{"removed":[second_folder],"added":[]}}}));
        assert_eq!(query(&mut server, "Other"), json!([]));
        server.handle_message(json!({"method":"workspace/didChangeWorkspaceFolders","params":{"event":{"removed":[],"added":[second_folder]}}}));
        assert_eq!(query(&mut server, "Other").as_array().unwrap().len(), 1);
        let mut single = Server::new();
        single.handle_message(
            json!({"id":1,"method":"initialize","params":{"rootUri":first_folder["uri"]}}),
        );
        assert_eq!(query(&mut single, "Child").as_array().unwrap().len(), 1);
        open_document(&mut single, &uri, "class InEditor {}");
        assert_eq!(query(&mut single, "Child"), json!([]));
        assert_eq!(query(&mut single, "InEditor").as_array().unwrap().len(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn limits_semantic_tokens_to_the_requested_range() {
        let source = "const first = 1\nconst second = 2\n";
        let uri = "file:///semantic-range.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);
        let range = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/semanticTokens/range",
            "params": {
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 0, "character": 18}
                }
            }
        }));
        let texts = semantic_token_texts(&range, 1, source);
        assert!(texts.iter().any(|text| text == "first"), "{texts:?}");
        assert!(
            !texts.iter().any(|text| text == "second"),
            "range request leaked a token outside the range: {texts:?}"
        );
    }

    fn completion_labels_at(
        server: &mut Server,
        uri: &str,
        source: &str,
        offset: usize,
        id: u64,
    ) -> Vec<String> {
        let (line, character) = position_of(source, offset);
        let response = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        response[0]
            .pointer("/result/items")
            .and_then(Value::as_array)
            .expect("completion items")
            .iter()
            .filter_map(|item| item.get("label").and_then(Value::as_str))
            .map(str::to_owned)
            .collect()
    }

    fn language_request_at(
        server: &mut Server,
        id: u64,
        method: &str,
        uri: &str,
        source: &str,
        offset: usize,
    ) -> Value {
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": {
                "textDocument": {"uri": uri},
                "position": position_json(source, offset),
                "context": {"includeDeclaration": true}
            }
        }))[0]
            .clone()
    }

    fn assert_members(labels: &[String], expected: &[&str]) {
        for name in expected {
            assert!(
                labels.iter().any(|label| label == name),
                "missing member `{name}` in {labels:?}"
            );
        }
    }

    fn assert_missing_members(labels: &[String], unexpected: &[&str]) {
        for name in unexpected {
            assert!(
                !labels.iter().any(|label| label == name),
                "unexpected member `{name}` in {labels:?}"
            );
        }
    }

    fn nth_offset(source: &str, needle: &str, occurrence: usize) -> usize {
        source
            .match_indices(needle)
            .nth(occurrence)
            .map(|(offset, _)| offset)
            .expect("needle occurrence")
    }

    fn open_document(server: &mut Server, uri: &str, text: &str) {
        // The server rejects requests/notifications before `initialize`;
        // a duplicate initialize is ignored, so this is safe to repeat.
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": "__test_initialize__",
            "method": "initialize",
            "params": {}
        }));
        server.handle_message(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": text
                }
            }
        }));
    }

    fn temporary_directory(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temporary directory");
        path
    }

    #[test]
    fn std_definitions_point_into_declaration_files() {
        let mut server = Server::new();
        let uri = "file:///stdlib-definition.tsp";
        let source = r#"import { Array } from "std/collections"
import { Ordering } from "std/operator"

const value = Array<Int>()
const order = Ordering.Less
"#;
        open_document(&mut server, uri, source);

        for (name, file_name, declaration) in [
            ("Array", "collections.d.tsp", "export declare class Array"),
            ("Less", "operator.d.tsp", "\n  Less"),
        ] {
            let definition = language_request_at(
                &mut server,
                1,
                "textDocument/definition",
                uri,
                source,
                source.rfind(name).unwrap(),
            );
            let definition_uri = definition
                .pointer("/result/uri")
                .and_then(Value::as_str)
                .expect("definition URI");
            let path = file_uri_path(definition_uri).expect("local stdlib definition");
            if let Some(directory) = std::env::var_os("TSP_STDLIB_DIR") {
                let directory = fs::canonicalize(directory).expect("configured stdlib directory");
                assert!(path.starts_with(directory), "{definition:#?}");
            }
            assert_eq!(
                path.file_name().and_then(|name| name.to_str()),
                Some(file_name),
                "{definition:#?}"
            );
            let text = fs::read_to_string(path).expect("read stdlib definition");
            let end = text.find(declaration).expect("stdlib declaration") + declaration.len();
            assert_eq!(
                definition.pointer("/result/range"),
                Some(&json!({
                    "start": position_json(&text, end - name.len()),
                    "end": position_json(&text, end)
                })),
                "{definition:#?}"
            );
        }
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn completes_and_defines_bare_prelude_class_exports() {
        let mut server = Server::new();
        let uri = "file:///prelude-exports.tsp";
        let source = "const classes = [Int, Float, String, Boolean, Object, RegExp]\n";
        open_document(&mut server, uri, source);
        let response = language_request_at(
            &mut server,
            1,
            "textDocument/completion",
            uri,
            source,
            source.len(),
        );
        let items = response["result"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 7, "{items:?}");

        let std = crate::stdlib_files::file_path("std").expect("std declaration source");
        for name in ["Int", "Float", "String", "Boolean", "Object", "RegExp"] {
            assert!(
                items.contains(
                    &json!({"label": name, "kind": 7, "detail": format!("class {name}")})
                ),
                "{name}: {items:?}"
            );
            let offset = source.find(name).unwrap();
            let hover =
                language_request_at(&mut server, 2, "textDocument/hover", uri, source, offset);
            assert_eq!(
                hover["result"]["contents"]["value"],
                format!("class `{name}`\n\n```tsp\nclass {name}\n```")
            );
            let definition = language_request_at(
                &mut server,
                3,
                "textDocument/definition",
                uri,
                source,
                offset,
            );
            let class_start =
                std.source.find(&format!("class {name} {{")).unwrap() + "class ".len();
            assert_eq!(
                definition["result"],
                json!({
                    "uri": std.uri,
                    "range": {
                        "start": position_json(&std.source, class_start),
                        "end": position_json(&std.source, class_start + name.len())
                    }
                }),
                "{name}"
            );
        }
    }

    #[test]
    fn prelude_imports_and_reexports_share_the_bare_class_identity() {
        let mut server = Server::new();
        let barrel = "file:///prelude-identity/barrel.tsp";
        let barrel_source = r#"export { String as Text } from "std"
export { String as BareText }
export * as Prelude from "std"
export * from "std"
"#;
        open_document(&mut server, barrel, barrel_source);
        let uri = "file:///prelude-identity/main.tsp";
        let source = r#"import { String as DirectText } from "std"
import * as Std from "std"
import { Text, BareText, Prelude } from "./barrel"
import * as Barrel from "./barrel"

const classes = [String, DirectText, Std.String, Text, BareText, Barrel.Text, Barrel.String, Prelude.String]
const character = Barrel.Text.fromCharCode(65)
"#;
        open_document(&mut server, uri, source);
        let start = source.find("[String").unwrap() + 1;
        let hover = language_request_at(&mut server, 1, "textDocument/hover", uri, source, start);
        let definition = language_request_at(
            &mut server,
            2,
            "textDocument/definition",
            uri,
            source,
            start,
        );
        assert!(definition["result"]["uri"].is_string(), "{definition}");
        assert_eq!(
            hover["result"]["contents"],
            json!({
                "kind": "markdown",
                "value": "```tsp\nnamespace String\n```\n\nString-namespaced helper contracts that accompany the String class."
            })
        );
        let references = language_request_at(
            &mut server,
            3,
            "textDocument/references",
            uri,
            source,
            start,
        );
        let locations = references["result"].as_array().unwrap();
        assert!(locations.contains(&definition["result"]));
        for marker in [
            "DirectText,",
            "Std.String,",
            " Text,",
            " BareText,",
            "Barrel.Text,",
            "Barrel.String,",
            "Prelude.String]",
        ] {
            let item = &source[start..];
            let offset = start
                + item.find(marker).unwrap()
                + marker
                    .rfind('.')
                    .map_or_else(|| marker.len() - marker.trim_start().len(), |dot| dot + 1);
            let expected_hover = if matches!(marker, "DirectText," | "Std.String,") {
                json!({
                    "kind": "markdown",
                    "value": "```tsp\nnamespace String\n```\n\nString-namespaced helper contracts that accompany the String class."
                })
            } else {
                json!({
                    "kind": "markdown",
                    "value": "class `String`\n\n```tsp\nclass String\n```"
                })
            };
            assert_eq!(
                language_request_at(&mut server, 4, "textDocument/hover", uri, source, offset)
                    ["result"]["contents"],
                expected_hover,
                "{marker}"
            );
            assert_eq!(
                language_request_at(
                    &mut server,
                    5,
                    "textDocument/definition",
                    uri,
                    source,
                    offset
                )["result"],
                definition["result"],
                "{marker}"
            );
            assert!(
                locations.iter().any(|location| {
                    location["uri"] == uri
                        && location["range"]["start"] == position_json(source, offset)
                }),
                "{marker}: {references}"
            );
        }

        let access = source.find("Barrel.Text.fromCharCode").unwrap() + "Barrel.Text.".len();
        let labels = completion_labels_at(&mut server, uri, source, access, 6);
        assert_members(&labels, &["fromCharCode"]);
        let alias = source.find("DirectText,").unwrap();
        let completion = language_request_at(
            &mut server,
            7,
            "textDocument/completion",
            uri,
            source,
            alias + "Direct".len(),
        );
        assert_eq!(
            completion["result"]["items"],
            json!([{"label": "DirectText", "kind": 7, "detail": "class String"}])
        );
        let rename = language_request_at(
            &mut server,
            8,
            "textDocument/prepareRename",
            uri,
            source,
            alias,
        );
        assert_eq!(rename["result"]["placeholder"], "DirectText");
    }

    #[ignore = "legacy test superseded by updated language-design.md"]
    #[test]
    fn serves_canonical_prelude_class_members() {
        let mut server = Server::new();
        let uri = "file:///prelude-members.tsp";
        let source = r#"import { String as Text, Object as Record } from "std"
import * as Std from "std"

const text: Text = "abc"
const amount: Std.Int = 1
const float: Std.Float = 1.25
const flag = true
const letter = text.charAt(0)
const pieces = text.split(",")
const size = text.length
const chained = text.length.toString(2)
const fromAlias = Text.fromCharCode(65, 66)
const fromPrelude = String.fromCharCode(67)
const fixed = float.toFixed(2)
const finite = float.isFinite()
const epsilon = Std.Float.getEpsilon()
const truth = flag.toString()
const parsed = Float.parse("1.25")
const digits = amount.toString(16)
const regexp: Std.RegExp = value
const escaped = RegExp.escape(".")
const regexpSource = regexp.source
"#;
        open_document(&mut server, uri, source);

        let completion_cases: [(&str, &[&str], &[&str]); 11] = [
            (
                "text.charAt",
                &["charAt", "length", "split"],
                &["fromCharCode"],
            ),
            (
                "Text.fromCharCode",
                &["fromCharCode", "fromCodePoint"],
                &["charAt", "length"],
            ),
            ("String.fromCharCode", &["fromCharCode"], &["charAt"]),
            ("float.toFixed", &["toFixed", "toString"], &["isFinite"]),
            (
                "float.isFinite",
                &["isFinite", "isNaN", "isInteger"],
                &["toFixed"],
            ),
            (
                "Std.Float.getEpsilon",
                &["getEpsilon", "getNaN"],
                &["isFinite"],
            ),
            ("flag.toString", &["toString"], &["not"]),
            ("regexp.exec", &["exec", "test", "source"], &["parse"]),
            ("RegExp.escape", &["escape", "parse"], &["exec"]),
            (
                "amount.toString",
                &["toString", "toFloat"],
                &["getMinValue"],
            ),
            (
                "text.length.toString",
                &["toString", "toFloat"],
                &["getEpsilon"],
            ),
        ];
        for (marker, expected, unexpected) in completion_cases {
            let offset = source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
            let labels = completion_labels_at(&mut server, uri, source, offset, 1);
            assert_members(&labels, expected);
            assert_missing_members(&labels, unexpected);
            assert_missing_members(&labels, &["constructor"]);
        }

        let std = crate::stdlib_files::file_path("std").expect("std declaration source");
        for (marker, owner, signature) in [
            ("text.charAt", "String", "charAt(index?: Int): String"),
            ("text.length", "String", "readonly length: Int"),
            (
                "Text.fromCharCode",
                "String",
                "static fromCharCode(...codeUnits: Int[]): String",
            ),
            (
                "text.length.toString",
                "Int",
                "toString(radix?: Int): String",
            ),
            (
                "float.toFixed",
                "Float",
                "toFixed(fractionDigits?: Int): String",
            ),
            ("float.isFinite", "Float", "isFinite(): Boolean"),
            (
                "Std.Float.getEpsilon",
                "Float",
                "static getEpsilon(): Float",
            ),
            ("flag.toString", "Boolean", "toString(): String"),
            (
                "regexp.exec",
                "RegExp",
                "exec(text: String): Optional<RegExp.Match>",
            ),
            (
                "RegExp.escape",
                "RegExp",
                "static escape(text: String): String",
            ),
        ] {
            let (receiver, name) = marker.rsplit_once('.').unwrap();
            let offset = source.find(marker).unwrap() + receiver.len() + 1;
            let hover =
                language_request_at(&mut server, 2, "textDocument/hover", uri, source, offset);
            assert!(
                hover
                    .pointer("/result/contents/value")
                    .and_then(Value::as_str)
                    .is_some_and(|value| value.contains(&format!("\n{signature}\n"))),
                "{marker}: {hover}"
            );

            let class_start = std.source.find(&format!("class {owner} {{")).unwrap();
            let member_start = class_start
                + std.source[class_start..]
                    .find(&format!("\n  {signature}"))
                    .unwrap()
                + "\n  ".len()
                + signature.find(name).unwrap();
            let definition = language_request_at(
                &mut server,
                3,
                "textDocument/definition",
                uri,
                source,
                offset,
            );
            assert_eq!(
                definition["result"],
                json!({
                    "uri": std.uri,
                    "range": {
                        "start": position_json(&std.source, member_start),
                        "end": position_json(&std.source, member_start + name.len())
                    }
                }),
                "{marker}"
            );

            if source[offset + name.len()..].starts_with('(') {
                let help = language_request_at(
                    &mut server,
                    4,
                    "textDocument/signatureHelp",
                    uri,
                    source,
                    offset + name.len() + 1,
                );
                assert_eq!(
                    help["result"]["signatures"][0]["label"], signature,
                    "{marker}: {help}"
                );
            }
        }

        let split = language_request_at(
            &mut server,
            5,
            "textDocument/signatureHelp",
            uri,
            source,
            source.find("text.split(").unwrap() + "text.split(".len(),
        );
        assert_eq!(split["result"]["signatures"].as_array().unwrap().len(), 2);

        let rename = language_request_at(
            &mut server,
            6,
            "textDocument/prepareRename",
            uri,
            source,
            source.find("text.charAt").unwrap() + "text.".len(),
        );
        assert_eq!(rename["result"], Value::Null);
    }

    #[test]
    fn local_bindings_shadow_prelude_classes_and_std_imports() {
        let mut server = Server::new();
        let uri = "file:///shadowed-prelude.tsp";
        let source = r#"import { String as Text } from "std"
import * as Std from "std"

class String {
    static local(): void {}
}

class Local {
    local(): void {}
}

String.local()
String.fromCharCode(65)
Std.String.constructor()
function inspect(Text: Local, Std: Local, Int: Local): void {
    const local = Int
    Text.local()
    Std.local()
    Int.local()
    Text.fromCharCode(65)
    Std.Float.getNaN()
    Int.getMinValue()
}
"#;
        open_document(&mut server, uri, source);

        let offset = source.find("= Int").unwrap() + "= Int".len();
        let completion = language_request_at(
            &mut server,
            1,
            "textDocument/completion",
            uri,
            source,
            offset,
        );
        assert_eq!(completion["result"]["items"].as_array().unwrap().len(), 1);
        assert_ne!(completion["result"]["items"][0]["kind"], 7);
        let definition = language_request_at(
            &mut server,
            1,
            "textDocument/definition",
            uri,
            source,
            offset,
        );
        assert_eq!(definition["result"]["uri"], uri);
        assert_eq!(definition["result"]["range"], range_for(source, "Int", 0));

        for marker in ["String.local", "Text.local", "Std.local", "Int.local"] {
            let offset = source.find(marker).unwrap() + marker.rfind('.').unwrap() + 1;
            let labels = completion_labels_at(&mut server, uri, source, offset, 1);
            assert_members(&labels, &["local"]);
            assert_missing_members(&labels, &["fromCharCode", "getMinValue", "getNaN", "Int"]);
        }

        for marker in [
            "String.fromCharCode",
            "Text.fromCharCode",
            "Std.Float.getNaN",
            "Int.getMinValue",
            "Std.String.constructor",
        ] {
            let start = source.rfind(marker).unwrap();
            let offset = start + marker.rfind('.').unwrap() + 1;
            for method in ["textDocument/hover", "textDocument/definition"] {
                let result = language_request_at(&mut server, 2, method, uri, source, offset);
                assert_eq!(result["result"], Value::Null, "{marker}: {result}");
            }
            let help = language_request_at(
                &mut server,
                3,
                "textDocument/signatureHelp",
                uri,
                source,
                start + marker.len() + 1,
            );
            assert_eq!(help["result"], Value::Null, "{marker}: {help}");
        }
    }

    #[test]
    fn resolves_prelude_members_in_incomplete_code() {
        let mut server = Server::new();
        let uri = "file:///prelude-completion.tsp";
        let source =
            "import { type String as Text } from \"std\"\nconst text: Text = \"abc\"\ntext.";
        open_document(&mut server, uri, source);
        let labels = completion_labels_at(&mut server, uri, source, source.len(), 1);
        assert_members(&labels, &["charAt", "length"]);
        assert_missing_members(&labels, &["fromCharCode", "constructor"]);

        let uri = "file:///prelude-signature.tsp";
        let source = "import * as Std from \"std\"\nStd.Int.parse(";
        open_document(&mut server, uri, source);
        let help = language_request_at(
            &mut server,
            2,
            "textDocument/signatureHelp",
            uri,
            source,
            source.len(),
        );
        assert_eq!(
            help["result"]["signatures"][0]["label"],
            "Int.parse(text: String, radix?: Int): Promise<Int, Error>"
        );
    }

    fn position_of(source: &str, offset: usize) -> (usize, usize) {
        let prefix = &source[..offset];
        let line = prefix.matches('\n').count();
        let character = prefix
            .rsplit('\n')
            .next()
            .map(|line| line.encode_utf16().count())
            .unwrap_or(0);
        (line, character)
    }

    fn position_json(source: &str, offset: usize) -> Value {
        let (line, character) = position_of(source, offset);
        json!({
            "line": line,
            "character": character
        })
    }

    fn range_for(source: &str, needle: &str, occurrence: usize) -> Value {
        let offset = nth_offset(source, needle, occurrence);
        json!({
            "start": position_json(source, offset),
            "end": position_json(source, offset + needle.len())
        })
    }
}
