//! End-to-end tests for the modern LSP capabilities advertised by
//! `crates/tsp-lsp/src/server.rs`: document highlight, folding, selection
//! ranges, document links, type definition, workspace symbols, inlay hints,
//! range/delta semantic tokens, prefix-filtered and module-path completion,
//! and workspace-wide references/rename over unopened disk files.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tsp_lsp::handlers::semantic_tokens::{TOKEN_MODIFIERS, TOKEN_TYPES};
use tsp_lsp::position::{path_to_uri, LineIndex, Position};
use tsp_lsp::LspServer;

use common::{decode_tokens, open, position_at, position_in, repo_stdlib};

fn request_message(server: &mut LspServer, id: u64, method: &str, params: Value) -> Value {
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

fn result(server: &mut LspServer, id: u64, method: &str, params: Value) -> Value {
    let response = request_message(server, id, method, params);
    assert!(
        response.get("error").is_none(),
        "{method} failed: {response}"
    );
    response
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("missing result for {method}: {response}"))
}

fn initialize_server(server: &mut LspServer, root: Option<&Path>, capabilities: Value) -> Value {
    let root_uri = root.map(|root| path_to_uri(&root.to_string_lossy(), false));
    let response = request_message(
        server,
        1,
        "initialize",
        json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": capabilities,
        }),
    );
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
    );
    response["result"].clone()
}

fn server_with_stdlib() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(&mut server, None, json!({}));
    server
}

static NEXT_WORKSPACE: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let counter = NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "tsp-lsp-modern-{label}-{}-{nanos}-{counter}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self {
            root: std::fs::canonicalize(&root).expect("canonical temp workspace"),
        }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn write(&self, relative: &str, source: &str) -> PathBuf {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create temp subdirectory");
        }
        std::fs::write(&path, source).expect("write temp file");
        path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn path_uri(path: &Path) -> String {
    path_to_uri(&path.to_string_lossy(), false)
}

/// Returns the source text covered by an LSP range.
fn range_text(source: &str, range: &Value) -> String {
    let line_index = LineIndex::new(source);
    let start = Position::from_json(&range["start"]).expect("range start");
    let end = Position::from_json(&range["end"]).expect("range end");
    let from = line_index.offset(source, start) as usize;
    let to = line_index.offset(source, end) as usize;
    source[from..to].to_string()
}

fn data_u64(response: &Value) -> Vec<u64> {
    response
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("missing semantic token data: {response}"))
        .iter()
        .map(|value| value.as_u64().expect("u32 token value"))
        .collect()
}

#[test]
fn capabilities_match_routed_handlers_and_unknown_methods_fail() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    let init = initialize_server(&mut server, None, json!({}));
    let caps = &init["capabilities"];

    assert_eq!(caps["textDocumentSync"]["openClose"], json!(true));
    assert_eq!(caps["textDocumentSync"]["change"], json!(2));
    assert_eq!(
        caps["textDocumentSync"]["save"],
        json!({ "includeText": true })
    );
    for provider in [
        "hoverProvider",
        "definitionProvider",
        "typeDefinitionProvider",
        "referencesProvider",
        "documentHighlightProvider",
        "foldingRangeProvider",
        "selectionRangeProvider",
        "documentSymbolProvider",
        "workspaceSymbolProvider",
        "inlayHintProvider",
    ] {
        assert_eq!(caps[provider], json!(true), "{provider}");
    }
    assert_eq!(
        caps["documentLinkProvider"],
        json!({ "resolveProvider": false })
    );
    assert_eq!(
        caps["completionProvider"],
        json!({ "triggerCharacters": [".", "@", "/", "\""] })
    );
    assert_eq!(
        caps["signatureHelpProvider"],
        json!({ "triggerCharacters": ["(", ","] })
    );
    assert_eq!(caps["renameProvider"], json!({ "prepareProvider": true }));
    assert_eq!(
        caps["codeActionProvider"],
        json!({ "codeActionKinds": ["quickfix"] })
    );
    assert_eq!(
        caps["semanticTokensProvider"]["legend"]["tokenTypes"],
        json!(TOKEN_TYPES)
    );
    assert_eq!(
        caps["semanticTokensProvider"]["legend"]["tokenModifiers"],
        json!(TOKEN_MODIFIERS)
    );
    assert_eq!(
        caps["semanticTokensProvider"]["full"],
        json!({ "delta": true })
    );
    assert_eq!(caps["semanticTokensProvider"]["range"], json!(true));

    // Every advertised provider must be routed: a request with minimal params
    // may return an empty/null result or a parameter error, never -32601.
    let uri = "tsp://workspace/capabilities.tsp";
    open(&mut server, uri, "let value = 1\n");
    let position = json!({ "line": 0, "character": 4 });
    let range = json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": 0, "character": 5 },
    });
    let routed = [
        (
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/definition",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/typeDefinition",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/references",
            json!({
                "textDocument": { "uri": uri },
                "position": position,
                "context": { "includeDeclaration": true },
            }),
        ),
        (
            "textDocument/documentHighlight",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/documentLink",
            json!({ "textDocument": { "uri": uri } }),
        ),
        (
            "textDocument/foldingRange",
            json!({ "textDocument": { "uri": uri } }),
        ),
        (
            "textDocument/selectionRange",
            json!({ "textDocument": { "uri": uri }, "positions": [position.clone()] }),
        ),
        (
            "textDocument/completion",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/signatureHelp",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/prepareRename",
            json!({ "textDocument": { "uri": uri }, "position": position }),
        ),
        (
            "textDocument/rename",
            json!({ "textDocument": { "uri": uri }, "position": position, "newName": "renamed" }),
        ),
        (
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": range,
                "context": { "diagnostics": [] },
            }),
        ),
        (
            "textDocument/documentSymbol",
            json!({ "textDocument": { "uri": uri } }),
        ),
        ("workspace/symbol", json!({ "query": "" })),
        (
            "textDocument/inlayHint",
            json!({ "textDocument": { "uri": uri }, "range": range }),
        ),
        (
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
        ),
        (
            "textDocument/semanticTokens/range",
            json!({ "textDocument": { "uri": uri }, "range": range }),
        ),
        (
            "textDocument/semanticTokens/full/delta",
            json!({
                "textDocument": { "uri": uri },
                "previousResultId": "missing",
            }),
        ),
    ];
    for (index, (method, params)) in routed.into_iter().enumerate() {
        let response = request_message(&mut server, 100 + index as u64, method, params);
        assert_ne!(
            response.pointer("/error/code"),
            Some(&json!(-32601)),
            "advertised method {method} must be routed: {response}"
        );
    }

    for method in [
        "textDocument/formatting",
        "textDocument/prepareCallHierarchy",
        "textDocument/typeHierarchy",
        "workspace/didChangeWorkspaceFolders",
    ] {
        let response = request_message(&mut server, 900, method, json!({}));
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32601)),
            "unadvertised method {method} must be method-not-found: {response}"
        );
    }
}

#[test]
fn document_highlight_marks_reads_and_writes() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/highlight.tsp";
    let source = "\
let count = 0

function bump(): Int {
  count = count + 1
  return count
}
";
    open(&mut server, uri, source);

    let cursor = position_in(source, "count = count + 1", "count");
    let highlights = result(
        &mut server,
        2,
        "textDocument/documentHighlight",
        json!({ "textDocument": { "uri": uri }, "position": cursor }),
    );
    let highlights = highlights.as_array().expect("highlight array");

    let find = |context: &str, needle: &str| {
        let expected = position_in(source, context, needle);
        highlights
            .iter()
            .find(|highlight| highlight["range"]["start"] == expected)
            .unwrap_or_else(|| panic!("no highlight starting at {expected} in {highlights:?}"))
    };

    assert_eq!(find("let count = 0", "count")["kind"], 3);
    assert_eq!(find("count = count + 1", "count")["kind"], 3);
    assert_eq!(find("return count", "count")["kind"], 2);

    let assignment = source.find("count = count + 1").expect("assignment");
    let read_position = position_at(source, assignment + "count = ".len());
    let read = highlights
        .iter()
        .find(|highlight| highlight["range"]["start"] == read_position)
        .unwrap_or_else(|| panic!("missing assignment read highlight: {highlights:?}"));
    assert_eq!(read["kind"], 2);
}

#[test]
fn document_symbol_includes_interface_call_and_construct_signatures() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/interface_symbols.tsp";
    let source = "\
interface Factory {
  (value: Int): Int
  new (value: Int): Factory
  label(): String
}
";
    open(&mut server, uri, source);

    let symbols = result(
        &mut server,
        2,
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": uri } }),
    );
    let factory = symbols
        .as_array()
        .expect("document symbols")
        .iter()
        .find(|symbol| symbol["name"] == "Factory")
        .unwrap_or_else(|| panic!("missing Factory interface symbol: {symbols}"));
    let children = factory["children"]
        .as_array()
        .expect("interface member children");
    assert!(
        children
            .iter()
            .any(|child| child["name"] == "call" && child["kind"] == 6),
        "expected interface call signature in outline: {children:?}"
    );
    assert!(
        children
            .iter()
            .any(|child| child["name"] == "new" && child["kind"] == 9),
        "expected interface construct signature in outline: {children:?}"
    );
    assert!(
        children
            .iter()
            .any(|child| child["name"] == "label" && child["kind"] == 6),
        "expected interface method in outline: {children:?}"
    );
}

#[test]
fn folding_range_covers_comments_and_nested_blocks() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/folding.tsp";
    let source = "\
/**
 * Header comment.
 */
function outer(): Int {
  if (true) {
    return 1
  }
  return 0
}
";
    open(&mut server, uri, source);

    let ranges = result(
        &mut server,
        2,
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": uri } }),
    );
    let ranges = ranges.as_array().expect("folding range array");

    let has = |start: u64, end: u64, kind: Option<&str>| {
        ranges.iter().any(|range| {
            range["startLine"] == json!(start)
                && range["endLine"] == json!(end)
                && kind.is_none_or(|kind| range["kind"] == json!(kind))
        })
    };
    assert!(
        has(0, 2, Some("comment")),
        "expected comment fold over lines 0-2: {ranges:?}"
    );
    assert!(
        has(3, 8, None),
        "expected function fold over lines 3-8: {ranges:?}"
    );
    assert!(
        has(4, 6, None),
        "expected nested if-block fold over lines 4-6: {ranges:?}"
    );
}

#[test]
fn selection_range_returns_strictly_nested_ast_chain() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/selection.tsp";
    let source = "\
function sum(left: Int, right: Int): Int {
  return left + right
}
let total = sum(1, 2)
";
    open(&mut server, uri, source);

    let cursor = position_in(source, "return left + right", "left");
    let response = result(
        &mut server,
        2,
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": uri }, "positions": [cursor.clone()] }),
    );
    let node = &response[0];
    let mut chain: Vec<((u64, u64), (u64, u64))> = Vec::new();
    let mut current = Some(node);
    while let Some(value) = current {
        let range = &value["range"];
        let start = (
            range["start"]["line"].as_u64().expect("start line"),
            range["start"]["character"].as_u64().expect("start char"),
        );
        let end = (
            range["end"]["line"].as_u64().expect("end line"),
            range["end"]["character"].as_u64().expect("end char"),
        );
        chain.push((start, end));
        current = value.get("parent");
    }
    assert!(
        chain.len() >= 4,
        "expected token/expression/statement/function/root chain, got {chain:?}"
    );
    assert_eq!(
        chain[0].0,
        (
            cursor["line"].as_u64().expect("cursor line"),
            cursor["character"].as_u64().expect("cursor char"),
        ),
        "innermost selection must start at the token"
    );
    for pair in chain.windows(2) {
        let child = pair[0];
        let parent = pair[1];
        assert!(
            parent.0 <= child.0 && parent.1 >= child.1 && parent != child,
            "parent {parent:?} must strictly contain child {child:?} in {chain:?}"
        );
    }
    let root = *chain.last().expect("root selection");
    assert_eq!(root.0, (0, 0), "outermost selection spans the module");
}

#[test]
fn document_links_resolve_relative_and_stdlib_imports() {
    let workspace = TempWorkspace::new("links");
    workspace.write("dep.tsp", "export function helper(): Int { return 1 }\n");
    let dep_path = workspace.path().join("dep.tsp");
    let main_source = "\
import { helper } from \"./dep.tsp\"
import { Console } from \"std/process\"

let value = helper()
Console.info(\"ok\")
";
    let main_path = workspace.write("main.tsp", main_source);
    let main_uri = path_uri(&main_path);

    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(&mut server, Some(workspace.path()), json!({}));
    open(&mut server, &main_uri, main_source);

    let links = result(
        &mut server,
        2,
        "textDocument/documentLink",
        json!({ "textDocument": { "uri": main_uri } }),
    );
    let links = links.as_array().expect("document link array");
    assert_eq!(links.len(), 2, "{links:?}");

    let relative = links
        .iter()
        .find(|link| link["target"] == json!(path_uri(&dep_path)))
        .unwrap_or_else(|| panic!("missing relative link in {links:?}"));
    assert!(
        range_text(main_source, &relative["range"]).contains("./dep.tsp"),
        "relative link range: {relative}"
    );

    let stdlib = links
        .iter()
        .find(|link| {
            link["target"]
                .as_str()
                .is_some_and(|target| target.ends_with("stdlib/std/process.d.tsp"))
        })
        .unwrap_or_else(|| panic!("missing stdlib link in {links:?}"));
    assert!(
        range_text(main_source, &stdlib["range"]).contains("std/process"),
        "stdlib link range: {stdlib}"
    );
}

#[test]
fn type_definition_jumps_to_nominal_type_declaration() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/type_definition.tsp";
    let source = "\
interface Shape {
  area(): Int
}

class Circle implements Shape {
  area(): Int { return 1 }
}

function describe(shape: Shape): Int {
  return shape.area()
}

let circle = Circle()
";
    open(&mut server, uri, source);

    let shape_decl = position_in(source, "interface Shape", "Shape");
    let circle_decl = position_in(source, "class Circle", "Circle");

    // Parameter declaration and usage both point at the `Shape` interface.
    for cursor in [
        position_in(source, "function describe(shape: Shape)", "shape"),
        position_in(source, "return shape.area()", "shape"),
    ] {
        let target = result(
            &mut server,
            2,
            "textDocument/typeDefinition",
            json!({ "textDocument": { "uri": uri }, "position": cursor }),
        );
        assert_eq!(target["uri"], uri, "{target}");
        assert_eq!(target["range"]["start"], shape_decl, "{target}");
    }

    // The inferred type of `Circle()` is the `Circle` class declaration.
    let call = position_in(source, "let circle = Circle()", "Circle");
    let target = result(
        &mut server,
        3,
        "textDocument/typeDefinition",
        json!({ "textDocument": { "uri": uri }, "position": call }),
    );
    assert_eq!(target["uri"], uri, "{target}");
    assert_eq!(target["range"]["start"], circle_decl, "{target}");
}

#[test]
fn workspace_symbol_searches_open_and_unopened_modules_case_insensitively() {
    let workspace = TempWorkspace::new("symbols");
    let other_path = workspace.write(
        "other.tsp",
        "\
export function findTarget(): Int { return 1 }

export class UniqueWidget {}
",
    );
    let main_source = "\
function localHelper(): Int { return 2 }

let value = localHelper()
";
    let main_path = workspace.write("main.tsp", main_source);
    let main_uri = path_uri(&main_path);

    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(&mut server, Some(workspace.path()), json!({}));
    open(&mut server, &main_uri, main_source);

    let symbols = result(
        &mut server,
        2,
        "workspace/symbol",
        json!({ "query": "FINDTARGET" }),
    );
    let symbols = symbols.as_array().expect("workspace symbol array");
    assert_eq!(symbols.len(), 1, "{symbols:?}");
    assert_eq!(symbols[0]["name"], "findTarget");
    assert_eq!(symbols[0]["location"]["uri"], path_uri(&other_path));

    let widgets = result(
        &mut server,
        3,
        "workspace/symbol",
        json!({ "query": "unique" }),
    );
    assert!(
        widgets
            .as_array()
            .expect("widget symbols")
            .iter()
            .any(|symbol| symbol["name"] == "UniqueWidget" && symbol["kind"] == 5),
        "expected Class symbol for UniqueWidget: {widgets}"
    );

    let local = result(
        &mut server,
        4,
        "workspace/symbol",
        json!({ "query": "localhelper" }),
    );
    assert!(
        local
            .as_array()
            .expect("local symbols")
            .iter()
            .any(|symbol| {
                symbol["name"] == "localHelper" && symbol["location"]["uri"] == json!(main_uri)
            }),
        "expected open-document symbol localHelper: {local}"
    );
}

#[test]
fn inlay_hints_report_inferred_types_and_call_parameter_names() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/inlay.tsp";
    let source = "\
function add(left: Int, right: Int): Int {
  return left + right
}

let total = add(1, 2)
";
    open(&mut server, uri, source);

    let hints = result(
        &mut server,
        2,
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 5, "character": 0 },
            },
        }),
    );
    let hints = hints.as_array().expect("inlay hint array");

    let total_end = position_at(source, source.find("total").expect("total") + "total".len());
    let type_hint = hints
        .iter()
        .find(|hint| hint["kind"] == 1 && hint["label"] == ": Int")
        .unwrap_or_else(|| panic!("missing inferred type hint in {hints:?}"));
    assert_eq!(type_hint["position"], total_end, "{type_hint}");

    let arg_one = position_at(
        source,
        source.find("add(1").expect("add call") + "add(".len(),
    );
    let arg_two = position_at(
        source,
        source.find("add(1, 2").expect("add call") + "add(1, ".len(),
    );
    let parameter = |label: &str, position: &Value| {
        hints.iter().any(|hint| {
            hint["kind"] == 2
                && hint["label"] == json!(label)
                && &hint["position"] == position
                && hint["paddingRight"] == json!(true)
        })
    };
    assert!(
        parameter("left:", &arg_one),
        "missing left: parameter hint in {hints:?}"
    );
    assert!(
        parameter("right:", &arg_two),
        "missing right: parameter hint in {hints:?}"
    );
    assert_eq!(hints.len(), 3, "unexpected extra hints: {hints:?}");
}

#[test]
fn semantic_tokens_range_and_delta_edit_encoding() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/tokens.tsp";
    let source = "\
class Counter {
  count: Int = 0
  increment(): Int {
    return this.count + 1
  }
}
let counter = Counter()
";
    open(&mut server, uri, source);

    let full = result(
        &mut server,
        2,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    );
    let result_id = full["resultId"]
        .as_str()
        .expect("full resultId")
        .to_string();
    let first_data = data_u64(&full);
    assert!(!first_data.is_empty(), "full tokens must not be empty");
    let decoded = decode_tokens(source, &first_data);
    assert!(
        decoded
            .iter()
            .any(|token| token.text == "Counter" && token.token_type == "class"),
        "full tokens should classify Counter as a class: {decoded:?}"
    );

    // Range request: only lines 0..2 are in range, so `increment` and below
    // must be excluded while early declarations remain.
    let range = result(
        &mut server,
        3,
        "textDocument/semanticTokens/range",
        json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 2, "character": 0 },
            },
        }),
    );
    let range_data = data_u64(&range);
    assert!(!range_data.is_empty(), "range tokens must not be empty");
    let range_tokens = decode_tokens(source, &range_data);
    assert!(
        range_tokens.iter().all(|token| token.line < 2),
        "range tokens escaped the requested range: {range_tokens:?}"
    );
    assert!(
        range_tokens
            .iter()
            .any(|token| token.text == "Counter" && token.token_type == "class"),
        "range tokens must include Counter: {range_tokens:?}"
    );
    assert!(
        range_tokens.iter().any(|token| token.text == "count"),
        "range tokens must include count: {range_tokens:?}"
    );

    // Edit the document to add a new function, then request a delta against
    // the cached full result and reconstruct the new token stream.
    let edited = format!("{source}\nfunction helper(value: Int): Int {{ return value }}\n");
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": edited }],
        },
    }));
    let delta = result(
        &mut server,
        4,
        "textDocument/semanticTokens/full/delta",
        json!({
            "textDocument": { "uri": uri },
            "previousResultId": result_id,
        }),
    );
    let new_id = delta["resultId"].as_str().expect("delta resultId");
    assert_ne!(new_id, result_id, "delta must issue a fresh resultId");
    let edits = delta["edits"].as_array().expect("delta edits array");
    assert!(
        !edits.is_empty(),
        "edit must produce a token delta: {delta}"
    );

    let mut reconstructed = first_data.clone();
    for edit in edits {
        let start = edit["start"].as_u64().expect("edit start") as usize;
        let delete_count = edit["deleteCount"].as_u64().expect("deleteCount") as usize;
        let insertion: Vec<u64> = edit
            .get("data")
            .and_then(Value::as_array)
            .map(|data| data.iter().map(|value| value.as_u64().unwrap()).collect())
            .unwrap_or_default();
        reconstructed.splice(start..start + delete_count, insertion);
    }

    let full_after = result(
        &mut server,
        5,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    );
    let expected_after = data_u64(&full_after);
    assert_eq!(
        reconstructed, expected_after,
        "applying delta edits must reproduce the new full encoding"
    );

    // Unknown previous result IDs fall back to a full token payload.
    let fallback = result(
        &mut server,
        6,
        "textDocument/semanticTokens/full/delta",
        json!({
            "textDocument": { "uri": uri },
            "previousResultId": "unknown-result-id",
        }),
    );
    assert!(fallback.get("edits").is_none(), "{fallback}");
    assert_eq!(data_u64(&fallback), expected_after);
}

#[test]
fn completion_filters_by_prefix_with_text_edit() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/prefix.tsp";
    let source = "\
function handler(): Int {
  return 1
}

let value = HAND
";
    open(&mut server, uri, source);

    let hand_start = source.find("HAND").expect("HAND");
    // Cursor after `HAN`: prefix filtering is case-insensitive.
    let cursor = position_at(source, hand_start + "HAN".len());
    let response = result(
        &mut server,
        2,
        "textDocument/completion",
        json!({ "textDocument": { "uri": uri }, "position": cursor }),
    );
    let items = response["items"].as_array().expect("completion items");
    assert!(!items.is_empty(), "expected prefix matches: {response}");

    for item in items {
        let label = item["label"].as_str().expect("completion label");
        assert!(
            label.to_lowercase().starts_with("han"),
            "item `{label}` does not match prefix: {item}"
        );
        assert!(
            item.get("textEdit").is_some(),
            "every completion item must carry a textEdit: {item}"
        );
    }

    let handler = items
        .iter()
        .find(|item| item["label"] == "handler")
        .unwrap_or_else(|| panic!("missing `handler` completion in {items:?}"));
    let edit = &handler["textEdit"];
    assert_eq!(edit["newText"], "handler");
    assert_eq!(edit["range"]["start"], position_at(source, hand_start));
    assert_eq!(edit["range"]["end"], cursor);
}

#[test]
fn completion_offers_relative_and_stdlib_module_paths() {
    let workspace = TempWorkspace::new("module-path");
    workspace.write("dep.tsp", "export function helper(): Int { return 1 }\n");
    workspace.write(
        "nested/other.tsp",
        "export function other(): Int { return 2 }\n",
    );
    let relative_source = "import { helper } from \"./\"\n";
    let relative_path = workspace.write("main.tsp", relative_source);
    let relative_uri = path_uri(&relative_path);

    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(&mut server, Some(workspace.path()), json!({}));
    open(&mut server, &relative_uri, relative_source);

    let prefix_start = relative_source.find("\"./\"").expect("string start") + 1;
    let cursor = position_at(relative_source, prefix_start + "./".len());
    let response = result(
        &mut server,
        2,
        "textDocument/completion",
        json!({ "textDocument": { "uri": relative_uri }, "position": cursor }),
    );
    let items = response["items"].as_array().expect("module path items");
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        labels.contains(&"./dep"),
        "expected ./dep in module completions: {labels:?}"
    );
    assert!(
        labels.contains(&"./nested/other"),
        "expected ./nested/other in module completions: {labels:?}"
    );

    let dep = items
        .iter()
        .find(|item| item["label"] == "./dep")
        .expect("./dep item");
    assert_eq!(dep["textEdit"]["newText"], "./dep");
    assert_eq!(
        dep["textEdit"]["range"]["start"],
        position_at(relative_source, prefix_start)
    );
    let closing_quote = relative_source[prefix_start..]
        .find('"')
        .expect("closing quote")
        + prefix_start;
    assert_eq!(
        dep["textEdit"]["range"]["end"],
        position_at(relative_source, closing_quote)
    );

    // Standard-library specifiers complete inside `from "std/..."`.
    let std_source = "import { Console } from \"std/\"\n";
    let std_uri = "tsp://workspace/std-path.tsp";
    open(&mut server, std_uri, std_source);
    let std_quote = std_source.find("\"std/\"").expect("std string") + 1;
    let std_cursor = position_at(std_source, std_quote + "std/".len());
    let std_response = result(
        &mut server,
        3,
        "textDocument/completion",
        json!({ "textDocument": { "uri": std_uri }, "position": std_cursor }),
    );
    let std_labels: Vec<&str> = std_response["items"]
        .as_array()
        .expect("stdlib module items")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        std_labels.contains(&"std/process"),
        "expected std/process in stdlib completions: {std_labels:?}"
    );
}

#[test]
fn references_and_rename_include_unopened_workspace_files() {
    let workspace = TempWorkspace::new("workspace-refs");
    let decl_source = "export function shared(): Int { return 1 }\n";
    let decl_path = workspace.write("a.tsp", decl_source);
    let open_source = "\
import { shared } from \"./a.tsp\"

let value = shared()
";
    let open_path = workspace.write("b.tsp", open_source);
    let other_source = "\
import { shared } from \"./a.tsp\"

export function other(): Int {
  return shared()
}
";
    let other_path = workspace.write("c.tsp", other_source);
    let open_uri = path_uri(&open_path);

    // Client advertising workspaceEdit.documentChanges gets versioned edits.
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(
        &mut server,
        Some(workspace.path()),
        json!({
            "workspace": {
                "workspaceEdit": { "documentChanges": true },
            },
        }),
    );
    open(&mut server, &open_uri, open_source);
    let cursor = position_in(open_source, "let value = shared()", "shared");

    let references = result(
        &mut server,
        2,
        "textDocument/references",
        json!({
            "textDocument": { "uri": open_uri },
            "position": cursor,
            "context": { "includeDeclaration": true },
        }),
    );
    let reference_uris: Vec<String> = references
        .as_array()
        .expect("reference array")
        .iter()
        .filter_map(|location| location["uri"].as_str().map(str::to_string))
        .collect();
    for uri in [
        path_uri(&decl_path),
        open_uri.clone(),
        path_uri(&other_path),
    ] {
        assert!(
            reference_uris.contains(&uri),
            "references must include unopened disk file {uri}: {reference_uris:?}"
        );
    }

    let rename = result(
        &mut server,
        3,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": open_uri },
            "position": cursor,
            "newName": "renamed",
        }),
    );
    assert!(rename.get("changes").is_none(), "{rename}");
    let document_changes = rename["documentChanges"]
        .as_array()
        .expect("documentChanges array");
    let edits_for = |path: &Path| -> Vec<Value> {
        let uri = path_uri(path);
        document_changes
            .iter()
            .find(|change| change["textDocument"]["uri"] == json!(uri))
            .map(|change| change["edits"].as_array().cloned().unwrap_or_default())
            .unwrap_or_else(|| panic!("missing documentChanges entry for {uri}: {rename}"))
    };
    for path in [&decl_path, &open_path, &other_path] {
        let edits = edits_for(path);
        assert!(!edits.is_empty(), "missing rename edits for {path:?}");
        assert!(
            edits.iter().all(|edit| edit["newText"] == "renamed"),
            "unexpected rename edits for {path:?}: {edits:?}"
        );
    }
    let open_change = document_changes
        .iter()
        .find(|change| change["textDocument"]["uri"] == json!(open_uri))
        .expect("open document change");
    assert_eq!(
        open_change["textDocument"]["version"],
        json!(1),
        "open document rename should carry its version"
    );
    let decl_change = document_changes
        .iter()
        .find(|change| change["textDocument"]["uri"] == json!(path_uri(&decl_path)))
        .expect("unopened document change");
    assert_eq!(
        decl_change["textDocument"]["version"],
        Value::Null,
        "unopened document rename should use a null version"
    );

    // Clients without documentChanges support fall back to `changes`.
    let mut legacy = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_server(&mut legacy, Some(workspace.path()), json!({}));
    open(&mut legacy, &open_uri, open_source);
    let legacy_rename = result(
        &mut legacy,
        4,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": open_uri },
            "position": cursor,
            "newName": "renamed",
        }),
    );
    assert!(
        legacy_rename.get("documentChanges").is_none(),
        "{legacy_rename}"
    );
    let changes = legacy_rename["changes"]
        .as_object()
        .expect("legacy changes object");
    for path in [&decl_path, &open_path, &other_path] {
        let uri = path_uri(path);
        assert!(
            changes.contains_key(&uri),
            "fallback rename must include {uri}: {changes:?}"
        );
    }
}
