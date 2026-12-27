//! Focused protocol coverage for enum members in expression and pattern
//! positions.  Keep these tests small: the shared semantic descriptor is
//! exercised through the same completion/definition/signature paths clients
//! use for classes and namespaces.

use serde_json::{json, Value};
use tsp_lsp::position::LineIndex;
use tsp_lsp::LspServer;

fn request(server: &mut LspServer, id: i64, method: &str, params: Value) -> Value {
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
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

fn initialize(server: &mut LspServer) {
    let response = request(
        server,
        1,
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    );
    assert!(response.get("error").is_none(), "{response}");
}

fn open(server: &mut LspServer, uri: &str, text: &str) -> Value {
    notify(
        server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": uri,
                "languageId": "tsp",
                "version": 1,
                "text": text,
            }
        }),
    )
    .into_iter()
    .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
    .and_then(|message| message.get("params").cloned())
    .unwrap_or_else(|| json!({ "diagnostics": [] }))
}

fn completion(server: &mut LspServer, uri: &str, line: u32, character: u32) -> Value {
    request(
        server,
        2,
        "textDocument/completion",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        }),
    )["result"]
        .clone()
}

fn signature_help(server: &mut LspServer, uri: &str, line: u32, character: u32) -> Value {
    request(
        server,
        3,
        "textDocument/signatureHelp",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        }),
    )["result"]
        .clone()
}

fn labels(response: &Value) -> Vec<String> {
    response["items"]
        .as_array()
        .expect("completion items")
        .iter()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect()
}

fn position_at(text: &str, offset: usize) -> (u32, u32) {
    let prefix = &text[..offset];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() as u32;
    let character = prefix
        .rsplit_once('\n')
        .map_or(prefix.len(), |(_, tail)| tail.len());
    (line, character as u32)
}

#[test]
fn expression_enum_completion_preserves_identity_kind_and_payload_detail() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-completion.tsp";
    let source = r#"enum ArchitectureTarget { X86 = 0, Arm64 = 1 }
enum Shape { Circle(radius: Float), Square(side: Float) }
const target = ArchitectureTarget.
const shape = Shape.
"#;
    open(&mut server, uri, source);

    let target = completion(
        &mut server,
        uri,
        2,
        "const target = ArchitectureTarget.".len() as u32,
    );
    let target_item = target["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "X86")
        .expect("X86 completion");
    assert_eq!(target_item["kind"], 20);
    assert_eq!(
        target_item["detail"],
        "(enum member) ArchitectureTarget.X86 = 0"
    );
    assert_eq!(
        target_item["textEdit"],
        json!({
            "range": {
                "start": { "line": 2, "character": 34 },
                "end": { "line": 2, "character": 34 }
            },
            "newText": "X86"
        })
    );

    let shape = completion(&mut server, uri, 3, "const shape = Shape.".len() as u32);
    let shape_item = shape["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "Circle")
        .expect("Circle completion");
    assert_eq!(shape_item["kind"], 20);
    assert_eq!(
        shape_item["detail"],
        "(enum member) Shape.Circle(radius: Float)"
    );
}

#[test]
fn enum_pattern_completion_supports_bare_dot_partial_ranges_and_nominal_instances() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-pattern-completion.tsp";
    let source = r#"enum ArchitectureTarget { X86 = 0, Arm64 = 1 }
function choose(value: ArchitectureTarget): String {
  return match (value) {
    ArchitectureTarget. => "x",
    _ => "other"
  };
}
const value: ArchitectureTarget = ArchitectureTarget.X86;
const instance = value.
"#;
    let diagnostics = open(&mut server, uri, source);
    let diagnostic_messages: Vec<_> = diagnostics["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .collect();
    assert!(
        !diagnostic_messages
            .iter()
            .any(|message| message.contains("expected identifier after `.`")),
        "bare pattern dot produced a parser diagnostic: {diagnostic_messages:?}"
    );

    let pattern_line = 3;
    let pattern_prefix = "    ArchitectureTarget.";
    let pattern = completion(
        &mut server,
        uri,
        pattern_line,
        (pattern_prefix.len() + 1) as u32,
    );
    let pattern_labels = labels(&pattern);
    assert!(pattern_labels.contains(&"X86".to_string()), "{pattern}");
    assert!(pattern_labels.contains(&"Arm64".to_string()), "{pattern}");

    let partial_uri = "tsp://workspace/enum-pattern-partial.tsp";
    let partial_source = r#"enum ArchitectureTarget { X86 = 0, Arm64 = 1 }
function choose(value: ArchitectureTarget): String {
  return match (value) {
    ArchitectureTarget.X => "x",
    _ => "other"
  };
}
"#;
    open(&mut server, partial_uri, partial_source);
    let partial = completion(&mut server, partial_uri, 3, 24);
    let x86 = partial["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "X86")
        .expect("partial X86 completion");
    assert_eq!(x86["kind"], 20);
    assert_eq!(
        x86["textEdit"]["range"],
        json!({
            "start": { "line": 3, "character": 23 },
            "end": { "line": 3, "character": 24 }
        })
    );

    let instance = completion(&mut server, uri, 9, "const instance = value.".len() as u32);
    let instance_labels = labels(&instance);
    assert!(
        !instance_labels.contains(&"X86".to_string())
            && !instance_labels.contains(&"Arm64".to_string()),
        "nominal enum values must not expose static variants: {instance}"
    );
}

#[test]
fn completed_invalid_enum_pattern_keeps_missing_member_diagnostic() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-pattern-invalid.tsp";
    let source = r#"enum ArchitectureTarget { X86 = 0 }
function choose(value: ArchitectureTarget): String {
  return match (value) {
    ArchitectureTarget.NotThere => "x",
    _ => "other"
  };
}
"#;
    let diagnostics = open(&mut server, uri, source);
    let messages: Vec<_> = diagnostics["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("cannot find member `NotThere`")),
        "completed invalid enum pattern lost its diagnostic: {messages:?}"
    );
}

#[test]
fn tagged_enum_signature_help_uses_authored_parameters() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-signature.tsp";
    let source = r#"enum Shape { Circle(radius: Float, label?: String), Square(side: Float) }
const shape = Shape.Circle(
"#;
    open(&mut server, uri, source);
    let response = signature_help(
        &mut server,
        uri,
        1,
        "const shape = Shape.Circle(".len() as u32,
    );
    let signature = &response["signatures"][0];
    assert_eq!(
        signature["label"],
        "(enum member) Shape.Circle(radius: Float, label?: String)"
    );
    assert_eq!(
        signature["parameters"],
        json!([
            { "label": "radius: Float" },
            { "label": "label?: String" }
        ])
    );
}

#[test]
fn enum_completion_uses_the_macro_quote_and_interpolation_position_bridge() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-macro-origins.tsp";
    let source = r#"import { Node } from "std/ast"
enum Color { Red = 0, Green = 1 }
macro example(node: Node): Node {
  const local = Color.
  return quote {
    const inside = Color.
    const interpolated = ${Color.}
  }
}
"#;
    open(&mut server, uri, source);
    for needle in ["const local = Color.", "const inside = Color.", "${Color."] {
        let offset = source.find(needle).expect("enum member site") + needle.len();
        let (line, character) = position_at(source, offset);
        let response = completion(&mut server, uri, line, character);
        let names = labels(&response);
        assert!(
            names.iter().any(|name| name == "Red") && names.iter().any(|name| name == "Green"),
            "{needle}: {response}"
        );
        let red = response["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == "Red")
            .expect("Red completion");
        assert_eq!(red["kind"], 20);
    }
}

#[test]
fn enum_member_completion_keeps_utf16_ranges_after_an_emoji_prefix() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/enum-utf16.tsp";
    let source = r#"enum Color { Red = 0, Green = 1 }
const value = "😀"; const selected = Color.
"#;
    open(&mut server, uri, source);
    let offset = source.find("Color.").expect("enum member site") + "Color.".len();
    let position = LineIndex::new(source).position(source, offset as u32);
    let response = completion(&mut server, uri, position.line, position.character);
    let red = response["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "Red")
        .expect("Red completion");
    let expected = json!({ "line": position.line, "character": position.character });
    assert_eq!(red["textEdit"]["range"]["start"], expected);
    assert_eq!(red["textEdit"]["range"]["end"], expected);
}

fn semantic_tokens(server: &mut LspServer, uri: &str) -> Value {
    request(
        server,
        4,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    )["result"]
        .clone()
}

#[test]
fn enum_completion_and_semantic_tokens_refresh_after_same_file_and_dependency_edits() {
    let mut server = LspServer::new();
    initialize(&mut server);

    let same_uri = "tsp://workspace/enum-cache-same-file.tsp";
    let same_source = r#"enum ArchitectureTarget { X86 = 0 }
const selected = ArchitectureTarget.X86
const next = ArchitectureTarget.
"#;
    open(&mut server, same_uri, same_source);
    let same_before = completion(
        &mut server,
        same_uri,
        2,
        "const next = ArchitectureTarget.".len() as u32,
    );
    assert!(labels(&same_before).contains(&"X86".to_string()));
    assert!(!labels(&same_before).contains(&"Arm64".to_string()));
    let same_tokens_before = semantic_tokens(&mut server, same_uri);
    let same_result_id = same_tokens_before["resultId"].clone();
    assert!(same_tokens_before["data"]
        .as_array()
        .is_some_and(|data| !data.is_empty()));

    let same_source_updated = r#"enum ArchitectureTarget { Arm64 = 1 }
const selected = ArchitectureTarget.Arm64
const next = ArchitectureTarget.
"#;
    notify(
        &mut server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": same_uri, "version": 2 },
            "contentChanges": [{ "text": same_source_updated }],
        }),
    );
    let same_after = completion(
        &mut server,
        same_uri,
        2,
        "const next = ArchitectureTarget.".len() as u32,
    );
    let same_after_labels = labels(&same_after);
    assert!(same_after_labels.contains(&"Arm64".to_string()));
    assert!(!same_after_labels.contains(&"X86".to_string()));
    let same_tokens_after = semantic_tokens(&mut server, same_uri);
    assert_ne!(same_tokens_after["resultId"], same_result_id);
    assert_ne!(same_tokens_after["data"], same_tokens_before["data"]);

    let dep_uri = "tsp://workspace/enum-cache-dependency.tsp";
    let main_uri = "tsp://workspace/enum-cache-main.tsp";
    server
        .workspace_mut()
        .set_virtual(dep_uri, "export enum ArchitectureTarget { X86 = 0 }\n");
    let main_source = r#"import { ArchitectureTarget } from "./enum-cache-dependency.tsp"
const selected = ArchitectureTarget.X86
const next = ArchitectureTarget.
"#;
    open(&mut server, main_uri, main_source);
    let dependency_before = completion(
        &mut server,
        main_uri,
        2,
        "const next = ArchitectureTarget.".len() as u32,
    );
    assert!(labels(&dependency_before).contains(&"X86".to_string()));
    let dependency_tokens_before = semantic_tokens(&mut server, main_uri);
    let dependency_result_id = dependency_tokens_before["resultId"].clone();

    server
        .workspace_mut()
        .set_virtual(dep_uri, "export enum ArchitectureTarget { Arm64 = 1 }\n");
    let dependency_after = completion(
        &mut server,
        main_uri,
        2,
        "const next = ArchitectureTarget.".len() as u32,
    );
    let dependency_after_labels = labels(&dependency_after);
    assert!(dependency_after_labels.contains(&"Arm64".to_string()));
    assert!(!dependency_after_labels.contains(&"X86".to_string()));
    let dependency_tokens_after = semantic_tokens(&mut server, main_uri);
    assert_ne!(dependency_tokens_after["resultId"], dependency_result_id);
    assert_ne!(
        dependency_tokens_after["data"],
        dependency_tokens_before["data"]
    );
}
