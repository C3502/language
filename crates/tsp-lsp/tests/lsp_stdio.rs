//! End-to-end JSON-RPC tests for the TSP language server.
//!
//! Most tests drive [`LspServer`] through in-memory messages; one test runs
//! the full `Content-Length` framing over a `Cursor`, and one spawns the real
//! `tsp-lsp` binary over stdio.

use std::io::Cursor;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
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
    assert_eq!(capabilities["textDocumentSync"], 1);
    assert_eq!(capabilities["hoverProvider"], true);
    assert_eq!(capabilities["definitionProvider"], true);
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"][0],
        "."
    );
    assert_eq!(capabilities["documentSymbolProvider"], true);
    assert_eq!(capabilities["semanticTokensProvider"]["full"], true);
    let token_types = capabilities["semanticTokensProvider"]["legend"]["tokenTypes"]
        .as_array()
        .expect("token types");
    for expected in [
        "keyword",
        "type",
        "class",
        "interface",
        "enum",
        "function",
        "variable",
        "parameter",
        "property",
        "number",
        "string",
        "operator",
    ] {
        assert!(
            token_types.iter().any(|value| value == expected),
            "missing token type {expected}"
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
    let diagnostics = notification["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = &diagnostics[0];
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

    let fixed = "let s = \"中文\"; let x: Int = 42;\n";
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
    assert_eq!(
        add_text,
        "```tsp\n(function) add: (a: Int, b: Int) => Int\n```"
    );

    let total_hover = hover_at(&mut server, uri, position_of(source, "total", 0));
    assert_eq!(
        total_hover["contents"]["value"],
        "```tsp\n(variable) total: Int\n```"
    );

    let int_hover = hover_at(&mut server, uri, position_of(source, "Int", 0));
    assert_eq!(int_hover["contents"]["value"], "```tsp\n(class) Int\n```");

    let string_hover = hover_at(&mut server, uri, position_of(source, "String", 0));
    assert_eq!(
        string_hover["contents"]["value"],
        "```tsp\n(class) String\n```"
    );

    let console_uri = "tsp://workspace/console.tsp";
    let console_source = "import { Console } from \"std/process\";\nConsole.info(\"hi\");\n";
    open(&mut server, console_uri, console_source);
    let console_hover = hover_at(
        &mut server,
        console_uri,
        position_of(console_source, "Console", 1),
    );
    assert_eq!(
        console_hover["contents"]["value"],
        "```tsp\n(namespace) Console\n```"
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
    assert_eq!(distance["detail"], "() => Int");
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
    assert_eq!(&values[..5], &[0, 0, 5, 0, 0], "first token is `class`");

    let mut line = 0u64;
    let mut start = 0u64;
    let mut saw_number = false;
    let mut saw_string = false;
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
        assert!(chunk[3] < 12, "token type index must be in the legend");
        saw_number |= chunk[3] == 9;
        saw_string |= chunk[3] == 10;
    }
    assert!(saw_number, "expected a number token");
    assert!(saw_string, "expected a string token");
}

#[test]
fn utf16_positions_after_chinese_and_emoji_stay_aligned() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/utf16.tsp";
    let source = "let label = \"中文😀\"; let value: Int = 1;\n";
    open(&mut server, uri, source);

    let hover = hover_at(&mut server, uri, position_of(source, "value", 0));
    assert_eq!(
        hover["contents"]["value"],
        "```tsp\n(variable) value: Int\n```"
    );
    let hover = hover_at(&mut server, uri, position_of(source, "label", 0));
    assert_eq!(
        hover["contents"]["value"],
        "```tsp\n(variable) label: String\n```"
    );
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
