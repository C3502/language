//! Table-driven coverage for the LSP editing-assistance trio.

use std::path::PathBuf;

use serde_json::{json, Value};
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
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("missing result for {method}"))
}

fn initialize(server: &mut LspServer) {
    let response = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "processId": null, "rootUri": null, "capabilities": {} },
        }))
        .into_iter()
        .find(|message| message.get("id").is_some())
        .expect("initialize response");
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
    );
}

fn open(server: &mut LspServer, uri: &str, text: &str) {
    let messages = server.handle_message(json!({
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
    }));
    assert!(
        messages
            .iter()
            .any(|message| message["method"] == "textDocument/publishDiagnostics"),
        "didOpen did not publish diagnostics: {messages:?}"
    );
}

fn repo_stdlib_dir() -> PathBuf {
    std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib"))
        .expect("canonical stdlib directory")
}

fn server_with_stdlib() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib_dir()));
    initialize(&mut server);
    server
}

fn source_and_cursor(marked: &str) -> (String, Value) {
    let offset = marked.find('|').expect("cursor marker");
    let source = marked.replace('|', "");
    let prefix = &source[..offset];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    (source, json!({ "line": line, "character": character }))
}

fn position_at(source: &str, needle: &str) -> Value {
    let offset = source.find(needle).expect("needle");
    let prefix = &source[..offset];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    json!({ "line": line, "character": character })
}

fn full_range(source: &str) -> Value {
    let line = source.matches('\n').count() as u32;
    let character = source.rsplit_once('\n').map_or_else(
        || source.encode_utf16().count() as u32,
        |(_, tail)| tail.encode_utf16().count() as u32,
    );
    json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": line, "character": character },
    })
}

fn signature(server: &mut LspServer, uri: &str, position: Value) -> Value {
    request(
        server,
        10,
        "textDocument/signatureHelp",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
        }),
    )
}

#[test]
fn signature_help_matrix_tracks_call_boundaries_and_special_callees() {
    let cases = [
        (
            "nested-inner",
            "function inner(first: Int, second: Int): Int { return first }\n\
             function outer(first: Int, second: Int): Int { return first }\n\
             outer(inner(1, |2), 2)",
            "inner",
            1,
        ),
        (
            "nested-outer",
            "function inner(first: Int, second: Int): Int { return first }\n\
             function outer(first: Int, second: Int): Int { return first }\n\
             outer(inner(1, 2), |3)",
            "outer",
            1,
        ),
        (
            "overloaded",
            "function pick(value: Int): Int { return value }\n\
             function pick(value: String, other: String): String { return value }\n\
             pick(\"x\", |\"y\")",
            "pick",
            1,
        ),
        (
            "unclosed-eof",
            "function foo(first: Int, second: Int): Int { return first }\nfoo(1, |",
            "foo",
            1,
        ),
        (
            "unclosed-before-block-end",
            "function foo(first: Int, second: Int): Int { return first }\n\
             function run(): Int { foo(1, | }",
            "foo",
            1,
        ),
        (
            "spread",
            "function foo(first: Int, second: Int, ...args: Int[]): Int { return first }\n\
             let xs: Int[] = []\nfoo(...xs, |)",
            "foo",
            1,
        ),
        (
            "rest-clamp",
            "function foo(first: Int, ...args: Int[]): Int { return first }\nfoo(1, 2, 3, |)",
            "foo",
            1,
        ),
        (
            "keyword-method",
            "class S { match(value: Int, other: Int): Int { return value } }\n\
             let s = S()\ns.match(|)",
            "match",
            0,
        ),
        (
            "constructor",
            "class Foo { constructor(value: Int, other: Int) {} }\nnew Foo(|)",
            "constructor Foo",
            0,
        ),
        (
            "constructor-without-new",
            "class Foo { constructor(value: Int, other: Int) {} }\nFoo(|)",
            "constructor Foo",
            0,
        ),
        (
            "tagged-enum",
            "enum Shape { Circle(radius: Int, detail: Int) }\nShape.Circle(|)",
            "Circle",
            0,
        ),
        (
            "static-method",
            "import { Int } from \"std\"\nInt.parse(|)",
            "parse",
            0,
        ),
        (
            "trailing-closure",
            "function withBody(value: Int, other: Int): Int { return value }\n\
             withBody(1) { | }",
            "withBody",
            0,
        ),
    ];

    for (index, (name, marked, label, active)) in cases.into_iter().enumerate() {
        let (source, cursor) = source_and_cursor(marked);
        let mut server = LspServer::new();
        initialize(&mut server);
        let uri = format!("tsp://workspace/signature-{name}.tsp");
        open(&mut server, &uri, &source);
        let help = signature(&mut server, &uri, cursor);
        assert!(
            help["signatures"]
                .as_array()
                .is_some_and(|signatures| signatures.iter().any(|item| {
                    item["label"]
                        .as_str()
                        .is_some_and(|value| value.contains(label))
                })),
            "{name}: expected signature containing {label:?}, got {help}"
        );
        assert_eq!(
            help["activeParameter"], active,
            "{name}: unexpected active parameter in {help}"
        );
        assert!(
            help["activeSignature"].is_number(),
            "{name}: missing active signature in {help}"
        );
        let _ = index;
    }
}

#[test]
fn signature_help_renders_inferred_forward_call_return_type() {
    let source = r#"
const value: String = bucket(1);
function bucket(score: Int) { return "low"; }
bucket(|1);
"#;
    let (source, cursor) = source_and_cursor(source);
    let mut server = server_with_stdlib();
    initialize(&mut server);
    let uri = "tsp://workspace/inferred-signature.tsp";
    open(&mut server, uri, &source);
    let help = signature(&mut server, uri, cursor);
    assert!(
        help["signatures"].as_array().is_some_and(|signatures| {
            signatures.iter().any(|item| {
                item["label"]
                    .as_str()
                    .is_some_and(|label| label.contains("function bucket(score: Int): String"))
            })
        }),
        "expected inferred return type in signature help: {help}"
    );
}

#[test]
fn inlay_hint_matrix_handles_names_ranges_unicode_and_incomplete_calls() {
    let source = "\
function add(left: Int, right: Int): Int { return left + right }\n\
class S { match(value: Int): Int { return value } }\n\
let s = S()\n\
let 名😀 = add(1, 2)\n\
let same = add(left, 2)\n\
let chained = s.match(2)\n\
let xs: Int[] = []\n\
let spread = add(...xs)\n\
let maybe: S | undefined = undefined\n\
let optional = maybe?.match(2)\n\
let incomplete = add(1,\n";
    let uri = "tsp://workspace/inlay-matrix.tsp";
    let mut server = server_with_stdlib();
    open(&mut server, uri, source);

    let hints = request(
        &mut server,
        20,
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": full_range(source),
        }),
    );
    let hints = hints.as_array().expect("inlay hints array");
    let labels: Vec<&str> = hints
        .iter()
        .filter_map(|hint| hint["label"].as_str())
        .collect();
    assert!(labels.contains(&"left:"), "missing left hint: {hints:?}");
    assert!(labels.contains(&"right:"), "missing right hint: {hints:?}");
    assert!(labels.contains(&"value:"), "missing method hint: {hints:?}");
    assert_eq!(
        labels.iter().filter(|label| **label == "left:").count(),
        1,
        "matching identifier should suppress a redundant left hint: {hints:?}"
    );
    assert!(
        hints.iter().any(|hint| hint["label"] == ": Int"),
        "missing unicode-line type hint: {hints:?}"
    );

    let narrow = request(
        &mut server,
        21,
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_at(source, "let chained"),
                "end": position_at(source, "let incomplete"),
            },
        }),
    );
    assert!(
        narrow.as_array().is_some_and(|items| {
            items.iter().all(|hint| {
                hint["position"]["line"]
                    .as_u64()
                    .is_some_and(|line| (5..=10).contains(&line))
            })
        }),
        "range filtering leaked hints outside the requested line: {narrow}"
    );
}

#[test]
fn code_action_matrix_imports_stdlib_and_workspace_symbols_without_bad_actions() {
    let mut server = server_with_stdlib();
    let lib_uri = "tsp://workspace/lib.tsp";
    let main_uri = "tsp://workspace/main.tsp";
    let lib_source = "\
export class WorkspaceThing {}\n\
export interface WorkspaceType {}\n\
export function helper(): Int { return 1 }\n";
    let main_source = "\
import { Existing } from \"std/collections\"\n\
import type { ExistingType } from \"std/collections\"\n\
let map: Map<String, Int> = Map()\n\
let array: Array<Int> = []\n\
let local = WorkspaceThing()\n\
let typed: WorkspaceType\n\
let qualified: Int.Int8\n";
    open(&mut server, lib_uri, lib_source);
    open(&mut server, main_uri, main_source);

    let actions = request(
        &mut server,
        30,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": main_uri },
            "range": full_range(main_source),
            "context": { "diagnostics": [] },
        }),
    );
    let actions = actions.as_array().expect("code actions array");
    let texts: Vec<&str> = actions
        .iter()
        .filter_map(|action| action.pointer("/edit/changes").and_then(Value::as_object))
        .flat_map(|changes| changes.values())
        .flat_map(Value::as_array)
        .filter_map(|edits| edits.first())
        .filter_map(|edit| edit["newText"].as_str())
        .collect();
    assert!(
        texts.iter().any(|text| text.contains("Map")),
        "missing stdlib Map action: {actions:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Array")),
        "missing stdlib Array action: {actions:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("WorkspaceThing")),
        "missing workspace export action: {actions:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("import type { WorkspaceType }")),
        "workspace type action must preserve type-only imports: {actions:?}"
    );
    assert!(
        !texts.iter().any(|text| text.contains("Int8")),
        "qualified Int.Int8 produced a bogus import action: {actions:?}"
    );

    let clean = "let value = 1\n";
    let clean_uri = "tsp://workspace/clean.tsp";
    open(&mut server, clean_uri, clean);
    let clean_actions = request(
        &mut server,
        31,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": clean_uri },
            "range": full_range(clean),
            "context": { "diagnostics": [] },
        }),
    );
    assert_eq!(
        clean_actions,
        json!([]),
        "clean diagnostics must have no actions"
    );
}
