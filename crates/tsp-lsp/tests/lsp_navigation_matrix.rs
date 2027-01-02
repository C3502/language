//! Table-driven cursor-matrix coverage for the shared navigation resolution layer.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tsp_lsp::position::path_to_uri;
use tsp_lsp::LspServer;

use common::{initialize, open, position_at, position_in, server_with_stdlib};

fn marked(source: &str) -> (String, Value) {
    let cursor = source.find('|').expect("cursor marker");
    let text = source.replacen('|', "", 1);
    (text.clone(), position_at(&text, cursor))
}

fn request_at(server: &mut LspServer, id: u64, method: &str, uri: &str, source: &str) -> Value {
    let (text, position) = marked(source);
    open(server, uri, &text);
    common::request(
        server,
        id,
        method,
        json!({"textDocument": {"uri": uri}, "position": position}),
    )
}

fn hover_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    request_at(server, 10, "textDocument/hover", uri, source)
}
fn definition_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    request_at(server, 11, "textDocument/definition", uri, source)
}
fn type_definition_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    request_at(server, 12, "textDocument/typeDefinition", uri, source)
}
fn references_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    let (text, position) = marked(source);
    open(server, uri, &text);
    common::request(
        server,
        13,
        "textDocument/references",
        json!({"textDocument": {"uri": uri}, "position": position, "context": {"includeDeclaration": true}}),
    )
}
fn highlights_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    request_at(server, 14, "textDocument/documentHighlight", uri, source)
}
fn prepare_rename_at(server: &mut LspServer, uri: &str, source: &str) -> Value {
    request_at(server, 15, "textDocument/prepareRename", uri, source)
}
fn rename_at(server: &mut LspServer, uri: &str, source: &str, new_name: &str) -> Value {
    let (text, position) = marked(source);
    open(server, uri, &text);
    common::request(
        server,
        16,
        "textDocument/rename",
        json!({"textDocument": {"uri": uri}, "position": position, "newName": new_name}),
    )
}
fn has_definition(value: &Value) -> bool {
    value.get("uri").is_some() || value.as_array().is_some_and(|items| !items.is_empty())
}

fn assert_has_locations(value: &Value, minimum: usize) {
    assert!(value.is_array(), "expected locations array, got {value}");
    assert!(
        value.as_array().unwrap().len() >= minimum,
        "expected at least {minimum} locations, got {value}"
    );
}

#[test]
fn qualified_types_and_nested_namespaces_cover_all_navigation_handlers() {
    let cases = [("Int.Int8", "Int8", true), ("RegExp.Match", "Match", true)];
    for (qualified, leaf, stdlib) in cases {
        let mut server = server_with_stdlib();
        let uri = format!("tsp://workspace/qualified-{leaf}.tsp");
        let source = format!("const value: {qualified} = 1;\nconst again: {qualified} = 2;\n");
        let cursor_source = source.replacen(leaf, &format!("|{leaf}"), 1);
        assert!(hover_at(&mut server, &uri, &cursor_source)
            .get("contents")
            .is_some());
        let definition = definition_at(&mut server, &uri, &cursor_source);
        assert!(has_definition(&definition), "definition: {definition}");
        assert!(type_definition_at(&mut server, &uri, &cursor_source)
            .get("uri")
            .is_some());
        assert_has_locations(&references_at(&mut server, &uri, &cursor_source), 2);
        assert_has_locations(&highlights_at(&mut server, &uri, &cursor_source), 2);
        if stdlib {
            assert_eq!(
                prepare_rename_at(&mut server, &uri, &cursor_source),
                Value::Null
            );
            assert!(rename_at(&mut server, &uri, &cursor_source, "Renamed").is_null());
        }
    }

    // The receiver segment is a real namespace target too; it must not be
    // reduced to the final leaf of the qualified type.
    for (index, segment) in ["Int", "Int8"].into_iter().enumerate() {
        let mut server = server_with_stdlib();
        let uri = format!("tsp://workspace/qualified-segment-{index}.tsp");
        let source = "const value: Int.Int8 = 1;\nconst again: Int.Int8 = 2;\n";
        let cursor_source = source.replacen(segment, &format!("|{segment}"), 1);
        let hover = hover_at(&mut server, &uri, &cursor_source);
        assert!(hover.get("contents").is_some(), "{segment}: {hover}");
        let definition = definition_at(&mut server, &uri, &cursor_source);
        assert!(has_definition(&definition), "{segment}: {definition}");
    }

    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/qualified-Item.tsp";
    let source = "namespace Outer { namespace Inner { class Item {} } }\nconst value: Outer.Inner.Item = new Outer.Inner.Item();\nconst again: Outer.Inner.Item = new Outer.Inner.Item();\n";
    let cursor_source = source.replacen("Item", "|Item", 1);
    assert!(hover_at(&mut server, uri, &cursor_source)
        .get("contents")
        .is_some());
    let definition = definition_at(&mut server, uri, &cursor_source);
    assert!(
        has_definition(&definition),
        "nested definition: {definition}"
    );
    assert!(type_definition_at(&mut server, uri, &cursor_source)
        .get("uri")
        .is_some());
    assert_has_locations(&references_at(&mut server, uri, &cursor_source), 2);
    assert_has_locations(&highlights_at(&mut server, uri, &cursor_source), 2);
    assert!(prepare_rename_at(&mut server, uri, &cursor_source)
        .get("range")
        .is_some());
}

#[test]
fn keyword_named_members_are_resolved_by_all_member_queries() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/keyword-navigation.tsp";
    let source = "class Matcher { match(): Int { return 1 } }\nconst c = new Matcher();\nconst n = c.match();\n";
    let cursor = source.replacen("c.match", "c.|match", 1);
    let hover = hover_at(&mut server, uri, &cursor);
    assert!(hover.to_string().contains("match"), "hover: {hover}");
    let definition = definition_at(&mut server, uri, &cursor);
    assert!(has_definition(&definition), "definition: {definition}");
    assert_has_locations(&references_at(&mut server, uri, &cursor), 2);
    assert_has_locations(&highlights_at(&mut server, uri, &cursor), 2);
    let prepare = prepare_rename_at(&mut server, uri, &cursor);
    assert!(prepare.get("range").is_some(), "prepare: {prepare}");
    assert!(rename_at(&mut server, uri, &cursor, "check")
        .get("changes")
        .is_some());
}

#[test]
fn enum_variants_expression_and_shorthand_pattern_are_navigable() {
    let mut server = server_with_stdlib();
    let source = "enum Color { Red(), Green(value: Int) }\nconst c = Color.Red;\nmatch (c) { .Red => 1, Color.Green(value) => value }\n";
    for (index, cursor) in [
        source.replacen("Color.Red", "Color.|Red", 1),
        source.replacen(".Red", ".|Red", 1),
        source.replacen("Color.Green", "Color.|Green", 1),
    ]
    .into_iter()
    .enumerate()
    {
        let uri = format!("tsp://workspace/enum-navigation-{index}.tsp");
        let hover = hover_at(&mut server, &uri, &cursor);
        assert!(hover.get("contents").is_some(), "{cursor}: {hover}");
        let definition = definition_at(&mut server, &uri, &cursor);
        assert!(has_definition(&definition), "{cursor}: {definition}");
        assert_has_locations(&references_at(&mut server, &uri, &cursor), 2);
        assert_has_locations(&highlights_at(&mut server, &uri, &cursor), 2);
    }
}

#[test]
fn type_definition_this_super_and_overloads_are_safe() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/mixed-navigation.tsp";
    let source = "class Base { match(): Int { return 1 } }\nclass Child extends Base { overload(x: Int): Int { return this.match() } overload(x: String): String { return super.match() } }\nconst x = new Child();\nconst y: String = \"ok\";\n";
    let x_cursor = source.replacen("const x", "const |x", 1);
    assert!(type_definition_at(&mut server, uri, &x_cursor)
        .get("uri")
        .is_some());
    let this_cursor = source.replacen("this.match", "this.|match", 1);
    let definition = definition_at(&mut server, uri, &this_cursor);
    assert!(has_definition(&definition), "this definition: {definition}");
    let super_cursor = source.replacen("super.match", "super.|match", 1);
    assert!(hover_at(&mut server, uri, &super_cursor)
        .get("contents")
        .is_some());
}

#[test]
fn annotations_are_resolved_without_affecting_keyword_member_rules() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/annotation-navigation.tsp";
    let source = "annotation Marker {}\n@|Marker\nclass C {}\n";
    let hover = hover_at(&mut server, uri, source);
    assert!(hover.get("contents").is_some(), "annotation hover: {hover}");
    let definition = definition_at(&mut server, uri, source);
    assert!(
        has_definition(&definition),
        "annotation definition: {definition}"
    );
}

#[test]
fn stdlib_rename_is_refused_but_user_member_rename_cross_references() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/rename-matrix.tsp";
    let stdlib = "const value: |Int.Int8 = 1;\n";
    assert_eq!(prepare_rename_at(&mut server, uri, stdlib), Value::Null);
    assert!(rename_at(&mut server, uri, stdlib, "Byte").is_null());

    let user_uri = "tsp://workspace/rename-user-matrix.tsp";
    let user = "class Matcher { match(): Int { return 1 } }\nconst a = new Matcher();\nconst b = a.|match();\nconst c = a.match();\n";
    let prepare = prepare_rename_at(&mut server, user_uri, user);
    assert!(prepare.get("range").is_some(), "prepare: {prepare}");
    let rename = rename_at(&mut server, user_uri, user, "check");
    assert!(rename.get("changes").is_some(), "{rename}");
}

#[test]
fn hover_renders_inferred_function_and_member_return_types() {
    let source = r#"
const value: String = bucket(1);
function bucket(score: Int) {
  return "low";
}
async function fetchName() { return "tsp"; }
class C {
  label() { return "ok"; }
  get title() { return "hi"; }
}
macro pick(value: Int) { return "picked"; }
"#;
    for (marked, expected) in [
        (
            source.replacen("bucket", "|bucket", 1),
            "function bucket(score: Int): String",
        ),
        (
            source.replacen("function bucket", "function |bucket", 1),
            "function bucket(score: Int): String",
        ),
        (
            source.replacen("fetchName", "|fetchName", 1),
            "async function fetchName(): Promise<String>",
        ),
        (
            source.replacen("label", "|label", 1),
            "(method) C.label(): String",
        ),
        (source.replacen("title", "|title", 1), "C.title: String"),
        (
            source.replacen("macro pick", "macro |pick", 1),
            "macro pick(value: Int): String",
        ),
    ] {
        let mut server = server_with_stdlib();
        let hover = hover_at(&mut server, "tsp://workspace/inferred-returns.tsp", &marked);
        assert!(
            hover.to_string().contains(expected),
            "{marked}: expected {expected:?}, got {hover}"
        );
    }
}

#[test]
fn utf8_prefix_and_incomplete_syntax_never_panic() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/incomplete-navigation.tsp";
    for source in [
        "const emoji = \"😀\";\nconst value: Int.|Int8 = 1",
        "const emoji = \"😀\";\nconst value: Int.|Int8 =",
        "class C { match(): Int { return 1 } }\nconst value = new C().|match(",
    ] {
        let _ = hover_at(&mut server, uri, source);
        let _ = definition_at(&mut server, uri, source);
        let _ = type_definition_at(&mut server, uri, source);
        let _ = references_at(&mut server, uri, source);
        let _ = highlights_at(&mut server, uri, source);
        let _ = prepare_rename_at(&mut server, uri, source);
    }
}

/// Opens `source` and requests hover at `offset` (a byte offset into
/// `source`). Unlike [`hover_at`], this does not need a `|` cursor marker,
/// which `Int | String` in the source text would confuse.
fn hover_at_offset(server: &mut LspServer, uri: &str, source: &str, offset: usize) -> Value {
    open(server, uri, source);
    common::request(
        server,
        10,
        "textDocument/hover",
        json!({
            "textDocument": {"uri": uri},
            "position": position_at(source, offset),
        }),
    )
}

#[test]
fn hover_resolves_non_generic_type_alias_expansions() {
    let source = r#"import type { Exclude } from "std/types";

type A = typeof Int.parse;
type B = typeof main;
type C = Exclude<Int | String, String>;
type RefA = A;

export function main() {
  type A = typeof Int.parse;
  type B = typeof main;
  type C = Exclude<Int | String, String>;
}
"#;
    let uri = "tsp://workspace/type-alias-hover.tsp";
    // Byte offset of the alias name in the `nth` occurrence of `declaration`.
    let alias_name = |declaration: &str, nth: usize| {
        let (index, _) = source
            .match_indices(declaration)
            .nth(nth)
            .unwrap_or_else(|| panic!("missing occurrence {nth} of {declaration:?}"));
        index + declaration.find(' ').expect("declaration keyword") + 1
    };
    for (nth, scope) in [(0, "top-level"), (1, "function-local")] {
        // `type A = typeof Int.parse` resolves to the static method signature.
        let mut server = server_with_stdlib();
        let offset = alias_name("type A = typeof Int.parse", nth);
        let hover = hover_at_offset(&mut server, uri, source, offset).to_string();
        assert!(
            !hover.contains("typeof Int.parse"),
            "{scope} A still echoes source text: {hover}"
        );
        assert!(
            hover.contains("type A = @Throws(Error) (")
                && hover.contains("String")
                && hover.contains("=> Int"),
            "{scope} A should render the resolved callable: {hover}"
        );

        // `type B = typeof main` resolves to the enclosing function's value type.
        let mut server = server_with_stdlib();
        let offset = alias_name("type B = typeof main", nth);
        let hover = hover_at_offset(&mut server, uri, source, offset).to_string();
        assert!(
            !hover.contains("typeof main"),
            "{scope} B still echoes source text: {hover}"
        );
        assert!(
            hover.contains("type B = () => void"),
            "{scope} B should render the resolved function type: {hover}"
        );

        // `type C = Exclude<Int | String, String>` evaluates to `Int`.
        let mut server = server_with_stdlib();
        let offset = alias_name("type C = Exclude<Int | String, String>", nth);
        let hover = hover_at_offset(&mut server, uri, source, offset).to_string();
        assert!(
            hover.contains("type C = Int"),
            "{scope} C should evaluate to Int: {hover}"
        );
    }

    // Hovering a reference to the alias shows the same resolved type.
    let mut server = server_with_stdlib();
    let offset = source.find("type RefA = A;").expect("RefA declaration") + "type RefA = ".len();
    let hover = hover_at_offset(&mut server, uri, source, offset).to_string();
    assert!(
        hover.contains("String") && hover.contains("@Throws(Error)"),
        "reference hover should render the resolved callable: {hover}"
    );
}

#[test]
fn helpers_accept_multi_file_inputs_for_import_alias_matrix() {
    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    initialize(&mut server);
    let mut files = BTreeMap::new();
    files.insert("tsp://workspace/mod.tsp", "export class Foo {}\n");
    files.insert(
        "tsp://workspace/main.tsp",
        "import { Foo as Bar } from \"./mod\";\nconst x = new |Bar();\n",
    );
    for (uri, text) in files {
        open(&mut server, uri, text);
    }
    let definition = definition_at(
        &mut server,
        "tsp://workspace/main.tsp",
        "import { Foo as Bar } from \"./mod\";\nconst x = new |Bar();\n",
    );
    assert!(
        has_definition(&definition),
        "alias definition: {definition}"
    );
}

fn temp_workspace(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("tsp-lsp-{label}-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temporary workspace");
    std::fs::canonicalize(root).expect("canonical temporary workspace")
}

fn write(root: &Path, relative: &str, text: &str) -> PathBuf {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("fixture directory");
    }
    std::fs::write(&path, text).expect("fixture file");
    path
}

fn file_uri(path: &Path) -> String {
    path_to_uri(&path.to_string_lossy(), false)
}

fn initialize_at(server: &mut LspServer, root: &Path) -> Value {
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "rootUri": file_uri(root),
                "capabilities": {},
            },
        }))
        .into_iter()
        .find(|message| message.get("id") == Some(&json!(1)))
        .expect("initialize response")["result"]
        .clone()
}

fn document_query(
    server: &mut LspServer,
    method: &str,
    path: &Path,
    text: &str,
    context: &str,
    needle: &str,
) -> Value {
    let uri = file_uri(path);
    open(server, &uri, text);
    common::request(
        server,
        20,
        method,
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(text, context, needle),
        }),
    )
}

fn location_parts(value: &Value) -> (String, u32, u32) {
    let location = value
        .as_array()
        .and_then(|items| items.first())
        .map(|item| (item["targetUri"].clone(), item["targetRange"].clone()))
        .unwrap_or_else(|| (value["uri"].clone(), value["range"].clone()));
    (
        location
            .0
            .as_str()
            .unwrap_or_else(|| panic!("missing location URI in {value}"))
            .to_string(),
        location.1["start"]["line"]
            .as_u64()
            .unwrap_or_else(|| panic!("missing range line in {value}")) as u32,
        location.1["end"]["line"]
            .as_u64()
            .unwrap_or_else(|| panic!("missing range end line in {value}")) as u32,
    )
}

fn completion_for_marked(server: &mut LspServer, path: &Path, source: &str) -> Vec<String> {
    let (text, position) = marked(source);
    let uri = file_uri(path);
    open(server, &uri, &text);
    common::completion_labels(server, &uri, position)
}

#[test]
fn layered_exports_and_explicit_annotations_complete_the_two_layer_navigation_loop() {
    let root = temp_workspace("two-layer-navigation");
    write(
        &root,
        "tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    write(
        &root,
        "packages/lib/tsp.json",
        r#"{
          "name": "@acme/lib",
          "version": "1.0.0",
          "exports": {
            ".": { "types": "./dist/index.d.tsp", "source": "./src/default.tsp" },
            "./external": { "types": "./dist/external.d.tsp" }
          }
        }"#,
    );
    let declaration_text = r#"import { Implementation } from "std"

export function format(value: String): String

@Implementation("../src/int.tsp")
export function format(value: Int): String

@Implementation("../src/impl.tsp", "InternalClient")
export class PublicClient {
  connect(): Int
}
"#;
    let external_text = "export function nativeOnly(value: Int): Int\n";
    let default_text = "export function format(value: String): String { return value }\n";
    let int_text = "export function format(value: Int): String { return \"int\" }\n";
    let implementation_text = "export class InternalClient { connect(): Int { return 1 } }\n";
    let consumer_text = r#"import { format, PublicClient, nativeOnly } from "@acme/lib";
import { nativeOnly as externalOnly } from "@acme/lib/external";

const one = format(1);
const text = format("value");
const client = new PublicClient();
const nativeResult = nativeOnly(1);
const externalResult = externalOnly(2);
"#;
    let declaration = write(&root, "packages/lib/dist/index.d.tsp", declaration_text);
    let external = write(&root, "packages/lib/dist/external.d.tsp", external_text);
    let default_impl = write(&root, "packages/lib/src/default.tsp", default_text);
    let int_impl = write(&root, "packages/lib/src/int.tsp", int_text);
    let implementation = write(&root, "packages/lib/src/impl.tsp", implementation_text);
    write(
        &root,
        "packages/app/tsp.json",
        r#"{
          "name": "@acme/app",
          "version": "1.0.0",
          "dependencies": {
            "@acme/lib": { "workspace": true }
          }
        }"#,
    );
    let consumer = write(&root, "packages/app/src/main.tsp", consumer_text);

    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    let initialized = initialize_at(&mut server, &root);
    assert_eq!(
        initialized["capabilities"]["implementationProvider"],
        json!(true)
    );

    let string_line = common::line_of(declaration_text, "format(value: String)");
    let int_line = common::line_of(declaration_text, "format(value: Int)");
    let class_line = common::line_of(declaration_text, "class PublicClient");
    let default_line = common::line_of(default_text, "function format");
    let int_impl_line = common::line_of(int_text, "function format");
    let class_impl_line = common::line_of(implementation_text, "class InternalClient");

    for (context, expected_line) in [
        ("format(1)", int_line),
        ("format(\"value\")", string_line),
        ("new PublicClient", class_line),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &consumer,
            consumer_text,
            context,
            if context == "new PublicClient" {
                "PublicClient"
            } else {
                "format"
            },
        );
        assert_eq!(location_parts(&definition).0, file_uri(&declaration));
        assert_eq!(location_parts(&definition).1, expected_line);
    }

    for (context, needle, expected_path, expected_line) in [
        (
            "format(value: String)",
            "format",
            &default_impl,
            default_line,
        ),
        ("format(value: Int)", "format", &int_impl, int_impl_line),
        (
            "class PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &declaration,
            declaration_text,
            context,
            needle,
        );
        let expected_uri = file_uri(expected_path);
        assert_eq!(
            location_parts(&definition).0,
            expected_uri,
            "definition for {context}: {definition}"
        );
        assert_eq!(location_parts(&definition).1, expected_line);
    }

    // `@Implementation` path arguments are metadata, not navigation sites.
    // Clicking either the path literal (with or without a symbol argument)
    // must not jump to the backing implementation module.
    for (context, needle) in [
        ("@Implementation(\"../src/int.tsp\")", "../src/int.tsp"),
        (
            "@Implementation(\"../src/impl.tsp\", \"InternalClient\")",
            "../src/impl.tsp",
        ),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &declaration,
            declaration_text,
            context,
            needle,
        );
        assert_eq!(
            definition,
            Value::Null,
            "definition for {context} annotation path: {definition}"
        );
        let implementation = document_query(
            &mut server,
            "textDocument/implementation",
            &declaration,
            declaration_text,
            context,
            needle,
        );
        assert_eq!(
            implementation,
            Value::Null,
            "implementation for {context} annotation path: {implementation}"
        );
    }

    for (path, text, context, needle, expected_path, expected_line) in [
        (
            &consumer,
            consumer_text,
            "format(1)",
            "format",
            &int_impl,
            int_impl_line,
        ),
        (
            &consumer,
            consumer_text,
            "format(\"value\")",
            "format",
            &default_impl,
            default_line,
        ),
        (
            &consumer,
            consumer_text,
            "new PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
        (
            &declaration,
            declaration_text,
            "format(value: Int)",
            "format",
            &int_impl,
            int_impl_line,
        ),
        (
            &declaration,
            declaration_text,
            "class PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
    ] {
        let result = document_query(
            &mut server,
            "textDocument/implementation",
            path,
            text,
            context,
            needle,
        );
        assert_eq!(location_parts(&result).0, file_uri(expected_path));
        assert_eq!(location_parts(&result).1, expected_line);
    }

    let external_definition = document_query(
        &mut server,
        "textDocument/definition",
        &external,
        external_text,
        "function nativeOnly",
        "nativeOnly",
    );
    assert_eq!(location_parts(&external_definition).0, file_uri(&external));
    let external_implementation = document_query(
        &mut server,
        "textDocument/implementation",
        &external,
        external_text,
        "function nativeOnly",
        "nativeOnly",
    );
    assert_eq!(external_implementation, Value::Null);

    // Explicitly assert that a pure external contract imported by a consumer
    // still lands on its declaration file for definition and has no layer 2.
    let imported_external = document_query(
        &mut server,
        "textDocument/definition",
        &consumer,
        consumer_text,
        "externalOnly(2)",
        "externalOnly",
    );
    assert_eq!(location_parts(&imported_external).0, file_uri(&external));

    std::fs::remove_dir_all(root).ok();
}

#[test]
fn contract_only_editor_models_defer_implementation_loading_to_layer_two() {
    let root = temp_workspace("contract-only-lazy-loading");
    write(
        &root,
        "tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    write(
        &root,
        "packages/lib/tsp.json",
        r#"{
          "name": "@acme/lib",
          "version": "1.0.0",
          "exports": {
            ".": { "types": "./dist/index.d.tsp", "source": "./src/default.tsp" }
          }
        }"#,
    );
    let declaration_text = r#"import { Implementation } from "std"

export function format(value: String): String

@Implementation("../src/int.tsp")
export function format(value: Int): String

@Implementation("../src/impl.tsp", "InternalClient")
export class PublicClient {
  connect(): Int
}
"#;
    let default_text = "export function format(value: String): String { return value }\n";
    let int_text = "export function format(value: Int): String { return \"int\" }\n";
    let implementation_text = "export class InternalClient { connect(): Int { return 1 } }\n";
    let consumer_text = r#"import { format, PublicClient } from "@acme/lib";

export const one = format(1);
export const text = format("value");
export const client = new PublicClient();
"#;
    let declaration = write(&root, "packages/lib/dist/index.d.tsp", declaration_text);
    let default_impl = write(&root, "packages/lib/src/default.tsp", default_text);
    let int_impl = write(&root, "packages/lib/src/int.tsp", int_text);
    let implementation = write(&root, "packages/lib/src/impl.tsp", implementation_text);
    write(
        &root,
        "packages/app/tsp.json",
        r#"{
          "name": "@acme/app",
          "version": "1.0.0",
          "dependencies": { "@acme/lib": { "workspace": true } }
        }"#,
    );
    let consumer = write(&root, "packages/app/src/main.tsp", consumer_text);

    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    initialize_at(&mut server, &root);

    // Regular editing: opening the consumer publishes diagnostics and builds
    // the cached editor model.
    let consumer_uri = file_uri(&consumer);
    let diagnostics = open(&mut server, &consumer_uri, consumer_text);
    assert!(
        diagnostics.is_empty(),
        "consumer diagnostics: {diagnostics:?}"
    );

    // First-hop definition lands on the `.d.tsp` declaration.
    let definition = document_query(
        &mut server,
        "textDocument/definition",
        &consumer,
        consumer_text,
        "format(1)",
        "format",
    );
    assert_eq!(location_parts(&definition).0, file_uri(&declaration));

    // The cached regular model is contract-only: none of the upstream `.tsp`
    // implementations were read, parsed, or type-checked.
    {
        let model = server
            .workspace_mut()
            .analysis(&consumer_uri)
            .expect("cached consumer model");
        assert_eq!(model.modules().link_mode, tsp_sema::LinkMode::ContractOnly);
        assert!(model.implementation_links().is_empty());
        for implementation_path in [&default_impl, &int_impl, &implementation] {
            let path = implementation_path.to_string_lossy();
            assert!(
                model.modules().module_by_path(&path).is_none(),
                "contract-only model must not load {path}"
            );
        }
    }

    let default_line = common::line_of(default_text, "function format");
    let int_impl_line = common::line_of(int_text, "function format");
    let class_impl_line = common::line_of(implementation_text, "class InternalClient");

    // Second hop: definition inside the `.d.tsp` still follows the link to
    // the exact `.tsp` declaration, including the matching overload span.
    for (context, needle, expected_path, expected_line) in [
        (
            "format(value: String)",
            "format",
            &default_impl,
            default_line,
        ),
        ("format(value: Int)", "format", &int_impl, int_impl_line),
        (
            "class PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &declaration,
            declaration_text,
            context,
            needle,
        );
        assert_eq!(
            location_parts(&definition).0,
            file_uri(expected_path),
            "definition for {context}: {definition}"
        );
        assert_eq!(
            location_parts(&definition).1,
            expected_line,
            "definition for {context}: {definition}"
        );
    }

    // `textDocument/implementation` skips the contract layer from both the
    // consumer and the `.d.tsp` itself.
    for (path, text, context, needle, expected_path, expected_line) in [
        (
            &consumer,
            consumer_text,
            "format(1)",
            "format",
            &int_impl,
            int_impl_line,
        ),
        (
            &consumer,
            consumer_text,
            "format(\"value\")",
            "format",
            &default_impl,
            default_line,
        ),
        (
            &consumer,
            consumer_text,
            "new PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
        (
            &declaration,
            declaration_text,
            "format(value: Int)",
            "format",
            &int_impl,
            int_impl_line,
        ),
        (
            &declaration,
            declaration_text,
            "class PublicClient",
            "PublicClient",
            &implementation,
            class_impl_line,
        ),
    ] {
        let result = document_query(
            &mut server,
            "textDocument/implementation",
            path,
            text,
            context,
            needle,
        );
        assert_eq!(
            location_parts(&result).0,
            file_uri(expected_path),
            "implementation for {context}: {result}"
        );
        assert_eq!(
            location_parts(&result).1,
            expected_line,
            "implementation for {context}: {result}"
        );
    }

    // Layer-two queries build a separate full model; the regular editor model
    // stays contract-only.
    {
        let model = server
            .workspace_mut()
            .analysis(&consumer_uri)
            .expect("cached consumer model");
        assert_eq!(model.modules().link_mode, tsp_sema::LinkMode::ContractOnly);
        assert!(model
            .modules()
            .module_by_path(&int_impl.to_string_lossy())
            .is_none());
    }
    let full = server
        .workspace_mut()
        .full_implementation_model(&consumer_uri)
        .expect("on-demand full implementation model");
    assert_eq!(
        full.modules().link_mode,
        tsp_sema::LinkMode::FullImplementation
    );
    assert_eq!(full.implementation_links().len(), 3);
    assert!(full
        .modules()
        .module_by_path(&int_impl.to_string_lossy())
        .is_some());

    std::fs::remove_dir_all(root).ok();
}

#[test]
fn declaration_exported_macro_upgrades_editor_model_to_full_implementation() {
    let root = temp_workspace("contract-only-macro-boundary");
    let declaration_text = r#"import { Implementation } from "std"
import type { FunctionDeclaration, Node } from "std/ast"

@Implementation("./impl.tsp")
export macro constant(fn: FunctionDeclaration, value: Int): Node
"#;
    let implementation_text = r#"import type { FunctionDeclaration, Node } from "std/ast"

export macro constant(fn: FunctionDeclaration, value: Int): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  return quote {
    function ${name}(): Int { return ${value} }
  }
}
"#;
    let consumer_text = r#"import { constant } from "./api.d.tsp"

@constant(42)
function generated(): Int { return 0 }

export function main(): Int {
  return generated()
}
"#;
    let implementation = write(&root, "impl.tsp", implementation_text);
    write(&root, "api.d.tsp", declaration_text);
    let consumer = write(&root, "main.tsp", consumer_text);

    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    initialize_at(&mut server, &root);

    let consumer_uri = file_uri(&consumer);
    let diagnostics = open(&mut server, &consumer_uri, consumer_text);
    assert!(
        diagnostics.is_empty(),
        "consumer diagnostics: {diagnostics:?}"
    );

    // Macro bodies live in the backing `.tsp`, so a `.d.tsp` that declares a
    // user macro opts its editor model into the full implementation layer.
    {
        let model = server
            .workspace_mut()
            .analysis(&consumer_uri)
            .expect("cached consumer model");
        assert_eq!(
            model.modules().link_mode,
            tsp_sema::LinkMode::FullImplementation
        );
        assert!(
            model
                .modules()
                .module_by_path(&implementation.to_string_lossy())
                .is_some(),
            "macro implementation module should be loaded"
        );
    }

    let expanded = server
        .workspace_mut()
        .expanded_analysis(&consumer_uri)
        .expect("expanded macro model");
    assert!(
        !expanded.has_errors(),
        "macro expansion errors: {:?}",
        expanded.all_diagnostics()
    );
    let main = expanded
        .model
        .modules()
        .module(expanded.model.modules().entry);
    let expanded_text = expanded.model.sources().get(main.source_id).text();
    assert!(
        !expanded_text.contains("@constant"),
        "macro invocation should be expanded:\n{expanded_text}"
    );
    assert!(
        expanded_text.contains("return 42"),
        "macro body should be inlined:\n{expanded_text}"
    );

    std::fs::remove_dir_all(root).ok();
}

#[test]
fn package_imports_resolve_and_complete_without_ghost_or_deep_internal_paths() {
    let root = temp_workspace("package-navigation");
    write(
        &root,
        "tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    write(
        &root,
        "packages/lib/tsp.json",
        r#"{
          "name": "@acme/lib",
          "version": "1.0.0",
          "exports": {
            ".": "./src/index.tsp",
            "./utils/*": "./src/utils/*.tsp"
          }
        }"#,
    );
    let library_index = write(
        &root,
        "packages/lib/src/index.tsp",
        "export function format(value: Int): Int { return value }\n",
    );
    write(
        &root,
        "packages/lib/src/utils/strings.tsp",
        "export const trim: Int = 2\n",
    );
    write(
        &root,
        "packages/lib/src/hidden.tsp",
        "export const hidden: Int = 3\n",
    );
    write(
        &root,
        "packages/test-kit/tsp.json",
        r#"{
          "name": "@acme/test-kit",
          "version": "1.0.0",
          "exports": {
            ".": "./src/index.tsp",
            "./fixture": "./src/fixture.tsp"
          }
        }"#,
    );
    write(
        &root,
        "packages/test-kit/src/index.tsp",
        "export const kit: Int = 1\n",
    );
    let fixture = write(
        &root,
        "packages/test-kit/src/fixture.tsp",
        "export const fixture: Int = 4\n",
    );
    write(
        &root,
        "packages/ghost/tsp.json",
        r#"{
          "name": "@acme/ghost",
          "version": "1.0.0",
          "exports": { ".": "./src/index.tsp" }
        }"#,
    );
    write(
        &root,
        "packages/ghost/src/index.tsp",
        "export const ghost: Int = 5\n",
    );
    write(
        &root,
        "packages/app/tsp.json",
        r##"{
          "name": "@acme/app",
          "version": "1.0.0",
          "exports": { "./feature": "./src/feature.tsp" },
          "imports": { "#internal/*": "./src/internal/*.tsp" },
          "dependencies": {
            "@acme/lib": { "workspace": true }
          },
          "devDependencies": {
            "@acme/test-kit": { "workspace": true }
          }
        }"##,
    );
    let internal = write(
        &root,
        "packages/app/src/internal/util.tsp",
        "export const internal: Int = 1\n",
    );
    let feature = write(
        &root,
        "packages/app/src/feature.tsp",
        "export const feature: Int = 2\n",
    );
    let app_main_text = r##"import { internal } from "#internal/util";
import { feature } from "@acme/app/feature";
import { format } from "@acme/lib";
import { fixture } from "@acme/test-kit/fixture";

export const total: Int = internal + feature + format(1) + fixture;
"##;
    let app_main = write(&root, "packages/app/src/main.tsp", app_main_text);
    let app_ghost = write(
        &root,
        "packages/app/src/ghost.tsp",
        "import { ghost } from \"@acme/ghost\";\nexport const value = ghost;\n",
    );
    let app_deep = write(
        &root,
        "packages/app/src/deep.tsp",
        "import { hidden } from \"@acme/lib/src/hidden\";\nexport const value = hidden;\n",
    );

    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    initialize_at(&mut server, &root);

    for (context, needle, expected_path) in [
        ("internal + feature", "internal", &internal),
        ("feature + format", "feature", &feature),
        ("format(1)", "format", &library_index),
        ("fixture;", "fixture", &fixture),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &app_main,
            app_main_text,
            context,
            needle,
        );
        assert_eq!(
            location_parts(&definition).0,
            file_uri(expected_path),
            "definition for {context}: {definition}"
        );
    }

    for (context, expected_path) in [
        ("from \"#internal/util\"", &internal),
        ("from \"@acme/app/feature\"", &feature),
        ("from \"@acme/lib\"", &library_index),
        ("from \"@acme/test-kit/fixture\"", &fixture),
    ] {
        let definition = document_query(
            &mut server,
            "textDocument/definition",
            &app_main,
            app_main_text,
            context,
            context.split('"').nth(1).expect("quoted package specifier"),
        );
        assert_eq!(
            location_parts(&definition).0,
            file_uri(expected_path),
            "module definition for {context}: {definition}"
        );
    }

    let ghost_text = "import { ghost } from \"@acme/ghost\";\nexport const value = ghost;\n";
    let ghost_definition = document_query(
        &mut server,
        "textDocument/definition",
        &app_ghost,
        ghost_text,
        "value = ghost",
        "ghost",
    );
    assert_eq!(ghost_definition, Value::Null);
    let deep_text =
        "import { hidden } from \"@acme/lib/src/hidden\";\nexport const value = hidden;\n";
    let deep_definition = document_query(
        &mut server,
        "textDocument/definition",
        &app_deep,
        deep_text,
        "value = hidden",
        "hidden",
    );
    assert_eq!(deep_definition, Value::Null);

    let private_labels =
        completion_for_marked(&mut server, &app_main, "import value from \"#in|\";\n");
    assert!(
        private_labels.iter().any(|label| label == "#internal/*"),
        "missing private alias completion: {private_labels:?}"
    );

    let package_labels =
        completion_for_marked(&mut server, &app_main, "import value from \"@ac|\";\n");
    for expected in [
        "@acme/app/feature",
        "@acme/lib",
        "@acme/lib/utils/",
        "@acme/test-kit",
        "@acme/test-kit/fixture",
    ] {
        assert!(
            package_labels.iter().any(|label| label == expected),
            "missing `{expected}` in {package_labels:?}"
        );
    }
    assert!(
        !package_labels.iter().any(|label| label.contains("ghost")),
        "ghost dependency leaked into completion: {package_labels:?}"
    );
    assert!(
        !package_labels
            .iter()
            .any(|label| label.contains("/src/") || label.contains("hidden")),
        "private package files leaked into completion: {package_labels:?}"
    );

    std::fs::remove_dir_all(root).ok();
}

#[test]
fn manifest_changes_save_and_watched_events_invalidate_package_completion() {
    let root = temp_workspace("manifest-invalidation");
    write(
        &root,
        "tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    let manifest = |alias: &str| {
        format!(
            r#"{{
              "name": "@acme/invalidate",
              "version": "1.0.0",
              "imports": {{
                "{alias}/*": "./src/{alias_part}/*.tsp"
              }}
            }}"#,
            alias_part = alias.trim_start_matches('#')
        )
    };
    let manifest_path = write(&root, "packages/app/tsp.json", &manifest("#old"));
    let source_path = write(
        &root,
        "packages/app/src/main.tsp",
        "export const value = 1\n",
    );
    write(
        &root,
        "packages/app/src/old/value.tsp",
        "export const old: Int = 1\n",
    );
    write(
        &root,
        "packages/app/src/changed/value.tsp",
        "export const changed: Int = 2\n",
    );
    write(
        &root,
        "packages/app/src/saved/value.tsp",
        "export const saved: Int = 3\n",
    );
    write(
        &root,
        "packages/app/src/watched/value.tsp",
        "export const watched: Int = 4\n",
    );

    let mut server = LspServer::with_stdlib_dir(Some(common::repo_stdlib()));
    initialize_at(&mut server, &root);
    open(
        &mut server,
        &file_uri(&source_path),
        "export const value = 1\n",
    );
    assert!(
        completion_for_marked(&mut server, &source_path, "import value from \"#ol|\";\n")
            .iter()
            .any(|label| label == "#old/*")
    );

    let manifest_uri = file_uri(&manifest_path);
    common::notify(
        &mut server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": manifest_uri,
                "languageId": "json",
                "version": 1,
                "text": manifest("#old"),
            }
        }),
    );

    let changed = manifest("#changed");
    common::notify(
        &mut server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": manifest_uri, "version": 2 },
            "contentChanges": [{ "text": changed }],
        }),
    );
    assert!(
        completion_for_marked(&mut server, &source_path, "import value from \"#ch|\";\n")
            .iter()
            .any(|label| label == "#changed/*")
    );

    let saved = manifest("#saved");
    common::notify(
        &mut server,
        "textDocument/didSave",
        json!({
            "textDocument": { "uri": manifest_uri },
            "text": saved,
        }),
    );
    assert!(
        completion_for_marked(&mut server, &source_path, "import value from \"#sa|\";\n")
            .iter()
            .any(|label| label == "#saved/*")
    );

    common::notify(
        &mut server,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": manifest_uri } }),
    );
    std::fs::write(&manifest_path, manifest("#watched")).expect("watched manifest");
    common::notify(
        &mut server,
        "workspace/didChangeWatchedFiles",
        json!({
            "changes": [{ "uri": manifest_uri, "type": 2 }],
        }),
    );
    assert!(
        completion_for_marked(&mut server, &source_path, "import value from \"#wa|\";\n")
            .iter()
            .any(|label| label == "#watched/*")
    );

    std::fs::remove_dir_all(root).ok();
}
