//! End-to-end JSON-RPC tests for the TSP language server.
//!
//! Most tests drive [`LspServer`] through in-memory messages; one test runs
//! the full `Content-Length` framing over a `Cursor`, and one spawns the real
//! `tsp-lsp` binary over stdio.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tsp_lsp::position::{path_to_uri, uri_to_path, LineIndex};
use tsp_lsp::protocol::{read_message, write_message};
use tsp_lsp::LspServer;

fn request(server: &mut LspServer, id: i64, method: &str, params: Value) -> Value {
    let messages = server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    }));
    messages
        .into_iter()
        .find(|message| message.get("id").is_some())
        .unwrap_or_else(|| panic!("no response for {method}"))
}

fn notify(server: &mut LspServer, method: &str, params: Value) -> Vec<Value> {
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    }))
}

fn result(response: Value) -> Value {
    response
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("missing result in {response}"))
}

fn initialize(server: &mut LspServer) {
    let response = request(
        server,
        1,
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    );
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
    );
}

fn diagnostics_notification(messages: Vec<Value>) -> Value {
    messages
        .into_iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .expect("expected a publishDiagnostics notification")
}

fn open(server: &mut LspServer, uri: &str, text: &str) -> Value {
    diagnostics_notification(notify(
        server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": uri,
                "languageId": "tsp",
                "version": 1,
                "text": text,
            },
        }),
    ))
}

fn change(server: &mut LspServer, uri: &str, text: &str) -> Value {
    diagnostics_notification(notify(
        server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": text }],
        }),
    ))
}

fn position_of(text: &str, needle: &str, occurrence: usize) -> Value {
    let index = text
        .match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| panic!("`{needle}` occurrence {occurrence} not found"))
        .0;
    let prefix = &text[..index];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |position| position + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    json!({ "line": line, "character": character })
}

fn hover_at(server: &mut LspServer, uri: &str, position: Value) -> Value {
    result(request(
        server,
        100,
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ))
}

fn definition_at(server: &mut LspServer, uri: &str, position: Value) -> Value {
    result(request(
        server,
        101,
        "textDocument/definition",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ))
}

fn definition_link_at(server: &mut LspServer, uri: &str, position: Value) -> Value {
    let response = definition_at(server, uri, position);
    let links = response
        .as_array()
        .unwrap_or_else(|| panic!("expected LocationLink[] response, got {response}"));
    assert_eq!(links.len(), 1, "expected one LocationLink, got {response}");
    links[0].clone()
}

fn assert_module_specifier_link(link: &Value, expected_uri: &str, source: &str, literal: &str) {
    assert_eq!(link["targetUri"], expected_uri);
    assert_eq!(
        link["targetRange"]["start"],
        json!({ "line": 0, "character": 0 })
    );
    assert_eq!(link["targetSelectionRange"], link["targetRange"]);
    let start = source
        .find(literal)
        .unwrap_or_else(|| panic!("`{literal}` not found in source"));
    assert_eq!(
        link["originSelectionRange"],
        json!({
            "start": position_at_offset(source, start),
            "end": position_at_offset(source, start + literal.len()),
        }),
        "originSelectionRange must cover the entire `{literal}` string literal"
    );
}

fn completion_at(server: &mut LspServer, uri: &str, position: Value) -> Value {
    result(request(
        server,
        102,
        "textDocument/completion",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ))
}

fn completion_labels(completion: &Value) -> Vec<String> {
    completion["items"]
        .as_array()
        .expect("completion items")
        .iter()
        .filter_map(|item| item["label"].as_str().map(str::to_string))
        .collect()
}

fn repo_root() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("canonical repository root")
}

fn repo_stdlib_dir() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib"))
        .expect("canonical stdlib directory")
}

fn stdlib_path(relative: &str) -> PathBuf {
    repo_stdlib_dir().join(relative)
}

fn stdlib_source(relative: &str) -> String {
    std::fs::read_to_string(stdlib_path(relative))
        .unwrap_or_else(|error| panic!("failed to read {relative}: {error}"))
}

fn stdlib_uri(relative: &str) -> String {
    let path = std::fs::canonicalize(stdlib_path(relative)).expect("canonical stdlib file");
    path_to_uri(&path.to_string_lossy(), false)
}

fn server_with_stdlib() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib_dir()));
    initialize(&mut server);
    server
}

fn initialize_with_roots(server: &mut LspServer, params: Value) {
    let response = request(server, 1, "initialize", params);
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
    );
}

fn offset_after(text: &str, context: &str, needle: &str) -> usize {
    let base = text
        .find(context)
        .unwrap_or_else(|| panic!("context `{context}` not found"));
    base + text[base..]
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not found after `{context}`"))
}

fn position_at_offset(text: &str, index: usize) -> Value {
    let prefix = &text[..index];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |position| position + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    json!({ "line": line, "character": character })
}

fn position_after(text: &str, context: &str, needle: &str) -> Value {
    position_at_offset(text, offset_after(text, context, needle))
}

fn find_after(text: &str, context: &str, needle: &str) -> Value {
    position_after(text, context, needle)
}

fn hover_value(server: &mut LspServer, uri: &str, position: Value) -> String {
    let hover = hover_at(server, uri, position.clone());
    hover["contents"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("expected hover contents at {position}, got {hover}"))
        .to_string()
}

fn assert_hover_signature(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    signature: &str,
) -> String {
    let text = hover_value(server, uri, position);
    let block = format!("```tsp\n{signature}\n```");
    assert!(
        text == block || text.starts_with(&format!("{block}\n\n---\n\n")),
        "hover `{text}` does not start with signature `{block}`"
    );
    text
}

fn assert_definition_same_file(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    source: &str,
    context: &str,
    needle: &str,
) {
    let location = definition_at(server, uri, position);
    assert_eq!(location["uri"], uri, "expected a same-file definition");
    assert_eq!(
        location["range"]["start"],
        position_after(source, context, needle),
        "definition start mismatch for `{needle}`"
    );
}

fn assert_definition_in(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    expected_uri: &str,
    source: &str,
    context: &str,
    needle: &str,
) {
    let location = definition_at(server, uri, position);
    let target_uri = location["uri"]
        .as_str()
        .unwrap_or_else(|| panic!("expected definition uri, got {location}"));
    assert!(
        target_uri.starts_with("file://"),
        "expected a real file URI, got `{target_uri}`"
    );
    let target_path = uri_to_path(target_uri);
    assert!(
        Path::new(&target_path).is_file(),
        "definition target does not exist: {target_path}"
    );
    assert_eq!(target_uri, expected_uri);
    assert_eq!(
        location["range"]["start"],
        position_after(source, context, needle),
        "definition start mismatch for `{needle}`"
    );
}

#[test]
fn initialize_shutdown_exit_over_memory_stream() {
    let mut input = Vec::new();
    for message in [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "processId": null, "capabilities": {} },
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit" }),
    ] {
        write_message(&mut input, &message).expect("encode request");
    }

    let mut output = Vec::new();
    let mut server = LspServer::new();
    let clean = server
        .run(Cursor::new(input), &mut output)
        .expect("server run");
    assert!(clean, "shutdown followed by exit must be clean");

    let mut reader = Cursor::new(output);
    let mut responses = Vec::new();
    while let Some(message) = read_message(&mut reader).expect("decode response") {
        responses.push(message);
    }
    assert_eq!(responses.len(), 2, "only initialize and shutdown respond");

    let capabilities = &responses[0]["result"]["capabilities"];
    assert_eq!(capabilities["textDocumentSync"]["openClose"], true);
    assert_eq!(capabilities["textDocumentSync"]["change"], 2);
    assert_eq!(
        capabilities["textDocumentSync"]["save"]["includeText"],
        true
    );
    assert_eq!(capabilities["hoverProvider"], true);
    assert_eq!(capabilities["definitionProvider"], true);
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"][0],
        "."
    );
    assert_eq!(capabilities["documentSymbolProvider"], true);
    assert_eq!(
        capabilities["semanticTokensProvider"]["full"],
        json!({ "delta": true })
    );
    assert_eq!(capabilities["semanticTokensProvider"]["range"], true);
    let token_types = capabilities["semanticTokensProvider"]["legend"]["tokenTypes"]
        .as_array()
        .expect("token types");
    let token_types: Vec<&str> = token_types
        .iter()
        .map(|value| value.as_str().expect("string token type"))
        .collect();
    assert_eq!(
        token_types,
        [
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
        ]
    );
    for removed in ["keyword", "number", "string", "operator"] {
        assert!(
            !token_types.contains(&removed),
            "token type `{removed}` must stay with TextMate, not the legend"
        );
    }

    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], Value::Null);
}

#[test]
fn diagnostics_publish_utf16_range_and_clear_after_fix() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/main.tsp";
    let broken = "let s = \"中文\"; let x: Int = \"错误\";\n";

    let notification = open(&mut server, uri, broken);
    assert_eq!(notification["params"]["uri"], uri);
    let all_diagnostics = notification["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    let diagnostics: Vec<_> = all_diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != 4)
        .collect();
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = diagnostics[0];
    assert_eq!(diagnostic["severity"], 1);
    assert_eq!(diagnostic["code"], "E3055");
    assert!(diagnostic["message"]
        .as_str()
        .expect("message")
        .contains("type mismatch"));
    // `let s = "中文"; let x: Int = ` is 27 UTF-16 code units, and `"错误"` is 4.
    assert_eq!(
        diagnostic["range"]["start"],
        json!({ "line": 0, "character": 27 })
    );
    assert_eq!(
        diagnostic["range"]["end"],
        json!({ "line": 0, "character": 31 })
    );

    let fixed = "let s = \"中文\"; let x: Int = 42; let _s = s; let _x = x;\n";
    let notification = change(&mut server, uri, fixed);
    assert_eq!(notification["params"]["uri"], uri);
    assert_eq!(notification["params"]["diagnostics"], json!([]));
}

#[test]
fn diagnostics_report_non_exhaustive_match() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/match.tsp";
    let source = "let flag: Boolean = true;\nlet value: Int = match (flag) {\n  true => 1\n};\n";
    let notification = open(&mut server, uri, source);
    let diagnostics = notification["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "E4001"),
        "expected a non-exhaustive match diagnostic, got {diagnostics:?}"
    );
}

#[test]
fn hover_reports_variables_functions_and_stdlib_types() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/hover.tsp";
    let source = "\
function add(a: Int, b: Int): Int {
  return a + b;
}
let total: Int = add(1, 2);
let message: String = \"hi\";
";
    open(&mut server, uri, source);

    let add_hover = hover_at(&mut server, uri, position_of(source, "add", 1));
    let add_text = add_hover["contents"]["value"].as_str().expect("hover text");
    assert_eq!(add_text, "```tsp\nfunction add(a: Int, b: Int): Int\n```");

    let total_hover = hover_at(&mut server, uri, position_of(source, "total", 0));
    assert_eq!(
        total_hover["contents"]["value"],
        "```tsp\nlet total: Int\n```"
    );

    let int_hover = hover_at(&mut server, uri, position_of(source, "Int", 0));
    let int_text = int_hover["contents"]["value"].as_str().expect("Int hover");
    assert!(
        int_text.starts_with("```tsp\nclass Int implements "),
        "unexpected Int hover: {int_text}"
    );
    assert!(
        int_text.contains("\n\n---\n\n"),
        "missing JSDoc: {int_text}"
    );
    assert!(
        int_text.contains("Primitive 64-bit signed integer"),
        "{int_text}"
    );

    let string_hover = hover_at(&mut server, uri, position_of(source, "String", 0));
    let string_text = string_hover["contents"]["value"]
        .as_str()
        .expect("String hover");
    assert!(
        string_text.starts_with("```tsp\nclass String implements "),
        "unexpected String hover: {string_text}"
    );

    let console_uri = "tsp://workspace/console.tsp";
    let console_source = "import { Console } from \"std/process\";\nConsole.info(\"hi\");\n";
    open(&mut server, console_uri, console_source);
    let console_hover = hover_at(
        &mut server,
        console_uri,
        position_of(console_source, "Console", 1),
    );
    let console_text = console_hover["contents"]["value"]
        .as_str()
        .expect("Console hover");
    assert!(
        console_text.starts_with("```tsp\nnamespace Console\n```\n\n---\n\n"),
        "unexpected Console hover: {console_text}"
    );
    assert!(
        console_text.contains("Levelled diagnostic output for a standalone program."),
        "{console_text}"
    );
}

#[test]
fn definition_jumps_within_file_across_files_and_into_stdlib() {
    let mut server = LspServer::new();
    initialize(&mut server);

    let local_uri = "tsp://workspace/local.tsp";
    let local_source =
        "function greet(name: String): String { return name; }\nlet message = greet(\"hi\");\n";
    open(&mut server, local_uri, local_source);
    let location = definition_at(
        &mut server,
        local_uri,
        position_of(local_source, "greet", 1),
    );
    assert_eq!(location["uri"], local_uri);
    assert_eq!(location["range"]["start"]["line"], 0);

    // Virtual dependency resolved through `OverlayFs` for a relative import.
    let lib_uri = "tsp://workspace/lib.tsp";
    let lib_source = "export function helper(): Int { return 1; }\n";
    let set = request(
        &mut server,
        10,
        "tsp/setVirtualFile",
        json!({ "uri": lib_uri, "source": lib_source }),
    );
    assert_eq!(result(set), true);

    let main_uri = "tsp://workspace/main.tsp";
    let main_source = "import { helper } from \"./lib\";\nlet value: Int = helper();\n";
    open(&mut server, main_uri, main_source);
    let location = definition_at(&mut server, main_uri, position_of(main_source, "helper", 1));
    assert_eq!(location["uri"], lib_uri);
    assert_eq!(location["range"]["start"]["line"], 0);

    // Standard-library declarations resolve to virtual `tsp://stdlib/` URIs.
    let std_source = "let value: Int = 1;\n";
    let std_uri = "tsp://workspace/std_hover.tsp";
    open(&mut server, std_uri, std_source);
    let location = definition_at(&mut server, std_uri, position_of(std_source, "Int", 0));
    assert_eq!(location["uri"], "tsp://stdlib/std/index.d.tsp");
    assert!(location["range"]["start"]["line"].is_number());

    let removed = request(
        &mut server,
        11,
        "tsp/removeVirtualFile",
        json!({ "uri": lib_uri }),
    );
    assert_eq!(result(removed), true);
    let removed_again = request(
        &mut server,
        12,
        "tsp/removeVirtualFile",
        json!({ "uri": lib_uri }),
    );
    assert_eq!(result(removed_again), false);
}

#[test]
fn completion_offers_members_stdlib_members_and_lexical_symbols() {
    let mut server = LspServer::new();
    initialize(&mut server);

    let member_uri = "tsp://workspace/member.tsp";
    let member_source = "\
class Point {
  x: Int = 0;
  y: Int = 0;
  distance(): Int { return 0; }
}
let p = Point();
let total: Int = 1;
p.";
    open(&mut server, member_uri, member_source);
    let completion = completion_at(
        &mut server,
        member_uri,
        json!({ "line": 7, "character": 2 }),
    );
    let items = completion["items"].as_array().expect("completion items");
    let labels = completion_labels(&completion);
    assert!(labels.contains(&"x".to_string()), "missing x in {labels:?}");
    assert!(labels.contains(&"y".to_string()), "missing y in {labels:?}");
    assert!(
        labels.contains(&"distance".to_string()),
        "missing distance in {labels:?}"
    );
    let distance = items
        .iter()
        .find(|item| item["label"] == "distance")
        .expect("distance item");
    assert_eq!(distance["kind"], 2);
    assert_eq!(distance["detail"], "distance(): Int");
    let x = items
        .iter()
        .find(|item| item["label"] == "x")
        .expect("x item");
    assert_eq!(x["kind"], 5);
    assert_eq!(x["detail"], "Int");

    let string_uri = "tsp://workspace/string.tsp";
    let string_source = "let s: String = \"hi\";\ns.";
    open(&mut server, string_uri, string_source);
    let completion = completion_at(
        &mut server,
        string_uri,
        json!({ "line": 1, "character": 2 }),
    );
    let labels = completion_labels(&completion);
    assert!(
        labels.contains(&"charAt".to_string()),
        "expected stdlib String members, got {labels:?}"
    );
    assert!(
        labels.contains(&"concat".to_string()),
        "expected stdlib String members, got {labels:?}"
    );

    let lexical_uri = "tsp://workspace/lexical.tsp";
    let lexical_source = "let alpha = 1;\nfunction beta(): Int { return alpha; }\n";
    open(&mut server, lexical_uri, lexical_source);
    let completion = completion_at(
        &mut server,
        lexical_uri,
        position_of(lexical_source, "alpha;", 0),
    );
    let labels = completion_labels(&completion);
    assert!(labels.contains(&"alpha".to_string()));
    assert!(labels.contains(&"beta".to_string()));
    assert!(labels.contains(&"Int".to_string()));
    assert!(labels.contains(&"function".to_string()));
}

#[test]
fn completion_auto_imports_exports_from_other_open_documents() {
    let mut server = LspServer::new();
    initialize(&mut server);

    let helper_uri = "tsp://workspace/helper.tsp";
    open(
        &mut server,
        helper_uri,
        "export function helperValue(): Int { return 1; }\n",
    );

    let main_uri = "tsp://workspace/auto_import.tsp";
    let main_source = "hel";
    open(&mut server, main_uri, main_source);
    let completion = completion_at(&mut server, main_uri, json!({ "line": 0, "character": 3 }));
    let item = completion["items"]
        .as_array()
        .expect("completion items")
        .iter()
        .find(|item| item["label"] == "helperValue")
        .unwrap_or_else(|| panic!("missing open-document auto-import: {completion}"));
    let import = item["additionalTextEdits"][0]["newText"]
        .as_str()
        .expect("auto-import insertion text");
    assert!(
        import.contains("import { helperValue } from \"./helper\""),
        "unexpected auto-import edit: {import:?}"
    );
}

#[test]
fn document_symbols_and_semantic_tokens_are_well_formed() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/outline.tsp";
    let source = "\
class Point {
  x: Int = 0;
  distance(): Int { return 0; }
}
enum Color {
  Red,
  Green
}
function greet(name: String): String {
  return name;
}
const answer: Int = 42;
let message = greet(\"hi\");
";
    open(&mut server, uri, source);

    let symbols = result(request(
        &mut server,
        20,
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": uri } }),
    ));
    let symbols = symbols.as_array().expect("document symbols");
    let point = symbols
        .iter()
        .find(|symbol| symbol["name"] == "Point")
        .expect("Point symbol");
    assert_eq!(point["kind"], 5);
    let children = point["children"].as_array().expect("Point children");
    let child_names: Vec<&str> = children
        .iter()
        .filter_map(|child| child["name"].as_str())
        .collect();
    assert_eq!(child_names, vec!["x", "distance"]);

    let color = symbols
        .iter()
        .find(|symbol| symbol["name"] == "Color")
        .expect("Color symbol");
    assert_eq!(color["kind"], 10);
    assert_eq!(color["children"].as_array().expect("enum members").len(), 2);

    let greet = symbols
        .iter()
        .find(|symbol| symbol["name"] == "greet")
        .expect("greet symbol");
    assert_eq!(greet["kind"], 12);
    let answer = symbols
        .iter()
        .find(|symbol| symbol["name"] == "answer")
        .expect("answer symbol");
    assert_eq!(answer["kind"], 14);

    let tokens = result(request(
        &mut server,
        21,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    ));
    let data = tokens["data"].as_array().expect("token data");
    assert!(!data.is_empty());
    assert_eq!(data.len() % 5, 0);
    let values: Vec<u64> = data
        .iter()
        .map(|value| value.as_u64().expect("u32 token value"))
        .collect();
    assert_eq!(
        &values[..5],
        &[0, 6, 5, 2, 1],
        "first token is the `Point` class declaration"
    );

    let line_index = LineIndex::new(source);
    let mut line = 0u64;
    let mut start = 0u64;
    for (index, chunk) in values.as_chunks::<5>().0.iter().enumerate() {
        let delta_line = chunk[0];
        let delta_start = chunk[1];
        if index > 0 && delta_line == 0 {
            assert!(delta_start > 0, "same-line delta must advance");
        }
        line += delta_line;
        start = if delta_line == 0 {
            start + delta_start
        } else {
            delta_start
        };
        assert!(line < 20, "token line must stay inside the document");
        assert!(chunk[3] < 14, "token type index must be in the legend");
        let from = line_index.offset(
            source,
            tsp_lsp::position::Position::new(line as u32, start as u32),
        ) as usize;
        let to = line_index.offset(
            source,
            tsp_lsp::position::Position::new(line as u32, (start + chunk[2]) as u32),
        ) as usize;
        let text = &source[from..to];
        assert!(
            !matches!(
                text,
                "class" | "return" | "const" | "let" | "42" | "0" | "1" | "\"hi\"" | "="
            ),
            "lexical token `{text}` must be left to TextMate"
        );
    }
}

#[test]
fn utf16_positions_after_chinese_and_emoji_stay_aligned() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/utf16.tsp";
    let source = "let label = \"中文😀\"; let value: Int = 1;\n";
    open(&mut server, uri, source);

    let hover = hover_at(&mut server, uri, position_of(source, "value", 0));
    assert_eq!(hover["contents"]["value"], "```tsp\nlet value: Int\n```");
    let hover = hover_at(&mut server, uri, position_of(source, "label", 0));
    assert_eq!(hover["contents"]["value"], "```tsp\nlet label: String\n```");
}

#[test]
fn member_completion_handles_one_through_four_byte_utf8_receivers() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/unicode-member.tsp";
    for (case, receiver) in [
        ("one-byte", "a"),
        ("two-byte", "é"),
        ("three-byte", "用"),
        ("four-byte", "😀"),
    ] {
        for suffix in ["", "to"] {
            let source = format!("const {receiver} = 1\n{receiver}.{suffix}\n");
            open(&mut server, uri, &source);
            let position = LineIndex::new(&source).position(&source, source.len() as u32);
            let completion = completion_at(&mut server, uri, position.to_json());
            assert!(
                completion["items"].is_array(),
                "{case} receiver with suffix {suffix:?} did not return completion items"
            );
        }
    }
}

#[test]
fn binary_serves_stdio_with_stdlib_dir_flag() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tsp-lsp"))
        .arg("--stdlib-dir")
        .arg("/nonexistent/stdlib")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tsp-lsp");

    {
        let stdin = child.stdin.as_mut().expect("child stdin");
        for message in [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "processId": null, "capabilities": {} },
            }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": "tsp://workspace/main.tsp",
                        "languageId": "tsp",
                        "version": 1,
                        "text": "let x: Int = \"oops\";\n",
                    },
                },
            }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
            json!({ "jsonrpc": "2.0", "method": "exit" }),
        ] {
            write_message(stdin, &message).expect("write message to child");
        }
    }

    let output = child.wait_with_output().expect("wait for tsp-lsp");
    assert!(
        output.status.success(),
        "tsp-lsp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut reader = Cursor::new(output.stdout);
    let mut messages = Vec::new();
    while let Some(message) = read_message(&mut reader).expect("read child response") {
        messages.push(message);
    }

    let initialize = messages
        .iter()
        .find(|message| message.get("id") == Some(&json!(1)))
        .expect("initialize response");
    assert_eq!(initialize["result"]["capabilities"]["hoverProvider"], true);

    let diagnostics = messages
        .iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .expect("diagnostics notification");
    assert!(!diagnostics["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .is_empty());

    let shutdown = messages
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("shutdown response");
    assert_eq!(shutdown["result"], Value::Null);
}

#[test]
fn definition_resolves_real_stdlib_files() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/real_stdlib.tsp";
    let source = "\
import { Console } from \"std/process\";
import { Addition } from \"std/operator\";
import type { Disposable, Optional } from \"std/types\";

class Vec2 implements Addition<Vec2, Vec2>, Disposable {
  x: Int = 0;
  add(other: Vec2): Vec2 { return other; }
  dispose(): void {}
}

let c = Console.info(\"hi\");
let a: Addition<Vec2, Vec2> = Vec2();
let d: Disposable = Vec2();
let o: Optional<Int> = undefined;
let i: Int = 1;
";
    open(&mut server, uri, source);

    let index_source = stdlib_source("std/index.d.tsp");
    let process_source = stdlib_source("std/process.d.tsp");
    let operator_source = stdlib_source("std/operator.d.tsp");
    let types_source = stdlib_source("std/types.d.tsp");
    let index_uri = stdlib_uri("std/index.d.tsp");
    let process_uri = stdlib_uri("std/process.d.tsp");
    let operator_uri = stdlib_uri("std/operator.d.tsp");
    let types_uri = stdlib_uri("std/types.d.tsp");

    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let i:", "Int"),
        &index_uri,
        &index_source,
        "export class Int implements",
        "Int",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "import {", "Console"),
        &process_uri,
        &process_source,
        "export namespace Console",
        "Console",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let c =", "Console"),
        &process_uri,
        &process_source,
        "export namespace Console",
        "Console",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "Console.info", "info"),
        &process_uri,
        &process_source,
        "export function info",
        "info",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "import { Addition }", "Addition"),
        &operator_uri,
        &operator_source,
        "export interface Addition",
        "Addition",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "implements", "Addition"),
        &operator_uri,
        &operator_source,
        "export interface Addition",
        "Addition",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let d:", "Disposable"),
        &types_uri,
        &types_source,
        "export interface Disposable",
        "Disposable",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let o:", "Optional"),
        &types_uri,
        &types_source,
        "export type Optional",
        "Optional",
    );

    for (context, needle, literal, expected_uri) in [
        (
            "from \"std/process\"",
            "std/process",
            "\"std/process\"",
            &process_uri,
        ),
        (
            "from \"std/operator\"",
            "std/operator",
            "\"std/operator\"",
            &operator_uri,
        ),
        (
            "from \"std/types\"",
            "std/types",
            "\"std/types\"",
            &types_uri,
        ),
    ] {
        let link = definition_link_at(&mut server, uri, find_after(source, context, needle));
        assert_module_specifier_link(&link, expected_uri.as_str(), source, literal);
    }
}

#[test]
fn module_specifier_definition_returns_whole_specifier_location_link() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/module-links.tsp";
    let source = "\
import { Console } from \"std/process\"
import { Addition } from \"std/operator\";
import type { Optional } from \"std/types\";
";
    open(&mut server, uri, source);

    let process_uri = stdlib_uri("std/process.d.tsp");
    let operator_uri = stdlib_uri("std/operator.d.tsp");
    let types_uri = stdlib_uri("std/types.d.tsp");

    for (literal, expected_uri) in [
        ("\"std/process\"", &process_uri),
        ("\"std/operator\"", &operator_uri),
        ("\"std/types\"", &types_uri),
    ] {
        let start = source.find(literal).expect("module literal");
        let link = definition_link_at(&mut server, uri, position_at_offset(source, start + 1));
        assert_module_specifier_link(&link, expected_uri.as_str(), source, literal);
    }

    // Every offset inside `"std/process"` (identifier, slash, and nested
    // identifier) resolves to the same whole-specifier link, with or without
    // a trailing semicolon on the import declaration.
    let start = source.find("\"std/process\"").expect("module literal");
    for offset in [start + 1, start + 4, start + 5, start + 12] {
        let link = definition_link_at(&mut server, uri, position_at_offset(source, offset));
        assert_module_specifier_link(&link, process_uri.as_str(), source, "\"std/process\"");
    }
    let with_semicolon = source.find("\"std/operator\"").expect("module literal");
    for offset in [with_semicolon + 1, with_semicolon + 4, with_semicolon + 5] {
        let link = definition_link_at(&mut server, uri, position_at_offset(source, offset));
        assert_module_specifier_link(&link, operator_uri.as_str(), source, "\"std/operator\"");
    }
}

#[test]
fn definition_and_hover_resolve_member_accesses() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/members.tsp";
    let source = "\
import { Console } from \"std/process\";
import { Addition, Ordering } from \"std/operator\";

class Vec2 implements Addition<Vec2, Vec2> {
  x: Int = 0;
  add(other: Vec2): Vec2 { return other; }
}

enum Maybe<T> {
  None(),
  Some(value: T)
}

let sum: Vec2 = Vec2();
let vec: Vec2 = Vec2();
let a = sum.x;
let b = vec.add(vec);
let c = Console.info(\"hi\");
let d = Maybe.Some(1);
let value: Int = 2;
let e = value.toString();
let f = Int.parse(\"10\");
let s: String = \"hi\";
let g = s.length;
let h = s.charAt(0);
let ord = Ordering.Less;
";
    open(&mut server, uri, source);

    let process_source = stdlib_source("std/process.d.tsp");
    let operator_source = stdlib_source("std/operator.d.tsp");
    let index_source = stdlib_source("std/index.d.tsp");
    let process_uri = stdlib_uri("std/process.d.tsp");
    let operator_uri = stdlib_uri("std/operator.d.tsp");
    let index_uri = stdlib_uri("std/index.d.tsp");

    let x_position = find_after(source, "sum.x", "x");
    assert_definition_same_file(
        &mut server,
        uri,
        x_position.clone(),
        source,
        "  x: Int",
        "x",
    );
    assert_hover_signature(&mut server, uri, x_position, "(property) Vec2.x: Int");

    let add_position = find_after(source, "vec.add", "add");
    assert_definition_same_file(
        &mut server,
        uri,
        add_position.clone(),
        source,
        "add(other: Vec2)",
        "add",
    );
    assert_hover_signature(
        &mut server,
        uri,
        add_position,
        "(method) Vec2.add(other: Vec2): Vec2",
    );

    let info_position = find_after(source, "Console.info", "info");
    assert_definition_in(
        &mut server,
        uri,
        info_position.clone(),
        &process_uri,
        &process_source,
        "export function info",
        "info",
    );
    assert_hover_signature(
        &mut server,
        uri,
        info_position,
        "(method) Console.info(message: String): void",
    );

    let some_position = find_after(source, "Maybe.Some", "Some");
    assert_definition_same_file(
        &mut server,
        uri,
        some_position.clone(),
        source,
        "Some(value: T)",
        "Some",
    );
    assert_hover_signature(
        &mut server,
        uri,
        some_position,
        "(enum member) Maybe.Some(value: T)",
    );

    let to_string_position = find_after(source, "value.toString", "toString");
    assert_definition_in(
        &mut server,
        uri,
        to_string_position.clone(),
        &index_uri,
        &index_source,
        "toString(radix?: Int)",
        "toString",
    );
    assert_hover_signature(
        &mut server,
        uri,
        to_string_position,
        "(method) Int.toString(radix?: Int): String",
    );

    let parse_position = find_after(source, "Int.parse", "parse");
    assert_definition_in(
        &mut server,
        uri,
        parse_position.clone(),
        &index_uri,
        &index_source,
        "static parse(",
        "parse",
    );
    assert_hover_signature(
        &mut server,
        uri,
        parse_position,
        "@Throws(Error)\n(method) Int.parse(text: String, radix?: Int): Int",
    );

    let length_position = find_after(source, "s.length", "length");
    assert_definition_in(
        &mut server,
        uri,
        length_position.clone(),
        &index_uri,
        &index_source,
        "readonly length: Int",
        "length",
    );
    assert_hover_signature(
        &mut server,
        uri,
        length_position,
        "(property) readonly String.length: Int",
    );

    let char_at_position = find_after(source, "s.charAt", "charAt");
    assert_definition_in(
        &mut server,
        uri,
        char_at_position.clone(),
        &index_uri,
        &index_source,
        "charAt(index?: Int)",
        "charAt",
    );
    assert_hover_signature(
        &mut server,
        uri,
        char_at_position,
        "(method) String.charAt(index?: Int): String",
    );

    let less_position = find_after(source, "Ordering.Less", "Less");
    assert_definition_in(
        &mut server,
        uri,
        less_position.clone(),
        &operator_uri,
        &operator_source,
        "Less = 0",
        "Less",
    );
    assert_hover_signature(
        &mut server,
        uri,
        less_position,
        "(enum member) Ordering.Less = 0",
    );
}

#[test]
fn definition_and_hover_follow_inherited_interface_members() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inherited.tsp";
    let source = "\
import { Addition } from \"std/operator\";

class Vec3 implements Addition<Vec3, Vec3> {
  x: Int = 0;
}

let w: Vec3 = Vec3();
let v = w.add(w);
";
    open(&mut server, uri, source);

    let operator_source = stdlib_source("std/operator.d.tsp");
    let operator_uri = stdlib_uri("std/operator.d.tsp");
    let add_position = find_after(source, "w.add", "add");
    assert_definition_in(
        &mut server,
        uri,
        add_position.clone(),
        &operator_uri,
        &operator_source,
        "add(operand: Operand)",
        "add",
    );
    assert_hover_signature(
        &mut server,
        uri,
        add_position,
        "(method) Addition.add(operand: Vec3): Vec3",
    );
}

#[test]
fn hover_and_definition_select_the_matching_overload() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/overloads.tsp";
    let source = "\
/**
 * Int overload.
 * @param value The integer value.
 * @returns A description of the integer.
 */
function describe(value: Int): String { return \"int\"; }

/**
 * String overload.
 * @param value The string value.
 * @returns A description of the string.
 */
function describe(value: String): String { return value; }

let a = describe(\"hello\");
let b = describe(42);
let ref = describe;
";
    open(&mut server, uri, source);

    let string_call = find_after(source, "describe(\"hello\")", "describe");
    let string_hover = assert_hover_signature(
        &mut server,
        uri,
        string_call.clone(),
        "function describe(value: String): String (+1 overload)",
    );
    assert!(
        string_hover.contains("\n\n---\n\n"),
        "missing JSDoc separator: {string_hover}"
    );
    assert!(string_hover.contains("String overload."), "{string_hover}");
    assert!(
        string_hover.contains("*@param* `value` — The string value."),
        "{string_hover}"
    );
    assert!(
        string_hover.contains("*@returns* — A description of the string."),
        "{string_hover}"
    );
    assert!(!string_hover.contains("Int overload."), "{string_hover}");
    assert_definition_same_file(
        &mut server,
        uri,
        string_call,
        source,
        "function describe(value: String)",
        "describe",
    );

    let int_call = find_after(source, "describe(42)", "describe");
    let int_hover = assert_hover_signature(
        &mut server,
        uri,
        int_call.clone(),
        "function describe(value: Int): String (+1 overload)",
    );
    assert!(int_hover.contains("Int overload."), "{int_hover}");
    assert!(
        int_hover.contains("*@returns* — A description of the integer."),
        "{int_hover}"
    );
    assert!(!int_hover.contains("String overload."), "{int_hover}");
    assert_definition_same_file(
        &mut server,
        uri,
        int_call,
        source,
        "function describe(value: Int)",
        "describe",
    );

    let first_declaration = find_after(source, "function describe(value: Int)", "describe");
    let first_hover = assert_hover_signature(
        &mut server,
        uri,
        first_declaration.clone(),
        "function describe(value: Int): String (+1 overload)",
    );
    assert!(first_hover.contains("Int overload."), "{first_hover}");
    assert!(!first_hover.contains("String overload."), "{first_hover}");
    assert_definition_same_file(
        &mut server,
        uri,
        first_declaration,
        source,
        "function describe(value: Int)",
        "describe",
    );

    let second_declaration = find_after(source, "function describe(value: String)", "describe");
    let second_hover = assert_hover_signature(
        &mut server,
        uri,
        second_declaration.clone(),
        "function describe(value: String): String (+1 overload)",
    );
    assert!(second_hover.contains("String overload."), "{second_hover}");
    assert!(!second_hover.contains("Int overload."), "{second_hover}");
    assert_definition_same_file(
        &mut server,
        uri,
        second_declaration,
        source,
        "function describe(value: String)",
        "describe",
    );

    let reference = find_after(source, "let ref = describe", "describe");
    let reference_hover = hover_value(&mut server, uri, reference.clone());
    assert!(
        reference_hover.contains("function describe("),
        "{reference_hover}"
    );
    assert!(
        reference_hover.contains("(+1 overload)"),
        "{reference_hover}"
    );
    assert_definition_same_file(
        &mut server,
        uri,
        reference,
        source,
        "function describe(value: Int)",
        "describe",
    );
}

#[test]
fn hover_renders_stdlib_jsdoc_and_annotation_adjacent_docs() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/docs.tsp";
    let source = "\
import { Console } from \"std/process\";
import { Addition } from \"std/operator\";
import type { Disposable, Optional } from \"std/types\";
import { AnnotationTarget, Target } from \"std\";

/**
 * A widget.
 * @typeParam T The payload type.
 * @deprecated Use `NewWidget` instead.
 */
@Target(AnnotationTarget.ClassDeclaration)
export class Widget<T> {
  value: T;
}

/**
 * Combines two values.
 * @param left The left value.
 * @param right The right value.
 * @returns The combined text.
 * @example ```tsp
 * combine(1, 2)
 * ```
 */
function combine(left: Int, right: Int): String {
  return \"x\";
}

class Vec2 implements Addition<Vec2, Vec2>, Disposable {
  x: Int = 0;
  add(other: Vec2): Vec2 { return other; }
  dispose(): void {}
}

let c = Console.info(\"hi\");
let a: Addition<Vec2, Vec2> = Vec2();
let d: Disposable = Vec2();
let o: Optional<Int> = undefined;
let i: Int = 1;
let parsed = Int.parse(\"10\");
let combined = combine(1, 2);
";
    open(&mut server, uri, source);

    let widget_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "export class Widget", "Widget"),
        "class Widget<T>",
    );
    assert!(widget_hover.contains("A widget."), "{widget_hover}");
    assert!(
        widget_hover.contains("*@typeParam* `T` — The payload type."),
        "{widget_hover}"
    );
    assert!(
        widget_hover.contains("*@deprecated* — Use `NewWidget` instead."),
        "{widget_hover}"
    );

    let combine_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "function combine", "combine"),
        "function combine(left: Int, right: Int): String",
    );
    assert!(
        combine_hover.contains("*@param* `left` — The left value."),
        "{combine_hover}"
    );
    assert!(
        combine_hover.contains("*@param* `right` — The right value."),
        "{combine_hover}"
    );
    assert!(
        combine_hover.contains("*@returns* — The combined text."),
        "{combine_hover}"
    );
    assert!(
        combine_hover.contains("*@example*\n\n```tsp\ncombine(1, 2)\n```"),
        "{combine_hover}"
    );

    let info_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Console.info", "info"),
        "(method) Console.info(message: String): void",
    );
    assert!(
        info_hover.contains("Writes one informational line to standard output."),
        "{info_hover}"
    );
    assert!(
        info_hover.contains("*@param* `message` — The text to write."),
        "{info_hover}"
    );
    assert!(
        info_hover.contains("*@example*\n\n`Console.info(\"Hello, world!\")`"),
        "{info_hover}"
    );

    let addition_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "implements", "Addition"),
        "interface Addition<Operand = this, Output = this>",
    );
    assert!(
        addition_hover.contains(
            "*@typeParam* `Operand` — The right operand type, normally the receiver type."
        ),
        "{addition_hover}"
    );
    assert!(
        addition_hover
            .contains("*@typeParam* `Output` — The result type, normally the receiver type."),
        "{addition_hover}"
    );

    let disposable_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "let d:", "Disposable"),
        "interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>>",
    );
    assert!(
        disposable_hover.contains("Resource with deterministic cleanup through `dispose`."),
        "{disposable_hover}"
    );
    assert!(
        disposable_hover.contains(
            "*@typeParam* `R` — The release result, `void`, `Promise<void, E>`, or a union of both. Defaults to `Awaitable<void, Error>`."
        ),
        "{disposable_hover}"
    );
    assert!(
        disposable_hover.contains("*@example*"),
        "{disposable_hover}"
    );

    let optional_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "let o:", "Optional"),
        "type Optional<T> = T | undefined",
    );
    assert!(
        optional_hover.contains("*@typeParam* `T` — The value type before adding `undefined`."),
        "{optional_hover}"
    );

    let int_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "let i:", "Int"),
        "class Int implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable",
    );
    assert!(
        int_hover.contains("Primitive 64-bit signed integer (`i64`)."),
        "{int_hover}"
    );
    assert!(!int_hover.contains("tc39.es"), "{int_hover}");

    let parse_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Int.parse", "parse"),
        "@Throws(Error)\n(method) Int.parse(text: String, radix?: Int): Int",
    );
    assert!(
        parse_hover.contains("*@param* `text` — Integer text to parse."),
        "{parse_hover}"
    );
    assert!(
        parse_hover.contains("*@param* `radix` — Base from `2` through `36`. Defaults to `10`."),
        "{parse_hover}"
    );
    assert!(
        parse_hover.contains("*@returns* — The parsed integer value."),
        "{parse_hover}"
    );
    assert!(
        parse_hover.contains(
            "*@throws* — `Error` When the text is invalid or the value is outside the `Int` range."
        ),
        "{parse_hover}"
    );
    assert!(
        parse_hover.contains("*@trap* — If a supplied radix is outside `2` through `36`."),
        "{parse_hover}"
    );
    assert!(
        parse_hover.contains("*@example*\n\n`Int.parse(\"101\", 2)` returns `5`."),
        "{parse_hover}"
    );
}

#[test]
fn hover_formats_declarations_locals_parameters_and_type_parameters() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/declarations.tsp";
    let source = "\
abstract class Base {
  readonly id: Int = 0;
  get label(): String { return \"x\"; }
  set label(value: String) {}
  protected abstract run(): void;
}

class Child extends Base implements Addition<Child, Child>, Disposable {
  x: Int = 0;
  add(other: Child): Child { return other; }
  dispose(): void {}
  run(): void {}
}

interface Named<T extends String = String> extends Addition {
  name: T;
}

enum Maybe<T> {
  None(),
  Some(value: T)
}

enum Level {
  Low = 0,
  High = 1
}

type Optional2<T> = T | undefined;

function identity<T extends String>(value: T, extra?: Int, ...rest: String[]): T {
  return value;
}

function localDemo(): Int {
  const sum: Int = 1;
  let count: Int = 2;
  using guard: Disposable = new Disposable();
  return identity(\"hi\");
}

let topCount: Int = 1;
const topLimit: Int = 2;
let child = new Child();
let base: Base = child;
let label = base.label;
let ident = base.id;
";
    open(&mut server, uri, source);

    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "abstract class Base", "Base"),
        "abstract class Base",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "class Child", "Child"),
        "class Child extends Base implements Addition<Child, Child>, Disposable",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "interface Named", "Named"),
        "interface Named<T extends String = String> extends Addition",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "enum Maybe", "Maybe"),
        "enum Maybe<T>",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "enum Level", "Level"),
        "enum Level",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Some(value: T)", "Some"),
        "(enum member) Maybe.Some(value: T)",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Low = 0", "Low"),
        "(enum member) Level.Low = 0",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "type Optional2<T>", "Optional2"),
        "type Optional2<T> = T | undefined",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "function identity<T", "T"),
        "(type parameter) T in identity<T> extends String",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "enum Maybe<T>", "T"),
        "(type parameter) T in Maybe<T>",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "function identity", "identity"),
        "function identity<T extends String>(value: T, extra?: Int, ...rest: String[]): T",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "(value: T", "value"),
        "(parameter) value: T",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "extra?: Int", "extra"),
        "(parameter) extra?: Int",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "...rest: String[]", "rest"),
        "(parameter) ...rest: String[]",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "const sum: Int", "sum"),
        "(local var) const sum: Int",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "let count: Int", "count"),
        "(local var) let count: Int",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "using guard: Disposable", "guard"),
        "(local var) using guard: Disposable",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "let topCount: Int", "topCount"),
        "let topCount: Int",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "const topLimit: Int", "topLimit"),
        "const topLimit: Int",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "base.label", "label"),
        "(property) Base.label: String",
    );
    assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "base.id", "id"),
        "(property) readonly Base.id: Int",
    );
}

#[test]
fn hover_formats_namespaces_annotations_macros_and_module_paths() {
    let mut server = server_with_stdlib();
    let helper_uri = "tsp://workspace/helper.tsp";
    let set = request(
        &mut server,
        10,
        "tsp/setVirtualFile",
        json!({ "uri": helper_uri, "source": "export function helper(): Int { return 1; }\n" }),
    );
    assert_eq!(result(set), true);

    let uri = "tsp://workspace/modules.tsp";
    let source = "\
import { Console } from \"std/process\";
import { AnnotationTarget, Platform, Target } from \"std\";
import { helper } from \"./helper\";

let annotation = Target;
let macro = Platform;
let target = AnnotationTarget;
let console = Console;
let value = helper();
";
    open(&mut server, uri, source);

    let console_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "import { Console", "Console"),
        "namespace Console",
    );
    assert!(
        console_hover.contains("Levelled diagnostic output for a standalone program."),
        "{console_hover}"
    );

    let target_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Platform, Target }", "Target"),
        "annotation Target(target: AnnotationTarget, ...additionalTargets: AnnotationTarget[])",
    );
    assert!(
        target_hover.contains("Restricts the declarations that a user annotation can decorate."),
        "{target_hover}"
    );

    let platform_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "Platform, Target", "Platform"),
        "macro Platform<T extends Node>(declaration: T, ...platforms: PlatformTarget[]): T",
    );
    assert!(platform_hover.contains("*@typeParam*"), "{platform_hover}");
    assert!(platform_hover.contains("*@returns*"), "{platform_hover}");

    let module_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "from \"std/process\"", "std/process"),
        "module \"std/process\"",
    );
    assert!(
        module_hover.contains("Process and console standard library module (`std/process`)."),
        "{module_hover}"
    );

    let relative_hover = assert_hover_signature(
        &mut server,
        uri,
        find_after(source, "from \"./helper\"", "./helper"),
        "module \"./helper\"",
    );
    assert_eq!(relative_hover, "```tsp\nmodule \"./helper\"\n```");
}

#[test]
fn definition_resolves_symbol_references_imports_and_relative_modules() {
    let mut server = server_with_stdlib();
    let helper_uri = "tsp://workspace/helper.tsp";
    let helper_source = "export function helper(): Int { return 1; }\n";
    let set = request(
        &mut server,
        10,
        "tsp/setVirtualFile",
        json!({ "uri": helper_uri, "source": helper_source }),
    );
    assert_eq!(result(set), true);

    let uri = "tsp://workspace/references.tsp";
    let source = "\
import { Console } from \"std/process\";
import { helper } from \"./helper\";

type Maybe<T> = T | undefined;

enum Color {
  Red = 0,
  Green = 1
}

function greet(name: String): String {
  return name;
}

let count: Int = 1;
let text: String = greet(\"hi\");
let maybe: Maybe<Int> = count;
let color: Color = Color.Red;
let console = Console;
let result = helper();
";
    open(&mut server, uri, source);

    let index_source = stdlib_source("std/index.d.tsp");
    let process_source = stdlib_source("std/process.d.tsp");
    let index_uri = stdlib_uri("std/index.d.tsp");
    let process_uri = stdlib_uri("std/process.d.tsp");

    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let count:", "Int"),
        &index_uri,
        &index_source,
        "export class Int implements",
        "Int",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let text:", "String"),
        &index_uri,
        &index_source,
        "export class String implements",
        "String",
    );
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let console =", "Console"),
        &process_uri,
        &process_source,
        "export namespace Console",
        "Console",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "let maybe:", "Maybe"),
        source,
        "type Maybe<T>",
        "Maybe",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "let color:", "Color"),
        source,
        "enum Color",
        "Color",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "= greet(", "greet"),
        source,
        "function greet",
        "greet",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "return name", "name"),
        source,
        "function greet(name:",
        "name",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "= count", "count"),
        source,
        "let count",
        "count",
    );
    assert_definition_same_file(
        &mut server,
        uri,
        find_after(source, "= Color.Red", "Color"),
        source,
        "enum Color",
        "Color",
    );

    for (context, needle) in [("import { helper }", "helper"), ("= helper()", "helper")] {
        let location = definition_at(&mut server, uri, find_after(source, context, needle));
        assert_eq!(location["uri"], helper_uri);
        assert_eq!(
            location["range"]["start"],
            position_after(helper_source, "export function", "helper")
        );
    }

    let link = definition_link_at(
        &mut server,
        uri,
        find_after(source, "from \"std/process\"", "std/process"),
    );
    assert_module_specifier_link(&link, &process_uri, source, "\"std/process\"");

    let link = definition_link_at(
        &mut server,
        uri,
        find_after(source, "from \"./helper\"", "./helper"),
    );
    assert_module_specifier_link(&link, helper_uri, source, "\"./helper\"");
}

#[test]
fn initialize_probes_workspace_roots_for_stdlib() {
    let root_uri = path_to_uri(&repo_root().to_string_lossy(), false);
    let mut server = LspServer::new();
    initialize_with_roots(
        &mut server,
        json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {},
        }),
    );
    assert_eq!(
        server.workspace().stdlib_dir().map(Path::to_path_buf),
        Some(repo_stdlib_dir())
    );

    let index_source = stdlib_source("std/index.d.tsp");
    let index_uri = stdlib_uri("std/index.d.tsp");
    let uri = "tsp://workspace/root_probe.tsp";
    let source = "let value: Int = 1;\n";
    open(&mut server, uri, source);
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let value:", "Int"),
        &index_uri,
        &index_source,
        "export class Int implements",
        "Int",
    );

    // `workspaceFolders` is also probed, including `<root>/../stdlib`.
    let crates_uri = path_to_uri(&repo_root().join("crates").to_string_lossy(), false);
    let mut server = LspServer::new();
    initialize_with_roots(
        &mut server,
        json!({
            "processId": null,
            "rootUri": null,
            "capabilities": {},
            "workspaceFolders": [
                { "uri": crates_uri, "name": "crates" },
            ],
        }),
    );
    assert_eq!(
        server.workspace().stdlib_dir().map(Path::to_path_buf),
        Some(repo_stdlib_dir())
    );
    let uri = "tsp://workspace/folder_probe.tsp";
    open(&mut server, uri, source);
    assert_definition_in(
        &mut server,
        uri,
        find_after(source, "let value:", "Int"),
        &index_uri,
        &index_source,
        "export class Int implements",
        "Int",
    );
}

#[test]
fn opening_real_stdlib_file_maps_uri_and_resolves_members() {
    let mut server = server_with_stdlib();
    let path =
        std::fs::canonicalize(stdlib_path("std/process.d.tsp")).expect("canonical process file");
    let uri = path_to_uri(&path.to_string_lossy(), false);
    let text = std::fs::read_to_string(&path).expect("read process file");
    let notification = open(&mut server, &uri, &text);
    assert_eq!(notification["params"]["diagnostics"], json!([]));
    assert_eq!(
        server.workspace().path(&uri).map(str::to_string),
        Some(path.to_string_lossy().into_owned())
    );

    let info_declaration = find_after(&text, "export function info", "info");
    assert_hover_signature(
        &mut server,
        &uri,
        info_declaration.clone(),
        "(method) Console.info(message: String): void",
    );
    let location = definition_at(&mut server, &uri, info_declaration);
    assert_eq!(location["uri"], uri);
    assert_eq!(
        location["range"]["start"],
        position_after(&text, "export function info", "info")
    );

    assert_hover_signature(
        &mut server,
        &uri,
        find_after(&text, "export namespace Console", "Console"),
        "namespace Console",
    );
}

fn run_binary(
    args: &[&str],
    env: &[(&str, &str)],
    remove_env: &[&str],
    current_dir: Option<&Path>,
) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tsp-lsp"));
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    for key in remove_env {
        command.env_remove(key);
    }
    if let Some(dir) = current_dir {
        command.current_dir(dir);
    }
    let mut child = command.spawn().expect("spawn tsp-lsp");

    {
        let stdin = child.stdin.as_mut().expect("child stdin");
        for message in [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "processId": null, "capabilities": {} },
            }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": "tsp://workspace/main.tsp",
                        "languageId": "tsp",
                        "version": 1,
                        "text": "let value: Int = 1;\n",
                    },
                },
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "textDocument/definition",
                "params": {
                    "textDocument": { "uri": "tsp://workspace/main.tsp" },
                    "position": { "line": 0, "character": 11 },
                },
            }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null }),
            json!({ "jsonrpc": "2.0", "method": "exit" }),
        ] {
            write_message(stdin, &message).expect("write message to child");
        }
    }

    let output = child.wait_with_output().expect("wait for tsp-lsp");
    assert!(
        output.status.success(),
        "tsp-lsp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut reader = Cursor::new(output.stdout);
    let mut messages = Vec::new();
    while let Some(message) = read_message(&mut reader).expect("read child response") {
        messages.push(message);
    }
    messages
}

fn binary_definition_uri(messages: &[Value]) -> String {
    let response = messages
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("definition response");
    response["result"]["uri"]
        .as_str()
        .unwrap_or_else(|| panic!("expected definition uri, got {response}"))
        .to_string()
}

#[test]
fn binary_resolves_stdlib_dir_from_equals_flag_and_environment() {
    let repo_stdlib = repo_stdlib_dir();
    let expected = stdlib_uri("std/index.d.tsp");

    // `--stdlib-dir=<path>` wins over `TSP_STDLIB_DIR`.
    let flag = format!("--stdlib-dir={}", repo_stdlib.display());
    let messages = run_binary(
        &[&flag],
        &[("TSP_STDLIB_DIR", "/nonexistent/stdlib")],
        &[],
        None,
    );
    assert_eq!(binary_definition_uri(&messages), expected);

    // `TSP_STDLIB_DIR` wins over directory auto-detection.
    let temp = std::env::temp_dir().join(format!("tsp-lsp-env-stdlib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(temp.join("std")).expect("create temp stdlib");
    // The live declaration is parsed now, so it must define the symbol used
    // by `binary_definition_uri`.
    std::fs::write(temp.join("std/index.d.tsp"), "export class Int {}\n")
        .expect("write temp index");
    let temp = std::fs::canonicalize(&temp).expect("canonical temp stdlib");
    let temp_uri = path_to_uri(&temp.join("std/index.d.tsp").to_string_lossy(), false);
    let temp_str = temp.to_string_lossy().into_owned();
    let messages = run_binary(
        &[],
        &[("TSP_STDLIB_DIR", temp_str.as_str())],
        &[],
        Some(&repo_root()),
    );
    assert_eq!(binary_definition_uri(&messages), temp_uri);
    let _ = std::fs::remove_dir_all(&temp);

    // With no explicit setting, `<cwd>/stdlib` is auto-detected.
    let messages = run_binary(&[], &[], &["TSP_STDLIB_DIR"], Some(&repo_root()));
    assert_eq!(binary_definition_uri(&messages), expected);
}
