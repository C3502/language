use crate::analysis::{self, Analysis, OutlineSymbol};
use crate::protocol::{error_response, notification, read_message, response, write_message};
use crate::text::LineIndex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use tsp::{parse_syntax, resolve, validate_source, CheckPhase, Diagnostic, Span};
use unicode_ident::{is_xid_continue, is_xid_start};

pub struct Server {
    documents: HashMap<String, Document>,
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
            "initialize" => id
                .map(|id| vec![response(id, initialize_result())])
                .unwrap_or_default(),
            "initialized" => Vec::new(),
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
            "textDocument/hover" => self.respond(id, self.hover(params)),
            "textDocument/definition" => self.respond(id, self.definition(params)),
            "textDocument/references" => self.respond(id, self.references(params)),
            "textDocument/documentHighlight" => self.respond(id, self.document_highlights(params)),
            "textDocument/foldingRange" => self.respond(id, self.folding_ranges(params)),
            "textDocument/selectionRange" => self.respond(id, self.selection_ranges(params)),
            "textDocument/documentLink" => self.respond(id, self.document_links(params)),
            "textDocument/completion" => self.respond(id, self.completion(params)),
            "textDocument/signatureHelp" => self.respond(id, self.signature_help(params)),
            "textDocument/prepareRename" => self.respond(id, self.prepare_rename(params)),
            "textDocument/rename" => self.respond(id, self.rename(params)),
            "textDocument/documentSymbol" => self.respond(id, self.document_symbols(params)),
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
        let document = Document::new(uri.to_owned(), version, text.to_owned());
        let diagnostics = document.publish_diagnostics();
        self.documents.insert(uri.to_owned(), document);
        vec![diagnostics]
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
                let Some(start) = range_offset(document, range.get("start")) else {
                    continue;
                };
                let Some(end) = range_offset(document, range.get("end")) else {
                    continue;
                };
                if start <= end && end <= document.text.len() {
                    document.text.replace_range(start..end, text);
                }
            } else {
                document.text = text.to_owned();
            }
        }
        document.reparse();
        vec![document.publish_diagnostics()]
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
                document.reparse();
            }
        }
        vec![document.publish_diagnostics()]
    }

    fn did_close(&mut self, params: Value) -> Vec<Value> {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return Vec::new();
        };
        self.documents.remove(uri);
        vec![notification(
            "textDocument/publishDiagnostics",
            json!({
                "uri": uri,
                "diagnostics": []
            }),
        )]
    }

    fn hover(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(word) = analysis::word_at(&document.text, offset) else {
            return Ok(Value::Null);
        };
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
            "range": document.range_json(declaration.span)
        }))
    }

    fn definition(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(word) = analysis::word_at(&document.text, offset) else {
            return Ok(Value::Null);
        };
        let Some(declaration) = document.declaration_for_word(&word) else {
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
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let include_declaration = params
            .pointer("/context/includeDeclaration")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let locations = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.text, target, include_declaration)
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
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let highlights = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.text, target, true)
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
                        json!({
                            "range": document.range_json(reference.span),
                            "tooltip": if reference.is_type_only {
                                "Type-only module reference"
                            } else {
                                "Module reference"
                            }
                        })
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
        let items = document
            .analysis
            .as_ref()
            .map(|analysis| analysis.completions(&document.text, offset))
            .unwrap_or_default()
            .into_iter()
            .map(|completion| {
                json!({
                    "label": completion.label,
                    "kind": completion.kind,
                    "detail": completion.detail
                })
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
        let Some(analysis) = document.analysis.as_ref() else {
            return Ok(Value::Null);
        };
        let Some(help) = analysis.signature_help(&document.text, offset) else {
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

    fn prepare_rename(&self, params: Value) -> Result<Value, String> {
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(word) = analysis::word_at(&document.text, offset) else {
            return Ok(Value::Null);
        };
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
        let Some(document) = self.document_for_params(&params) else {
            return Ok(Value::Null);
        };
        let Some(offset) = document.offset(&params) else {
            return Ok(Value::Null);
        };
        let Some(target) = document.target_at(offset) else {
            return Ok(Value::Null);
        };
        let spans = document
            .analysis
            .as_ref()
            .expect("analysis exists when a target resolves")
            .references(&document.text, target, true);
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
        for document in self.documents.values() {
            let Some(analysis) = &document.analysis else {
                continue;
            };
            collect_workspace_symbols(document, &analysis.outline, &query, None, &mut symbols);
        }
        Ok(Value::Array(symbols))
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
    diagnostics: Vec<(Diagnostic, CheckPhase)>,
}

impl Document {
    fn new(uri: String, version: i64, text: String) -> Self {
        let line_index = LineIndex::new(&text);
        let mut document = Self {
            uri,
            version,
            text,
            line_index,
            analysis: None,
            diagnostics: Vec::new(),
        };
        document.reparse();
        document
    }

    fn reparse(&mut self) {
        self.line_index = LineIndex::new(&self.text);
        match parse_syntax(&self.text) {
            Ok(source_file) => {
                let validation = validate_source(&source_file);
                self.diagnostics = validation
                    .into_iter()
                    .map(|diagnostic| (diagnostic, CheckPhase::Validate))
                    .chain(
                        resolve(&source_file)
                            .diagnostics
                            .into_iter()
                            .map(|diagnostic| (diagnostic, CheckPhase::Resolve)),
                    )
                    .collect();
                self.analysis = Some(Analysis::new(&self.text, &source_file));
            }
            Err(diagnostics) => {
                self.diagnostics = diagnostics
                    .into_iter()
                    .map(|diagnostic| (diagnostic, CheckPhase::Parse))
                    .collect();
                if let Some((recovered, source_file)) =
                    analysis::parse_recovering(&self.text, self.text.len())
                {
                    self.analysis = Some(Analysis::new(&recovered, &source_file));
                }
            }
        }
    }

    fn publish_diagnostics(&self) -> Value {
        let diagnostics = self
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
        let word = analysis::word_at(&self.text, offset)?;
        self.analysis.as_ref()?.resolve_word(&word)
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
}

fn range_offset(document: &Document, position: Option<&Value>) -> Option<usize> {
    let position = position?;
    let line = usize::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = usize::try_from(position.get("character")?.as_u64()?).ok()?;
    Some(document.line_index.offset(&document.text, line, character))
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
            "referencesProvider": true,
            "documentHighlightProvider": true,
            "foldingRangeProvider": true,
            "selectionRangeProvider": true,
            "documentLinkProvider": {
                "resolveProvider": false
            },
            "completionProvider": {
                "triggerCharacters": [".", "?"]
            },
            "signatureHelpProvider": {
                "triggerCharacters": ["(", ","]
            },
            "renameProvider": {
                "prepareProvider": true
            },
            "documentSymbolProvider": true,
            "workspaceSymbolProvider": true
        },
        "serverInfo": {
            "name": "tsp-lsp",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

fn collect_workspace_symbols(
    document: &Document,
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
                    "uri": document.uri,
                    "range": document.range_json(symbol.span)
                }
            });
            if let Some(container) = container {
                item["containerName"] = Value::String(container.to_owned());
            }
            output.push(item);
        }
        collect_workspace_symbols(
            document,
            &symbol.children,
            query,
            Some(&symbol.name),
            output,
        );
    }
}

fn selection_range_json(document: &Document, analysis: &Analysis, offset: usize) -> Value {
    let mut spans = Vec::new();
    if let Some(word) = analysis::word_at(&document.text, offset) {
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
    use super::Server;
    use serde_json::{json, Value};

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
}
