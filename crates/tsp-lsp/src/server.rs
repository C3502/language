use crate::analysis::{self, Analysis, OutlineSymbol};
use crate::protocol::{error_response, notification, read_message, response, write_message};
use crate::text::LineIndex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use tsp::{parse, resolve, CheckPhase, Diagnostic, Span};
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
            "textDocument/completion" => self.respond(id, self.completion(params)),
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
        match parse(&self.text) {
            Ok(source_file) => {
                self.diagnostics = resolve(&source_file)
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| (diagnostic, CheckPhase::Resolve))
                    .collect();
                self.analysis = Some(Analysis::new(&self.text, &source_file));
            }
            Err(diagnostics) => {
                self.diagnostics = diagnostics
                    .into_iter()
                    .map(|diagnostic| (diagnostic, CheckPhase::Parse))
                    .collect();
                self.analysis = None;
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
            "completionProvider": {
                "triggerCharacters": [".", "?"]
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
}
