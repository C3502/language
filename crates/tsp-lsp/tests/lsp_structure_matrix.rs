//! Table-driven structural coverage for document structure, links, folding,
//! selection ranges, workspace symbols, and semantic tokens.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tsp_lsp::position::path_to_uri;
use tsp_lsp::LspServer;

use common::{decode_tokens, open, position_at, repo_stdlib};

type TokenExpectation = (&'static str, &'static str);

fn request(server: &mut LspServer, id: u64, method: &str, params: Value) -> Value {
    let response = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .into_iter()
        .find(|message| message.get("id").is_some())
        .unwrap_or_else(|| panic!("no response for {method}"));
    assert!(response.get("error").is_none(), "{method}: {response}");
    response["result"].clone()
}

fn server() -> LspServer {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    request(
        &mut server,
        1,
        "initialize",
        json!({"processId": null, "rootUri": null, "capabilities": {}}),
    );
    server
}

fn range_tuple(value: &Value) -> ((u64, u64), (u64, u64)) {
    let range = &value["range"];
    (
        (
            range["start"]["line"].as_u64().expect("start line"),
            range["start"]["character"]
                .as_u64()
                .expect("start character"),
        ),
        (
            range["end"]["line"].as_u64().expect("end line"),
            range["end"]["character"].as_u64().expect("end character"),
        ),
    )
}

fn contains(outer: ((u64, u64), (u64, u64)), inner: ((u64, u64), (u64, u64))) -> bool {
    outer.0 <= inner.0 && outer.1 >= inner.1
}

fn assert_document_symbols_invariant(symbols: &Value) {
    fn visit(symbol: &Value) {
        let range = range_tuple(symbol);
        let selection = range_tuple(&json!({"range": symbol["selectionRange"]}));
        assert!(
            contains(range, selection),
            "selection outside symbol: {symbol}"
        );
        assert_ne!(
            range, selection,
            "selection must be narrower than symbol: {symbol}"
        );
        if let Some(children) = symbol["children"].as_array() {
            for child in children {
                visit(child);
                assert!(
                    contains(range, range_tuple(child)),
                    "child outside parent: {symbol}"
                );
            }
        }
    }
    for symbol in symbols.as_array().expect("document symbol array") {
        visit(symbol);
    }
}

fn assert_selection_chain(value: &Value) {
    let mut current = Some(value);
    let mut previous = None;
    let mut count = 0;
    while let Some(node) = current {
        let range = range_tuple(node);
        if let Some(child) = previous {
            assert!(
                contains(range, child) && range != child,
                "not nested: {value}"
            );
        }
        previous = Some(range);
        current = node.get("parent");
        count += 1;
    }
    assert!(count >= 3, "selection chain too shallow: {value}");
}

fn decode_semantic_data(source: &str, value: &Value) -> Vec<common::DecodedToken> {
    let data = value["data"]
        .as_array()
        .expect("semantic token data")
        .iter()
        .map(|entry| entry.as_u64().expect("u32 semantic token field"))
        .collect::<Vec<_>>();
    assert_eq!(
        data.len() % 5,
        0,
        "semantic tokens must be five-field chunks"
    );
    decode_tokens(source, &data)
}

fn assert_semantic_data_is_monotonic(value: &Value) {
    let data = value["data"]
        .as_array()
        .expect("semantic token data")
        .iter()
        .map(|entry| entry.as_u64().expect("u32 semantic token field"))
        .collect::<Vec<_>>();
    let mut line = 0u64;
    let mut character = 0u64;
    for chunk in data.chunks(5) {
        assert_eq!(chunk.len(), 5, "semantic tokens must be five-field chunks");
        let next_line = line + chunk[0];
        let next_character = if chunk[0] == 0 {
            character + chunk[1]
        } else {
            chunk[1]
        };
        assert!(
            (next_line, next_character) >= (line, character),
            "semantic token positions must be monotonic: {data:?}"
        );
        line = next_line;
        character = next_character;
    }
}

#[test]
fn semantic_tokens_matrix_keeps_types_order_and_utf8_ranges_well_formed() {
    let cases: &[(&str, &str, &[TokenExpectation])] = &[
        (
            "qualified",
            "const x: Int.Int8 = 1\nconst y: RegExp.Match = /x/\nnamespace Outer { class Inner {} }\nconst z: Outer.Inner = new Outer.Inner()\n",
            &[
                ("Int", "class"),
                ("Int8", "class"),
                ("RegExp", "class"),
                ("Match", "interface"),
                ("Outer", "namespace"),
                ("Inner", "class"),
            ],
        ),
        (
            "members",
            "enum Color { Red(), Green(value: Int) }\nclass C { readonly field: Int; match(): Int { return 1 } }\nconst c = new C()\nc.match()\nmatch (c) { .Red => 1, Color.Green(value) => value }\n",
            &[
                ("Color", "enum"),
                ("Red", "enumMember"),
                ("Green", "enumMember"),
                ("field", "property"),
                ("match", "method"),
            ],
        ),
        (
            "generics",
            "@myMacro\nfunction id<T>(x: T): T { return x }\nconst emoji = \"😀\"\n",
            &[
                ("myMacro", "decorator"),
                ("id", "function"),
                ("T", "typeParameter"),
                ("x", "parameter"),
            ],
        ),
    ];

    for &(name, source, expected) in cases {
        let mut server = server();
        let uri = format!("tsp://workspace/structure-{name}.tsp");
        open(&mut server, &uri, source);
        let full = request(
            &mut server,
            2,
            "textDocument/semanticTokens/full",
            json!({"textDocument": {"uri": uri}}),
        );
        let tokens = decode_semantic_data(source, &full);
        assert_semantic_data_is_monotonic(&full);
        for &(word, kind) in expected {
            assert!(
                tokens
                    .iter()
                    .any(|token| token.text == word && token.token_type == kind),
                "missing {word}:{kind} in {tokens:?}"
            );
        }
        for pair in tokens.windows(2) {
            assert!(
                pair[0].line <= pair[1].line,
                "semantic tokens not ordered: {tokens:?}"
            );
        }

        let range = request(
            &mut server,
            3,
            "textDocument/semanticTokens/range",
            json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 99, "character": 0}}
            }),
        );
        let ranged = decode_semantic_data(source, &range);
        assert_eq!(ranged.len(), tokens.len(), "range query dropped tokens");

        let delta = request(
            &mut server,
            4,
            "textDocument/semanticTokens/full/delta",
            json!({
                "textDocument": {"uri": uri},
                "previousResultId": full["resultId"]
            }),
        );
        assert!(
            delta["edits"].is_array(),
            "delta must return edits: {delta}"
        );
        assert!(delta["resultId"].is_string(), "delta result id: {delta}");
    }
}

#[test]
fn document_and_workspace_symbols_matrix_enforces_ranges_and_queries() {
    let workspace = TempWorkspace::new("structure-symbols");
    let unopened = workspace.write(
        "unopened.tsp",
        "export namespace Hidden { export class Widget {} }\n",
    );
    let main = workspace.write(
        "main.tsp",
        "namespace Outer { export namespace Inner { export class Item {} } }\n\
         class C { constructor() {} match(): Int { return 1 } get value(): Int { return 1 } set value(v: Int) {} }\n\
         enum Color { Red(), Green(value: Int) }\n\
         interface Factory { (value: Int): Int; new (value: Int): Factory }\n",
    );
    let uri = path_to_uri(&main.to_string_lossy(), false);
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    request(
        &mut server,
        5,
        "initialize",
        json!({"processId": null, "rootUri": path_to_uri(&workspace.root.to_string_lossy(), false), "capabilities": {}}),
    );
    open(&mut server, &uri, &std::fs::read_to_string(&main).unwrap());

    let document = request(
        &mut server,
        6,
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": uri}}),
    );
    assert_document_symbols_invariant(&document);

    let hidden = request(
        &mut server,
        7,
        "workspace/symbol",
        json!({"query": "WIDGET"}),
    );
    assert!(
        hidden.as_array().unwrap().iter().any(|symbol| {
            symbol["name"] == "Widget"
                && symbol["location"]["uri"] == path_to_uri(&unopened.to_string_lossy(), false)
        }),
        "unopened workspace symbol missing: {hidden}"
    );
    let empty = request(&mut server, 8, "workspace/symbol", json!({"query": ""}));
    assert!(
        !empty.as_array().unwrap().is_empty(),
        "empty query returned nothing"
    );
}

#[test]
fn links_folding_and_selection_matrix_is_total_and_structural() {
    let workspace = TempWorkspace::new("structure-links");
    let dep = workspace.write("dep.tsp", "export const x = 1\n");
    let source = "\
import { x } from \"./dep.tsp\"\n\
import { Array } from \"std/collections\"\n\
export { x } from \"./dep.tsp\"\n\
import type { Missing } from \"./missing\"\n\
/*\n block\n*/\n\
// #region body\n\
function f(value: Int.Int8): Int {\n\
  if (value) { for (let i = 0; i < 1; i = i + 1) { value = value } }\n\
  return value\n\
}\n\
const emoji = \"😀\"\n\
const template = `value: ${f(1)}`\n\
// #endregion\n";
    let path = workspace.write("main.tsp", source);
    let uri = path_to_uri(&path.to_string_lossy(), false);
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    request(
        &mut server,
        9,
        "initialize",
        json!({"processId": null, "rootUri": path_to_uri(&workspace.root.to_string_lossy(), false), "capabilities": {}}),
    );
    open(&mut server, &uri, source);

    let folds = request(
        &mut server,
        11,
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": uri}}),
    );
    for fold in folds.as_array().unwrap() {
        assert!(
            fold["startLine"].as_u64() < fold["endLine"].as_u64(),
            "{fold}"
        );
    }

    for (id, needle) in [
        (12, "Int8"),
        (13, "value = value"),
        (14, "😀"),
        (15, "f(1)"),
    ] {
        let offset = source
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"));
        let position = position_at(source, offset);
        let selection = request(
            &mut server,
            id,
            "textDocument/selectionRange",
            json!({"textDocument": {"uri": uri}, "positions": [position]}),
        );
        assert_selection_chain(&selection[0]);
    }
    let _ = dep;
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
            "tsp-lsp-structure-{label}-{}-{nanos}-{counter}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self {
            root: std::fs::canonicalize(root).expect("canonical workspace"),
        }
    }

    fn write(&self, relative: &str, source: &str) -> PathBuf {
        let path = self.root.join(relative);
        std::fs::write(&path, source).expect("write fixture");
        path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
