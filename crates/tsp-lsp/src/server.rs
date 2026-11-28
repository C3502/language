use crate::analysis::{self, Analysis, OutlineSymbol};
use crate::protocol::{error_response, notification, read_message, response, write_message};
use crate::text::LineIndex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use tsp::ast::{
    AccessModifier, ExportKind, ImportDeclaration, ModuleExportName, Statement, StatementKind,
};
use tsp::{
    check_with_target, filter_source_file, parse_syntax, Architecture, CheckPhase,
    CompilationTarget, Diagnostic, EvaluationPhase, Platform, Span,
};
use unicode_ident::{is_xid_continue, is_xid_start};

fn target_analysis(source: &str, target: CompilationTarget) -> Option<(String, Analysis)> {
    let source_file = parse_syntax(source).ok()?;
    let filtered = filter_source_file(&source_file, target);
    let analysis_source = filtered.masked_source(source);
    let analysis = Analysis::new(&analysis_source, &filtered.source_file);
    Some((analysis_source, analysis))
}

pub struct Server {
    documents: HashMap<String, Document>,
    compilation_target: CompilationTarget,
    watched_files_dynamic_registration: bool,
    watched_files_registered: bool,
    pending_server_requests: HashSet<String>,
    shutdown_requested: bool,
    exit_requested: bool,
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
            compilation_target: CompilationTarget::default(),
            watched_files_dynamic_registration: false,
            watched_files_registered: false,
            pending_server_requests: HashSet::new(),
            shutdown_requested: false,
            exit_requested: false,
        }
    }

    pub fn run<R: BufRead, W: Write>(&mut self, mut reader: R, mut writer: W) -> io::Result<()> {
        while !self.exit_requested {
            let Some(message) = read_message(&mut reader)? else {
                break;
            };
            for outgoing in self.handle_message(message) {
                write_message(&mut writer, &outgoing)?;
            }
        }
        Ok(())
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
                if let Some(target) =
                    compilation_target_from_config(params.get("initializationOptions"))
                {
                    self.compilation_target = target;
                }
                self.watched_files_dynamic_registration = params
                    .pointer("/capabilities/workspace/didChangeWatchedFiles/dynamicRegistration")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                id.map(|id| vec![response(id, initialize_result())])
                    .unwrap_or_default()
            }
            "initialized" => self.initialized(),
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
                self.exit_requested = true;
                Vec::new()
            }
            "textDocument/didOpen" => self.did_open(params),
            "textDocument/didChange" => self.did_change(params),
            "textDocument/didSave" => self.did_save(params),
            "textDocument/didClose" => self.did_close(params),
            "textDocument/semanticTokens/full" => self.respond(id, self.semantic_tokens(params)),
            "textDocument/hover" => self.respond(id, self.hover(params)),
            "textDocument/definition" => self.respond(id, self.definition(params)),
            "textDocument/typeDefinition" => self.respond(id, self.type_definition(params)),
            "textDocument/references" => self.respond(id, self.references(params)),
            "textDocument/documentHighlight" => self.respond(id, self.document_highlights(params)),
            "textDocument/foldingRange" => self.respond(id, self.folding_ranges(params)),
            "textDocument/selectionRange" => self.respond(id, self.selection_ranges(params)),
            "textDocument/documentLink" => self.respond(id, self.document_links(params)),
            "textDocument/completion" => self.respond(id, self.completion(params)),
            "textDocument/signatureHelp" => self.respond(id, self.signature_help(params)),
            "textDocument/inlayHint" => self.respond(id, self.inlay_hints(params)),
            "textDocument/prepareRename" => self.respond(id, self.prepare_rename(params)),
            "textDocument/rename" => self.respond(id, self.rename(params)),
            "textDocument/documentSymbol" => self.respond(id, self.document_symbols(params)),
            "textDocument/codeAction" => self.respond(id, self.code_actions(params)),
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
        self.documents.insert(uri.to_owned(), document);
        self.publish_all_diagnostics()
    }

    fn did_change(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let Some(document) = self.documents.get_mut(uri) else {
            return Vec::new();
        };

        let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
            return Vec::new();
        };
        if changes.is_empty() {
            return Vec::new();
        }

        if let Some(version) = params
            .pointer("/textDocument/version")
            .and_then(Value::as_i64)
        {
            document.version = version;
        }
        for change in changes {
            let Some(text) = change.get("text").and_then(Value::as_str) else {
                continue;
            };
            if let Some(range) = change.get("range") {
                let line_index = LineIndex::new(&document.text);
                let Some(start) = position_offset(&document.text, &line_index, range.get("start"))
                else {
                    continue;
                };
                let Some(end) = position_offset(&document.text, &line_index, range.get("end"))
                else {
                    continue;
                };
                if start <= end && end <= document.text.len() {
                    document.text.replace_range(start..end, text);
                }
            } else {
                document.text = text.to_owned();
            }
        }
        document.reparse(self.compilation_target);
        self.publish_all_diagnostics()
    }

    fn did_save(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        let Some(document) = self.documents.get_mut(uri) else {
            return Vec::new();
        };
        if let Some(text) = params.get("text").and_then(Value::as_str) {
            if document.text != text {
                document.text = text.to_owned();
                document.reparse(self.compilation_target);
            }
        }
        self.publish_all_diagnostics()
    }

    fn did_close(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.documents.remove(uri);
        let mut notifications = vec![notification(
            "textDocument/publishDiagnostics",
            json!({
                "uri": uri,
                "diagnostics": []
            }),
        )];
        notifications.extend(self.publish_all_diagnostics());
        notifications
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

    fn refresh_after_file_operation(&mut self) -> Vec<Value> {
        self.publish_all_diagnostics()
    }

    fn publish_all_diagnostics(&mut self) -> Vec<Value> {
        self.refresh_project_diagnostics();
        self.documents
            .values()
            .map(Document::publish_diagnostics)
            .collect()
    }

    fn refresh_project_diagnostics(&mut self) {
        let sources = self.project_sources();
        let mut diagnostics_by_path: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
        for diagnostic in tsp::project::check_modules_with_target(&sources, self.compilation_target)
        {
            diagnostics_by_path
                .entry(normalize_path(&diagnostic.path))
                .or_default()
                .push(diagnostic.diagnostic);
        }
        for document in self.documents.values_mut() {
            document.project_diagnostics = file_uri_path(&document.uri)
                .map(|path| normalize_path(&path))
                .and_then(|path| diagnostics_by_path.remove(&path))
                .unwrap_or_default();
        }
    }

    fn project_sources(&self) -> Vec<tsp::project::ProjectSource> {
        let mut open_by_path = HashMap::new();
        let mut pending = Vec::new();
        for document in self.documents.values() {
            let Some(path) = file_uri_path(&document.uri) else {
                continue;
            };
            let path = normalize_path(&path);
            open_by_path.insert(path.clone(), (document.uri.clone(), document.text.clone()));
            pending.push((path, document.uri.clone(), document.text.clone()));
        }

        let mut sources = BTreeMap::new();
        let mut visited = HashSet::new();
        while let Some((path, uri, text)) = pending.pop() {
            if !visited.insert(path.clone()) {
                continue;
            }
            sources.insert(path, text.clone());
            let Some((_, analysis)) = target_analysis(&text, self.compilation_target) else {
                continue;
            };
            for reference in analysis.module_references {
                let Some(candidates) = relative_module_candidates(&uri, &reference.source) else {
                    continue;
                };
                for candidate in candidates {
                    let Some(candidate_path) = file_uri_path(&candidate) else {
                        continue;
                    };
                    let candidate_path = normalize_path(&candidate_path);
                    if visited.contains(&candidate_path) || sources.contains_key(&candidate_path) {
                        continue;
                    }
                    if let Some((open_uri, open_text)) = open_by_path.get(&candidate_path) {
                        pending.push((candidate_path, open_uri.clone(), open_text.clone()));
                        continue;
                    }
                    if candidate_path.is_file() {
                        if let Ok(candidate_text) = std::fs::read_to_string(&candidate_path) {
                            pending.push((
                                candidate_path.clone(),
                                path_to_file_uri(&candidate_path),
                                candidate_text,
                            ));
                        }
                    }
                }
            }
        }

        sources
            .into_iter()
            .map(|(path, source)| tsp::project::ProjectSource::new(path, source))
            .collect()
    }

    fn semantic_tokens(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!({ "data": [] }));
        };
        Ok(document.semantic_tokens_json())
    }

    fn hover(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
        if let Some(specifier) = analysis::module_specifier_at(&document.analysis_source, offset) {
            if tsp::stdlib::is_std_specifier(&specifier.value) {
                return Ok(json!({
                    "contents": {
                        "kind": "markdown",
                        "value": std_module_markdown(&specifier.value)
                    },
                    "range": document.range_json(specifier.span)
                }));
            }
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        if let Some(info) = document
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.std_word_info(&word))
        {
            let value = if let (Some(enum_name), Some(enum_member)) =
                (info.enum_name.as_deref(), info.enum_member)
            {
                std_enum_member_markdown(&info.module, enum_name, &enum_member)
            } else if let Some(member) = info.ast_member.as_ref() {
                format!(
                    "method `{}.{}`\n\nReturn type: `{}`",
                    member.contract_name, member.signature, member.return_type
                )
            } else {
                match info.export {
                    Some(export) => std_export_markdown(&info.module, &export),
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
                    return Ok(json!({
                        "contents": {
                            "kind": "markdown",
                            "value": format!(
                                "{} `{}`\n\n```tsp\n{}\n```",
                                target.kind.label(),
                                target.name,
                                target.detail
                            )
                        },
                        "range": document.range_json(word.span)
                    }));
                }
            }
        }
        let Some(declaration) = document.declaration_for_word(&word) else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "contents": {
                "kind": "markdown",
                "value": format!(
                    "{} `{}`\n\n```tsp\n{}\n```",
                    declaration.kind.label(),
                    declaration.name,
                    declaration.detail
                )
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
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                return Ok(workspace
                    .definition_json(&occurrence)
                    .unwrap_or(Value::Null));
            }
        }
        let Some(declaration) = document.declaration_for_word(&word) else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "uri": document.uri,
            "range": document.range_json(declaration.span)
        }))
    }

    fn type_definition(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if document.is_quote_syntax(offset) {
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
            .and_then(|analysis| analysis.type_definition(&word))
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
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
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
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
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
        let highlights = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.analysis_source, target, true)
            .into_iter()
            .map(|span| {
                json!({
                    "range": document.range_json(span),
                    "kind": 1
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

    fn document_links(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let links = document
            .analysis
            .as_ref()
            .map(|analysis| {
                analysis
                    .module_references
                    .iter()
                    .map(|reference| {
                        let mut link = Map::new();
                        link.insert("range".to_owned(), document.range_json(reference.span));
                        if let Some(target) =
                            resolve_module_target(&document.uri, &reference.source)
                        {
                            link.insert("target".to_owned(), Value::String(target));
                        }
                        link.insert(
                            "tooltip".to_owned(),
                            Value::String(if reference.is_dynamic {
                                "Dynamic module reference".to_owned()
                            } else if reference.is_type_only {
                                "Type-only module reference".to_owned()
                            } else {
                                "Module reference".to_owned()
                            }),
                        );
                        Value::Object(link)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Ok(Value::Array(links))
    }

    fn completion(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!({"isIncomplete": false, "items": []}));
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(json!({"isIncomplete": false, "items": []}));
        };
        if document.is_quote_syntax(offset) {
            return Ok(json!({"isIncomplete": false, "items": []}));
        }
        let completion = document
            .analysis
            .clone()
            .map(|analysis| (document.analysis_source.clone(), analysis))
            .or_else(|| document.completion_analysis(offset, self.compilation_target));
        let completions = if let Some((analysis_source, completion_analysis)) = completion {
            let snapshot = SymbolSnapshot::new(
                document.uri.clone(),
                document.text.clone(),
                analysis_source.clone(),
                completion_analysis.clone(),
            );
            let workspace = self.semantic_workspace_with_override(Some(snapshot));
            workspace
                .snapshot(&document.uri)
                .and_then(|snapshot| {
                    workspace
                        .annotation_completions(snapshot, &analysis_source, offset)
                        .or_else(|| {
                            workspace.member_completions(snapshot, &analysis_source, offset)
                        })
                })
                .unwrap_or_else(|| completion_analysis.completions(&analysis_source, offset))
        } else {
            analysis::std_context_completions(&document.analysis_source, offset).unwrap_or_default()
        };
        let std_module_replacement = completions
            .iter()
            .any(|completion| completion.kind == 9 && completion.label.starts_with("std"))
            .then(|| analysis::module_specifier_at(&document.analysis_source, offset))
            .flatten()
            .map(|specifier| specifier.span);
        let items = completions
            .into_iter()
            .map(|completion| {
                let mut item = json!({
                    "label": completion.label,
                    "kind": completion.kind,
                    "detail": completion.detail
                });
                if completion.kind == 9 {
                    if let Some(span) = std_module_replacement {
                        item["textEdit"] = json!({
                            "range": document.range_json(span),
                            "newText": item["label"].clone()
                        });
                    }
                }
                item
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "isIncomplete": false,
            "items": items
        }))
    }

    fn signature_help(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
        let help = if let Some(analysis) = document.analysis.as_ref() {
            self.semantic_workspace()
                .signature_help(&document.uri, &document.analysis_source, analysis, offset)
                .or_else(|| analysis.signature_help(&document.analysis_source, offset))
        } else {
            let Some((recovered, source_file)) = analysis::parse_recovering(&document.text, offset)
            else {
                return Ok(Value::Null);
            };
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
        };
        let Some(help) = help else {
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

    fn inlay_hints(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(json!([]));
        };
        let Some(analysis) = document.analysis.as_ref() else {
            return Ok(json!([]));
        };
        let Some(range) = params.get("range") else {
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
        hints.sort_by_key(|hint| {
            hint.pointer("/position/line")
                .and_then(Value::as_u64)
                .zip(hint.pointer("/position/character").and_then(Value::as_u64))
        });
        Ok(Value::Array(hints))
    }

    fn prepare_rename(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
        let Some(word) = document.navigation_word_at(offset) else {
            return Ok(Value::Null);
        };
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                let placeholder = occurrence.rename_placeholder();
                if !occurrence.renamable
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
        if document.is_quote_syntax(offset) {
            return Ok(Value::Null);
        }
        let workspace = self.semantic_workspace();
        if let Some(snapshot) = workspace.snapshot(&document.uri) {
            if let Some(occurrence) = workspace.occurrence_at(snapshot, offset) {
                if !occurrence.renamable {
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
        for diagnostic in diagnostics {
            let Some(code) = diagnostic.get("code").and_then(Value::as_str) else {
                continue;
            };
            let Some(offset) = range_offset(
                document,
                diagnostic.get("range").and_then(|range| range.get("start")),
            ) else {
                continue;
            };
            let Some(fix) = std_import_fix(&document.text, offset, code) else {
                continue;
            };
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
        Ok(Value::Array(actions))
    }

    fn semantic_workspace(&self) -> SemanticWorkspace {
        self.semantic_workspace_with_override(None)
    }

    fn semantic_workspace_with_override(
        &self,
        override_snapshot: Option<SymbolSnapshot>,
    ) -> SemanticWorkspace {
        let mut workspace = SemanticWorkspace::default();
        for document in self.documents.values() {
            let canonical = canonical_uri(&document.uri);
            workspace.open_uris.insert(canonical.clone());
            if let Some(snapshot) = SymbolSnapshot::from_document(document) {
                workspace.snapshots.insert(snapshot.uri.clone(), snapshot);
            }
        }
        if let Some(snapshot) = override_snapshot {
            workspace.open_uris.insert(canonical_uri(&snapshot.uri));
            workspace.snapshots.insert(snapshot.uri.clone(), snapshot);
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
                    if !path.is_file() {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let Some((analysis_source, analysis)) =
                        target_analysis(&text, self.compilation_target)
                    else {
                        continue;
                    };
                    let snapshot = SymbolSnapshot::new(
                        path_to_file_uri(&path),
                        text,
                        analysis_source,
                        analysis,
                    );
                    let snapshot_uri = snapshot.uri.clone();
                    workspace.snapshots.insert(snapshot_uri.clone(), snapshot);
                    pending.push(snapshot_uri);
                    break;
                }
            }
        }
        workspace
    }

    fn document_for_params(&self, params: &Value) -> Option<&Document> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        self.documents.get(uri)
    }
}

pub fn run_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    Server::new().run(stdin.lock(), stdout.lock())
}

#[derive(Debug, Clone)]
struct Document {
    uri: String,
    version: i64,
    text: String,
    line_index: LineIndex,
    analysis: Option<Analysis>,
    analysis_source: String,
    diagnostics: Vec<(Diagnostic, CheckPhase)>,
    project_diagnostics: Vec<Diagnostic>,
}

impl Document {
    fn new(uri: String, version: i64, text: String, target: CompilationTarget) -> Self {
        let line_index = LineIndex::new(&text);
        let analysis_source = text.clone();
        let mut document = Self {
            uri,
            version,
            text,
            line_index,
            analysis: None,
            analysis_source,
            diagnostics: Vec::new(),
            project_diagnostics: Vec::new(),
        };
        document.reparse(target);
        document
    }

    fn reparse(&mut self, target: CompilationTarget) {
        self.line_index = LineIndex::new(&self.text);
        self.analysis = None;
        self.analysis_source.clone_from(&self.text);
        let result = check_with_target(&self.text, target);
        let has_parse_error = result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.phase == CheckPhase::Parse);
        self.diagnostics = result
            .diagnostics
            .into_iter()
            .map(|diagnostic| (diagnostic.diagnostic, diagnostic.phase))
            .collect();
        if !has_parse_error {
            if let Some((analysis_source, analysis)) = target_analysis(&self.text, target) {
                self.analysis_source = analysis_source;
                self.analysis = Some(analysis);
            }
        }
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
        let source_file = tsp::parse(&recovered).ok()?;
        let filtered = filter_source_file(&source_file, target);
        let analysis_source = filtered.masked_source(&recovered);
        Some((
            analysis_source.clone(),
            Analysis::new(&analysis_source, &filtered.source_file),
        ))
    }

    fn publish_diagnostics(&self) -> Value {
        let mut diagnostics = self
            .diagnostics
            .iter()
            .map(|(diagnostic, phase)| {
                json!({
                    "range": self.range_json(diagnostic.span),
                    "severity": 1,
                    "source": "tsp",
                    "message": diagnostic.message,
                    "code": diagnostic
                        .code
                        .as_deref()
                        .unwrap_or_else(|| phase.fallback_code()),
                    "data": {
                        "phase": phase.label()
                    }
                })
            })
            .collect::<Vec<_>>();
        diagnostics.extend(self.project_diagnostics.iter().map(|diagnostic| {
            json!({
                "range": self.range_json(diagnostic.span),
                "severity": 1,
                "source": "tsp",
                "message": diagnostic.message,
                "code": diagnostic
                    .code
                    .as_deref()
                    .unwrap_or("module-error"),
                "data": {
                    "phase": "project"
                }
            })
        }));
        notification(
            "textDocument/publishDiagnostics",
            json!({
                "uri": self.uri,
                "version": self.version,
                "diagnostics": diagnostics
            }),
        )
    }

    fn offset(&self, params: &Value) -> Option<usize> {
        let position = params.get("position")?;
        let line = position.get("line")?.as_u64()? as usize;
        let character = position.get("character")?.as_u64()? as usize;
        Some(self.line_index.offset(&self.text, line, character))
    }

    fn target_at(&self, offset: usize) -> Option<usize> {
        let word = self.navigation_word_at(offset)?;
        self.analysis.as_ref()?.resolve_word(&word)
    }

    fn is_quote_syntax(&self, offset: usize) -> bool {
        self.analysis
            .as_ref()
            .is_some_and(|analysis| analysis.is_quote_syntax(offset))
    }

    fn navigation_word_at(&self, offset: usize) -> Option<analysis::Word> {
        self.analysis
            .as_ref()?
            .navigation_word_at(&self.analysis_source, offset)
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

    fn semantic_tokens_json(&self) -> Value {
        let Some(analysis) = &self.analysis else {
            return json!({ "data": [] });
        };

        let mut data = Vec::new();
        let mut previous_line = 0;
        let mut previous_character = 0;
        for token in analysis.semantic_tokens(&self.analysis_source) {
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
struct SymbolSnapshot {
    uri: String,
    text: String,
    line_index: LineIndex,
    analysis: Analysis,
    words: Vec<analysis::Word>,
}

impl SymbolSnapshot {
    fn new(uri: String, text: String, words_source: String, analysis: Analysis) -> Self {
        let line_index = LineIndex::new(&text);
        let words = analysis.navigation_words(&words_source);
        Self {
            uri,
            text,
            line_index,
            analysis,
            words,
        }
    }

    fn from_document(document: &Document) -> Option<Self> {
        Some(Self::new(
            document.uri.clone(),
            document.text.clone(),
            document.analysis_source.clone(),
            document.analysis.clone()?,
        ))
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
        self.words.iter().find(|word| {
            (word.span.start <= offset && offset < word.span.end)
                || (word.span.end == offset && word.span.start < offset)
        })
    }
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
    Module { key: String, uri: String },
}

impl SemanticTarget {
    fn key(&self) -> &str {
        match self {
            Self::Declaration(target) => &target.key,
            Self::Module { key, .. } => key,
        }
    }

    fn declaration(&self) -> Option<&DeclarationTarget> {
        match self {
            Self::Declaration(target) => Some(target),
            Self::Module { .. } => None,
        }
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
struct SemanticWorkspace {
    snapshots: HashMap<String, SymbolSnapshot>,
    open_uris: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TypeTarget {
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

impl SemanticWorkspace {
    fn snapshot(&self, uri: &str) -> Option<&SymbolSnapshot> {
        self.snapshots.get(uri).or_else(|| {
            let canonical = canonical_uri(uri);
            self.snapshots
                .values()
                .find(|snapshot| canonical_uri(&snapshot.uri) == canonical)
        })
    }

    fn snapshot_uri_for_canonical(&self, canonical: &str) -> Option<String> {
        self.snapshots
            .keys()
            .find(|uri| canonical_uri(uri) == canonical)
            .cloned()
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
                let SemanticTarget::Declaration(target) = resolution.target? else {
                    return None;
                };
                let target_snapshot = self.snapshot(&target.uri)?;
                let target_index = target_snapshot
                    .analysis
                    .declarations
                    .iter()
                    .position(|candidate| candidate.span == target.span)?;
                return self.type_target_for_declaration(&target.uri, target_index, seen);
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
        let Some(reference) = analysis::TypeReference::parse(name) else {
            return Vec::new();
        };
        if matches!(reference.name.as_str(), "Intersection" | "Union") {
            return reference
                .arguments
                .iter()
                .flat_map(|argument| {
                    self.resolve_type_targets_from_name(snapshot, &argument.render(), offset, seen)
                })
                .collect();
        }

        let Some(declaration_index) = snapshot
            .analysis
            .resolve_type_declaration(&reference.name, offset)
        else {
            return Vec::new();
        };
        let Some(source_declaration) = snapshot.analysis.declarations.get(declaration_index) else {
            return Vec::new();
        };
        if source_declaration.kind == analysis::SymbolKind::TypeAlias {
            let Some(alias_target) = source_declaration.alias_target.as_deref() else {
                return Vec::new();
            };
            return self.resolve_type_targets_from_name(snapshot, alias_target, offset, seen);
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
        let mut members = Vec::new();
        for (declaration_index, declaration) in snapshot.analysis.declarations.iter().enumerate() {
            if !declaration.member
                || declaration.container.as_deref() != Some(class_declaration.name.as_str())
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
                detail: declaration.detail.clone(),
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
        let module_uri = self.resolve_module_uri(&snapshot.uri, module_source)?;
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
        let receiver = receiver?;
        let receiver_target = self.resolve_receiver_target(snapshot, offset, &receiver)?;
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

    fn member_target_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
        offset: usize,
    ) -> Option<SemanticTarget> {
        if !word.member {
            return None;
        }
        let receiver = word.receiver.as_deref()?;
        let receiver_target = self.resolve_receiver_target(snapshot, offset, receiver)?;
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

    fn import_occurrence_for_word(
        &self,
        snapshot: &SymbolSnapshot,
        word: &analysis::Word,
    ) -> Option<SemanticOccurrence> {
        for (index, declaration) in snapshot.analysis.declarations.iter().enumerate() {
            if declaration.import_source.is_none() {
                continue;
            }
            if declaration.span == word.span {
                return self.import_declaration_occurrence(snapshot, index, word);
            }
            if declaration.import_kind == Some(analysis::ImportKind::Named)
                && import_source_span(snapshot, declaration) == Some(word.span)
            {
                let resolution = self.resolve_import_target(snapshot, declaration);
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
                    role: OccurrenceRole::ImportSource,
                });
            }
        }
        None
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
        for binding in &snapshot.analysis.exports {
            if binding.name == "*" && binding.module_source.is_some() {
                continue;
            }
            if binding.span == word.span {
                let resolution = self.lookup_export(&snapshot.uri, &binding.name);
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
                    role: OccurrenceRole::ExportAlias,
                });
            }

            let source_span = export_source_span(snapshot, binding);
            if source_span.is_some_and(|span| span != binding.span && span == word.span) {
                let source_span = source_span?;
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
        }
        None
    }

    fn resolve_export_source_target(
        &self,
        snapshot: &SymbolSnapshot,
        binding: &analysis::ExportBinding,
        source_span: Span,
    ) -> ExportResolution {
        if let Some(module_source) = binding.module_source.as_deref() {
            let Some(module_uri) = self.resolve_module_uri(&snapshot.uri, module_source) else {
                return ExportResolution::default();
            };
            if let Some(imported_name) = binding.imported_name.as_deref() {
                return self.lookup_export(&module_uri, imported_name);
            }
            return ExportResolution {
                target: Some(module_target(&module_uri)),
                ambiguous: false,
            };
        }
        if let Some(index) = binding.declaration_index {
            return self.resolve_declaration_target_resolution(snapshot, index);
        }
        let Some(word) = snapshot.word_at(source_span.start) else {
            return ExportResolution::default();
        };
        let Some(index) = snapshot.analysis.resolve_word(word) else {
            return ExportResolution::default();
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
        let receiver = word.receiver.as_deref()?;
        let segments = receiver
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        let first = *segments.first()?;
        let receiver_index = snapshot
            .analysis
            .resolve_name(first, word.span.start, false, None)?;
        let receiver_declaration = snapshot.analysis.declarations.get(receiver_index)?;
        if receiver_declaration.import_kind != Some(analysis::ImportKind::Namespace) {
            return None;
        }
        let module_source = receiver_declaration.import_source.as_deref()?;
        let mut module_uri = self.resolve_module_uri(&snapshot.uri, module_source)?;
        for segment in &segments[1..] {
            let resolution = self.lookup_export(&module_uri, segment);
            if resolution.ambiguous {
                return None;
            }
            match resolution.target? {
                SemanticTarget::Module { uri, .. } => module_uri = uri,
                SemanticTarget::Declaration(_) => return None,
            }
        }
        let resolution = self.lookup_export(&module_uri, &word.text);
        if resolution.ambiguous {
            return None;
        }
        resolution.target
    }

    fn resolve_import_target(
        &self,
        snapshot: &SymbolSnapshot,
        declaration: &analysis::Declaration,
    ) -> ExportResolution {
        let Some(module_source) = declaration.import_source.as_deref() else {
            return ExportResolution::default();
        };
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
            detail: declaration.detail.clone(),
        }))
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
            let Some(module_uri) = self.resolve_module_uri(&snapshot.uri, module_source) else {
                continue;
            };
            let resolution = self.lookup_export_inner(&module_uri, name, seen);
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
            let Some(module_uri) = self.resolve_module_uri(&snapshot.uri, module_source) else {
                return ExportResolution::default();
            };
            if let Some(imported_name) = binding.imported_name.as_deref() {
                return self.lookup_export_inner(&module_uri, imported_name, seen);
            }
            if binding.name != "*" {
                return ExportResolution {
                    target: Some(module_target(&module_uri)),
                    ambiguous: false,
                };
            }
            return ExportResolution::default();
        }
        if let Some(index) = binding.declaration_index {
            return self.resolve_declaration_target_resolution(snapshot, index);
        }
        ExportResolution::default()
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
            return Some(self.collect_matching(|candidate| {
                candidate.binding_key.as_deref() == Some(binding_key)
            }));
        }
        let logical_key = occurrence.logical.as_ref()?.key().to_owned();
        Some(self.collect_matching(|candidate| {
            candidate
                .logical
                .as_ref()
                .is_some_and(|target| target.key() == logical_key)
        }))
    }

    fn collect_matching(
        &self,
        matches: impl Fn(&SemanticOccurrence) -> bool,
    ) -> Vec<SemanticOccurrence> {
        let mut occurrences = Vec::new();
        for snapshot in self.snapshots.values() {
            for word in &snapshot.words {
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
                Some(json!({
                    "range": snapshot.range_json(candidate.span),
                    "kind": 1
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
            .filter(|candidate| candidate.renamable)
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

fn canonical_uri(uri: &str) -> String {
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
    with_tsp.push(".tsp");
    let with_tsp = PathBuf::from(with_tsp);
    let index = path.join("index.tsp");

    let mut candidates = Vec::new();
    for candidate in [path, with_tsp, index] {
        let uri = path_to_file_uri(&candidate);
        if !candidates.contains(&uri) {
            candidates.push(uri);
        }
    }
    Some(candidates)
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
        let segment_words = words
            .iter()
            .filter(|word| word.span.start >= segment_start && word.span.end <= segment_end)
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
    for word in words.iter().rev() {
        if word.text != "export" || word.span.end > marker.start {
            continue;
        }
        let between = text
            .get(word.span.end.min(text.len())..marker.start.min(text.len()))
            .unwrap_or("");
        if !between.contains(';') {
            start = word.span.start;
            break;
        }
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

fn position_offset(text: &str, line_index: &LineIndex, position: Option<&Value>) -> Option<usize> {
    let position = position?;
    let line = usize::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = usize::try_from(position.get("character")?.as_u64()?).ok()?;
    Some(line_index.offset(text, line, character))
}

fn std_export_markdown(module: &str, export: &tsp::stdlib::StdExport) -> String {
    if module == "std/ast" {
        if let Some((signature, return_type)) = analysis::ast_function(export.name) {
            return format!(
                "standard library function `{signature}`\n\nReturn type: `{return_type}`"
            );
        }
        if let Some(description) = analysis::ast_contract_description(export.name) {
            return format!("standard library type `{}`\n\n{description}", export.name);
        }
    }
    format!(
        "standard library {} export `{}`\n\nModule: `{module}`",
        analysis::std_export_kind_label(export),
        export.name
    )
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
        tsp::stdlib::StdEnumMemberKind::Transparent => member
            .type_name
            .map(|type_name| format!(" = {type_name}"))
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

fn resolve_module_target(from_uri: &str, specifier: &str) -> Option<String> {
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
    with_tsp.push(".tsp");
    let with_tsp = PathBuf::from(with_tsp);
    let index = path.join("index.tsp");
    let target = if path.is_file() {
        path.clone()
    } else if with_tsp.is_file() {
        with_tsp.clone()
    } else if index.is_file() {
        index
    } else if path.extension().is_some() {
        path
    } else {
        with_tsp
    };
    Some(path_to_file_uri(&target))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathUriStyle {
    Posix,
    Windows,
}

impl PathUriStyle {
    fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Posix
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileUriPath {
    Local(String),
    WindowsDrive {
        drive: char,
        path: String,
    },
    Unc {
        server: String,
        share: String,
        path: String,
    },
}

impl FileUriPath {
    fn to_path_string(&self, style: PathUriStyle) -> String {
        match (self, style) {
            (Self::Local(path), PathUriStyle::Posix) => path.clone(),
            (Self::Local(path), PathUriStyle::Windows) => path.replace('/', "\\"),
            (Self::WindowsDrive { drive, path }, PathUriStyle::Posix) => {
                format!("{drive}:{path}")
            }
            (Self::WindowsDrive { drive, path }, PathUriStyle::Windows) => {
                let path = if path.is_empty() {
                    "\\".to_owned()
                } else {
                    path.replace('/', "\\")
                };
                format!("{drive}:{path}")
            }
            (
                Self::Unc {
                    server,
                    share,
                    path,
                },
                PathUriStyle::Posix,
            ) => format!("//{server}/{share}{path}"),
            (
                Self::Unc {
                    server,
                    share,
                    path,
                },
                PathUriStyle::Windows,
            ) => format!(r"\\{server}\{share}{}", path.replace('/', "\\")),
        }
    }
}

fn file_uri_path(uri: &str) -> Option<PathBuf> {
    file_uri_path_for_style(uri, PathUriStyle::native())
}

fn file_uri_path_for_style(uri: &str, style: PathUriStyle) -> Option<PathBuf> {
    Some(PathBuf::from(parse_file_uri(uri)?.to_path_string(style)))
}

fn parse_file_uri(uri: &str) -> Option<FileUriPath> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let rest = rest.split(['?', '#']).next()?;
    let (authority, path) = if let Some(path) = rest.strip_prefix('/') {
        ("", format!("/{path}"))
    } else if let Some((authority, path)) = rest.split_once('/') {
        (authority, format!("/{path}"))
    } else {
        (rest, String::new())
    };
    if path.is_empty() {
        return None;
    }

    let authority = percent_decode(authority)?;
    let path = percent_decode(&path)?;
    if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
        let candidate = path.strip_prefix('/').unwrap_or(&path);
        let drive_path = if windows_drive(candidate).is_some() {
            candidate.replace('\\', "/")
        } else {
            path.clone()
        };
        if let Some((drive, path)) = windows_drive(&drive_path) {
            return Some(FileUriPath::WindowsDrive {
                drive,
                path: path.to_owned(),
            });
        }
        if !path.starts_with('/') {
            return None;
        }
        return Some(FileUriPath::Local(path));
    }

    let path = path.replace('\\', "/");
    let share_path = path.strip_prefix('/')?;
    let (share, path) = share_path
        .split_once('/')
        .map_or((share_path, ""), |(share, path)| (share, path));
    if share.is_empty() {
        return None;
    }
    Some(FileUriPath::Unc {
        server: authority,
        share: share.to_owned(),
        path: if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        },
    })
}

fn windows_drive(path: &str) -> Option<(char, &str)> {
    let bytes = path.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let rest = &path[2..];
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') {
        Some((bytes[0] as char, rest))
    } else {
        None
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_digit(*bytes.get(index + 1)?)?;
            let low = hex_digit(*bytes.get(index + 2)?)?;
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn path_to_file_uri(path: &Path) -> String {
    path_to_file_uri_with_style(path, PathUriStyle::native())
}

fn path_to_file_uri_with_style(path: &Path, style: PathUriStyle) -> String {
    match style {
        PathUriStyle::Posix => posix_path_to_file_uri(&path.to_string_lossy()),
        PathUriStyle::Windows => windows_path_to_file_uri(&path.to_string_lossy()),
    }
}

fn posix_path_to_file_uri(path: &str) -> String {
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    format!("file://{}", percent_encode_path(&path))
}

fn windows_path_to_file_uri(path: &str) -> String {
    let mut path = path.replace('\\', "/");
    if let Some(unc) = path.strip_prefix("//") {
        if let Some((server, rest)) = unc.split_once('/') {
            let (share, tail) = rest.split_once('/').unwrap_or((rest, ""));
            if !server.is_empty() && !share.is_empty() {
                let mut uri = format!("file://{}", percent_encode_authority(server));
                uri.push('/');
                uri.push_str(&percent_encode_path(share));
                if !tail.is_empty() {
                    uri.push('/');
                    uri.push_str(&percent_encode_path(tail));
                }
                return uri;
            }
        }
    }

    if path.starts_with('/') && windows_drive(&path[1..]).is_some() {
        path.remove(0);
    }
    if let Some((drive, rest)) = windows_drive(&path) {
        let path = if rest.is_empty() {
            format!("/{drive}:/")
        } else {
            format!("/{drive}:{rest}")
        };
        return format!("file://{}", percent_encode_path(&path));
    }

    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    format!("file://{}", percent_encode_path(&path))
}

fn percent_encode_path(value: &str) -> String {
    percent_encode(value, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
    })
}

fn percent_encode_authority(value: &str) -> String {
    percent_encode(value, |byte| {
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'[' | b']' | b':')
    })
}

fn percent_encode(value: &str, allowed: impl Fn(u8) -> bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if allowed(byte) {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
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
            "typeDefinitionProvider": true,
            "referencesProvider": true,
            "documentHighlightProvider": true,
            "foldingRangeProvider": true,
            "selectionRangeProvider": true,
            "documentLinkProvider": {
                "resolveProvider": false
            },
            "completionProvider": {
                "triggerCharacters": ["@", ".", "?"]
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
                "range": false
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

fn std_import_fix(source: &str, offset: usize, code: &str) -> Option<StdImportFix> {
    let source_file = tsp::parse_syntax(source).ok()?;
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
                Some(StdImportFix {
                    title: "Remove `type` from standard library import".to_owned(),
                    span: keyword_prefix_span(source, import.span.start, first_binding, "type")?,
                    new_text: String::new(),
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
    let mut candidates = tsp::stdlib::module_exports(module)?
        .iter()
        .map(|export| (export.name, levenshtein(missing, export.name)))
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
                    "range": snapshot.range_json(symbol.span)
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
    use super::{
        file_uri_path, file_uri_path_for_style, path_to_file_uri, path_to_file_uri_with_style,
        resolve_module_target, PathUriStyle, Server,
    };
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
            Some(&json!(["@", ".", "?"]))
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

        let source = r#"
@Platform(PlatformTarget.Windows)
import { missing } from "./missing"

@Platform(PlatformTarget.Windows)
function platformName(): Number {
  return "windows"
}

@Platform(PlatformTarget.Linux)
function platformName(): Number {
  return 1
}

platformName()
"#;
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

        let source = r#"@Platform(PlatformTarget.Windows)
import { missing } from "./missing"

@Evaluation(EvaluationTarget.CompileTime)
import { compileOnly } from "./compile-only"

@Platform(PlatformTarget.Windows)
function native(): Number {
  const windowsOnly = 1
  return windowsOnly
}

@Platform(PlatformTarget.Linux)
function native(): Number {
  const linuxOnly = 2
  return linuxOnly
}

native()
const selected = native
"#;
        let uri = "file:///target-e2e.tsp";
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
function customAnnotated(): Number {
  return 1
}

customAnnotated()
"#;
        let uri = "file:///shadowed-target-annotation.tsp";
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
        let source = "class Box {\n  value: Number;\n  value: String;\n}\n";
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
    fn clears_analysis_after_a_parse_failure() {
        let mut server = Server::new();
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
            "type Value = Number;\n",
            "const first: Value = 1;\n",
            "const second: Value = first;\n",
        );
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
        assert_eq!(
            links[0].pointer("/result/0/range/start"),
            Some(&json!({"line": 0, "character": 22}))
        );
        assert_eq!(
            links[0].pointer("/result/0/target"),
            Some(&json!("file:///types.tsp"))
        );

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
        assert_eq!(
            resolve_module_target("file:///workspace/src/main.tsp", "../shared/types"),
            Some("file:///workspace/shared/types.tsp".to_owned())
        );

        let mut server = Server::new();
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
        let quoted = "\"./😀/types\"";
        let quote_start = source.find(quoted).unwrap();
        let (start_line, start_character) = position_of(source, quote_start);
        let (end_line, end_character) = position_of(source, quote_start + quoted.len());
        assert_eq!(
            links[0].pointer("/result/0/range"),
            Some(&json!({
                "start": {"line": start_line, "character": start_character},
                "end": {"line": end_line, "character": end_character}
            }))
        );
        assert_eq!(
            links[0].pointer("/result/0/target"),
            Some(&json!("file:///workspace/%F0%9F%98%80/types.tsp"))
        );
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
                value.contains("standard library type and value export `Array`")
                    && value.contains("std/collections")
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
            .is_some_and(|value| value.contains("export `Array`")));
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
            .is_some_and(|value| {
                value.contains("standard library module `std/collections`")
                    && value.contains("`Array`")
            }));

        let source = "import { Value } from \"./types\";\nconst copy = Value;\n";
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
    fn completes_std_imports_namespace_members_and_module_specifiers() {
        let mut server = Server::new();
        let source = "import {  } from \"std\";\n";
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
            item.get("label") == Some(&json!("Number")) && item.get("kind") == Some(&json!(7))
        }));
        assert!(!items
            .iter()
            .any(|item| item.get("label") == Some(&json!("Array"))));

        let source = "import { Value } from \"std\";\n";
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
            "export default function create(): Number { return answer; }\n",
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
            "export const shared = 1;\nexport default function first(): Number { return shared; }\n",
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
            .is_some_and(|value| value.contains("standard library module `std/collections`")));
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
            .is_some_and(|value| value.contains("standard library module `std/ast`")));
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
            .is_some_and(|value| value.contains("standard library module `std/async`")));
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
            "  age: Number;\n",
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
            "function compute(limit: Number) {\n",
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
            "  inherited: Number = 0;\n",
            "  private baseSecret: Number = 1;\n",
            "  protected baseGuarded: Number = 2;\n",
            "  static baseStatic: Number = 3;\n",
            "  static baseHidden(): void {}\n",
            "  protected static baseGuardedStatic: Number = 4;\n",
            "  private static basePrivate(): void {}\n",
            "}\n",
            "class Derived extends Base {\n",
            "  own: String = \"\";\n",
            "  private secret: Number = 5;\n",
            "  protected guarded: Number = 6;\n",
            "  static ownStatic: Number = 7;\n",
            "  private static hidden(): void {}\n",
            "  static make(): Derived { return new Derived() }\n",
            "  read(): Number {\n",
            "    return this.__complete;\n",
            "  }\n",
            "  write(): Number {\n",
            "    return super.__complete;\n",
            "  }\n",
            "  static readStatic(): Number {\n",
            "    return this.__complete;\n",
            "  }\n",
            "  static readSuper(): Number {\n",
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
            "  field: Number = 1;\n",
            "  method(): Number { return this.field; }\n",
            "  private hidden: Number = 2;\n",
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
    fn selects_overloads_by_argument_type() {
        let numeric = concat!(
            "function pick(value: String): String { return value }\n",
            "function pick(value: Number): Number { return value }\n",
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
            "function pick(value: Number): Number { return value }\n",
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
        for (needle, occurrence) in [
            ("answer", 0),
            ("named", 0),
            ("answer", 1),
            ("answer", 2),
            ("named", 1),
        ] {
            let offset = nth_offset(main_text, needle, occurrence);
            let (line, character) = position_of(main_text, offset);
            assert!(
                highlights.iter().any(|highlight| {
                    highlight.pointer("/range/start/line") == Some(&json!(line))
                        && highlight.pointer("/range/start/character") == Some(&json!(character))
                        && highlight.pointer("/kind") == Some(&json!(1))
                }),
                "missing highlight for {needle} #{occurrence}"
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
            "  age: Number;\n",
            "}\n",
            "@Transparent\n",
            "interface Both<A, B> extends A, B {}\n",
            "function inspect(both: Intersection<Named, Aged>, generic: Both<Named, Aged>): String {\n",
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
            "let explicit: Number = 1;\n",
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
        assert_eq!(labels, [": Number", ": String", ": Number"]);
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
    fn excludes_quote_syntax_from_navigation_but_serves_interpolations() {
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
        for (id, method) in [
            (70, "textDocument/hover"),
            (71, "textDocument/definition"),
            (72, "textDocument/references"),
            (73, "textDocument/documentHighlight"),
            (74, "textDocument/prepareRename"),
        ] {
            assert_eq!(
                language_request_at(&mut server, id, method, uri, source, plain_offset)
                    .get("result"),
                Some(&Value::Null),
                "{method}"
            );
        }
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
        assert_eq!(rename[0].pointer("/result"), Some(&Value::Null));
        assert!(completion_labels_at(
            &mut server,
            uri,
            source,
            plain_offset + "PlainOnly".len(),
            76
        )
        .is_empty());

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
            1,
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
    fn reports_annotations_and_macros_with_distinct_symbol_identities() {
        let source = concat!(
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
            source.find("@Marker").unwrap() + 1,
        );
        assert!(marker_hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("annotation `Marker`")));
        let rewrite_hover = language_request_at(
            &mut server,
            85,
            "textDocument/hover",
            uri,
            source,
            source.find("@Rewrite").unwrap() + 1,
        );
        assert!(rewrite_hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .is_some_and(|value| value.contains("macro `Rewrite`")));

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
            "Transparent",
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
                value.contains("MacroContext.report(diagnostic: Diagnostic): void")
                    && value.contains("Diagnostic")
            }));

        for (id, marker, expected) in [
            (92, "useMacroContext(", "useMacroContext(): MacroContext"),
            (
                93,
                "context.report(",
                "MacroContext.report(diagnostic: Diagnostic): void",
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
            "export function greet(name: String, times?: Number): void { return }\n",
            "export function pick(value: String): String { return value }\n",
            "export function pick(value: Number): Number { return value }\n",
            "export class User {\n",
            "  constructor(name: String, age?: Number) {}\n",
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
            Some("function greet(name: String, times?: Number): void")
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
            .is_some_and(|label| label.contains("new User(name: String, age?: Number)")));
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
            Some("function greet(name: String, times?: Number): void")
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn links_literal_dynamic_imports_and_indexes_their_dependencies() {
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
        open_document(&mut server, &main_uri, main_text);

        let links = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 97,
            "method": "textDocument/documentLink",
            "params": {
                "textDocument": {"uri": main_uri}
            }
        }));
        let links = links[0]
            .pointer("/result")
            .and_then(Value::as_array)
            .expect("document links");
        assert_eq!(links.len(), 1, "{links:?}");
        assert_eq!(
            links[0].pointer("/tooltip"),
            Some(&json!("Dynamic module reference"))
        );
        assert_eq!(
            links[0].pointer("/target").and_then(Value::as_str),
            Some(lazy_uri.as_str())
        );

        let symbols = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 98,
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

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn offers_std_import_quick_fixes_with_minimal_ranges() {
        let source = concat!(
            "import { TypeNode } from \"std/ast\"\n",
            "import type { useMacroContext } from \"std/ast\"\n",
            "import { TypeChekcer } from \"std/ast\"\n",
            "import { ArchExpression } from \"std/ast\"\n",
            "import { type setTimeout } from \"std/async\"\n",
            "const marker = 1\n",
        );
        let uri = "file:///quick-fixes.tsp";
        let mut server = Server::new();
        open_document(&mut server, uri, source);

        let diagnostics = [
            ("std-type-only-import", "TypeNode"),
            ("std-value-only-type-import", "useMacroContext"),
            ("std-value-only-type-import", "setTimeout"),
            ("unknown-std-export", "TypeChekcer"),
            ("unknown-std-export", "ArchExpression"),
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
        assert_eq!(actions.len(), 4, "{actions:?}");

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
        let inline_type_start = source.find("type setTimeout").unwrap();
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
