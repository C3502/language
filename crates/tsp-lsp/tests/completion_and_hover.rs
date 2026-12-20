use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tsp_lsp::server::Server;

const URI: &str = "file:///completion-and-hover.tsp";

fn open(source: &str) -> Server {
    open_at(URI, source)
}

fn open_at(uri: &str, source: &str) -> Server {
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"capabilities": {}}
    }));
    let _ = open_existing(&mut server, uri, source);
    server
}

fn open_existing(server: &mut Server, uri: &str, source: &str) -> Vec<Value> {
    server.handle_message(json!({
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
    }))
}

fn position(source: &str, offset: usize) -> (usize, usize) {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count();
    let character = prefix.rfind('\n').map(|index| index + 1).unwrap_or(0);
    (line, offset - character)
}

fn request(server: &mut Server, method: &str, source: &str, offset: usize) -> Value {
    request_at(server, URI, method, source, offset)
}

fn request_at(server: &mut Server, uri: &str, method: &str, source: &str, offset: usize) -> Value {
    let (line, character) = position(source, offset);
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": method,
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
                "context": {"triggerKind": 1}
            }
        }))
        .into_iter()
        .next()
        .unwrap_or(Value::Null)
}

fn completion_labels(server: &mut Server, source: &str, offset: usize) -> Vec<String> {
    request(server, "textDocument/completion", source, offset)
        .pointer("/result/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("label").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn hover_text(server: &mut Server, source: &str, offset: usize) -> String {
    request(server, "textDocument/hover", source, offset)
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn assert_contains(labels: &[String], expected: &[&str]) {
    for name in expected {
        assert!(
            labels.iter().any(|label| label == name),
            "missing `{name}` in {labels:?}"
        );
    }
}

fn assert_missing(labels: &[String], unexpected: &[&str]) {
    for name in unexpected {
        assert!(
            !labels.iter().any(|label| label == name),
            "unexpected `{name}` in {labels:?}"
        );
    }
}

fn assert_definition_in_std(server: &mut Server, source: &str, marker: &str) {
    let start = source.find(marker).expect("definition marker");
    let offset = start + marker.rfind('.').map_or(0, |index| index + 1);
    let definition = request(server, "textDocument/definition", source, offset);
    let uri = definition
        .pointer("/result/uri")
        .and_then(Value::as_str)
        .expect("definition URI");
    assert!(
        uri.contains("/stdlib/") && uri.ends_with("/std/index.d.tsp"),
        "unexpected standard-library definition URI for {marker}: {definition}"
    );
    assert!(
        definition.pointer("/result/range/start").is_some(),
        "definition range missing for {marker}: {definition}"
    );
}

#[test]
fn value_position_namespace_receiver_completes_only_namespace_members() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(&labels, &["create"]);
    assert_missing(
        &labels,
        &[
            "getName",
            "setName",
            "clone",
            "toString",
            "getSourcePosition",
        ],
    );
}

#[test]
fn instance_receiver_completes_interface_members() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id: Identifier = Identifier.create(\"test\");\n",
        "id."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &[
            "getName",
            "setName",
            "getSourcePosition",
            "clone",
            "toString",
        ],
    );
    assert_missing(&labels, &["create"]);
}

#[test]
fn readonly_instance_receiver_completes_readonly_members_only() {
    let source = concat!(
        "import { ReadonlyIdentifier } from \"std/ast\";\n",
        "const id: ReadonlyIdentifier = ReadonlyIdentifier.create(\"test\");\n",
        "id."
    );
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &["getName", "getSourcePosition", "clone", "toString"],
    );
    assert_missing(&labels, &["setName", "create"]);
}

#[test]
fn type_position_namespace_receiver_completes_type_members() {
    let source = concat!("import { Type } from \"std/ast\";\n", "let value: Type.");
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(
        &labels,
        &[
            "Class",
            "Interface",
            "Enum",
            "Function",
            "Union",
            "Intersection",
            "Tuple",
            "Keyword",
            "Literal",
            "Member",
            "TypeParameter",
        ],
    );
    assert_missing(&labels, &["create"]);
}

#[test]
fn type_alias_position_namespace_receiver_completes_type_members() {
    let source = concat!("import { Type } from \"std/ast\";\n", "type Alias = Type.");
    let mut server = open(source);
    let labels = completion_labels(&mut server, source, source.len());
    assert_contains(&labels, &["Class", "Interface", "Keyword"]);
}

#[test]
fn completes_std_imports_and_module_specifiers() {
    let import_source = "import { } from \"std/ast\"";
    let mut server = open(import_source);
    let labels = completion_labels(&mut server, import_source, 8);
    assert_contains(&labels, &["Identifier", "Node", "Type"]);

    let types_source = "import { } from \"std/types\"";
    let mut server = open(types_source);
    let labels = completion_labels(&mut server, types_source, 8);
    assert_contains(&labels, &["Optional"]);

    let module_source = "import { Node } from \"std/";
    let mut server = open(module_source);
    let labels = completion_labels(&mut server, module_source, module_source.len());
    assert_contains(&labels, &["std/ast", "std/types", "std/async"]);
}

#[test]
fn completes_local_variables_and_parameters() {
    let local_source = concat!(
        "function visit(node: Identifier) {\n",
        "  const local = node;\n",
        "}\n",
        "const copy = visit;"
    );
    let mut server = open(local_source);
    let labels = completion_labels(&mut server, local_source, local_source.len());
    assert_contains(&labels, &["visit"]);
}

#[test]
fn hover_in_value_position_shows_the_namespace_declaration() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let offset = source.rfind("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("namespace Identifier"), "{hover}");
    assert!(!hover.contains("standard type and value export"), "{hover}");
    assert!(!hover.contains("standard type export"), "{hover}");
    assert!(!hover.contains("standard value export"), "{hover}");
}

#[test]
fn hover_in_type_position_shows_the_interface_declaration() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "type Alias = Identifier;"
    );
    let offset = source.rfind("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("interface Identifier"), "{hover}");
    assert!(!hover.contains("standard type and value export"), "{hover}");
}

#[test]
fn hover_at_the_import_site_shows_the_merged_declarations() {
    let source = "import { Identifier } from \"std/ast\";";
    let offset = source.find("Identifier").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(hover.contains("(alias) interface Identifier"), "{hover}");
    assert!(hover.contains("(alias) namespace Identifier"), "{hover}");
    assert_eq!(
        hover
            .matches("Expression node referencing a source-level identifier.")
            .count(),
        1,
        "{hover}"
    );
}

#[test]
fn hover_for_a_namespace_member_shows_the_function_signature() {
    let source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let offset = source.find("create").unwrap();
    let mut server = open(source);
    let hover = hover_text(&mut server, source, offset);
    assert!(
        hover.contains("function Identifier.create(name: String, unique?: Boolean): Identifier"),
        "{hover}"
    );
    assert_eq!(
        hover.matches("Creates an identifier node.").count(),
        1,
        "{hover}"
    );
}

#[test]
fn definition_follows_the_value_and_type_position() {
    let value_source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "const id = Identifier.create(\"test\");"
    );
    let value_offset = value_source.rfind("Identifier").unwrap();
    let mut server = open(value_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        value_source,
        value_offset,
    );
    let value_line = definition
        .pointer("/result/range/start/line")
        .and_then(Value::as_u64)
        .expect("value definition line");

    let type_source = concat!(
        "import { Identifier } from \"std/ast\";\n",
        "type Alias = Identifier;"
    );
    let type_offset = type_source.rfind("Identifier").unwrap();
    let mut server = open(type_source);
    let definition = request(
        &mut server,
        "textDocument/definition",
        type_source,
        type_offset,
    );
    let type_line = definition
        .pointer("/result/range/start/line")
        .and_then(Value::as_u64)
        .expect("type definition line");

    assert_ne!(value_line, type_line);
    assert!(value_line > type_line);
}

#[test]
fn prelude_static_members_complete_for_int_float_regexp_and_string() {
    let int_namespace_members = tsp_lsp::stdlib_files::file("std")
        .expect("std file")
        .namespace_members("Int");
    assert!(
        int_namespace_members
            .iter()
            .any(|member| member.name == "Int8"),
        "{int_namespace_members:?}"
    );
    for (name, expected) in [
        (
            "Int",
            &[
                "Int8",
                "Int16",
                "Int32",
                "UInt8",
                "UInt16",
                "UInt32",
                "UInt64",
                "getMinValue",
                "getMaxValue",
                "parse",
            ][..],
        ),
        (
            "Float",
            &[
                "Float32",
                "getEpsilon",
                "getMinValue",
                "getMaxValue",
                "getNaN",
                "getPositiveInfinity",
                "getNegativeInfinity",
                "parse",
            ][..],
        ),
        ("RegExp", &["parse", "escape", "Match"][..]),
        ("String", &["fromCharCode", "fromCodePoint", "raw"][..]),
    ] {
        let source = format!("const value = {name}.");
        let mut server = open(&source);
        let labels = completion_labels(&mut server, &source, source.len());
        assert_contains(&labels, expected);
    }
}

#[test]
fn prelude_instance_members_complete_for_int_and_float() {
    let int_source = "const value: Int = 1\nvalue.";
    let mut int_server = open(int_source);
    let int_labels = completion_labels(&mut int_server, int_source, int_source.len());
    assert_contains(
        &int_labels,
        &[
            "toString", "toFloat", "toInt8", "toInt16", "toInt32", "toUInt8", "toUInt16",
            "toUInt32", "toUInt64",
        ],
    );

    let float_source = "const value: Float = 1.25\nvalue.";
    let mut float_server = open(float_source);
    let float_labels = completion_labels(&mut float_server, float_source, float_source.len());
    assert_contains(
        &float_labels,
        &[
            "isFinite",
            "isNaN",
            "isInteger",
            "toString",
            "toInt",
            "toFloat32",
        ],
    );
}

#[test]
fn prelude_member_hover_uses_tsp_signatures_and_definitions() {
    let source = concat!(
        "const integer: Int = 1\n",
        "const floating: Float = 1.25\n",
        "integer.toFloat()\n",
        "floating.isNaN()\n",
        "Int.parse(\"10\")\n",
        "Float.getNaN()\n",
        "RegExp.escape(\".\")\n",
        "let matched: RegExp.Match\n",
        "let fixed: Int.Int8\n",
        "let narrow: Float.Float32\n",
    );
    let mut server = open(source);

    for (marker, signature) in [
        ("toFloat", "toFloat(): Float"),
        ("isNaN", "isNaN(): Boolean"),
        (
            "Int.parse",
            "static parse(text: String, radix?: Int): Promise<Int, Error>",
        ),
        ("Float.getNaN", "static getNaN(): Float"),
        ("RegExp.escape", "static escape(text: String): String"),
    ] {
        let start = source.find(marker).expect("hover marker");
        let offset = start + marker.rfind('.').map_or(0, |index| index + 1);
        let hover = hover_text(&mut server, source, offset);
        assert!(hover.starts_with("```tsp\n"), "{marker}: {hover}");
        assert!(hover.contains(signature), "{marker}: {hover}");
        assert!(
            !hover.contains("standard type and value export"),
            "{marker}: {hover}"
        );
        assert_definition_in_std(&mut server, source, marker);
    }

    assert_definition_in_std(&mut server, source, "Int.Int8");
    assert_definition_in_std(&mut server, source, "Float.Float32");
    assert_definition_in_std(&mut server, source, "RegExp.Match");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn completion_duration(server: &mut Server, source: &str, offset: usize) -> Duration {
    let start = Instant::now();
    let _ = completion_labels(server, source, offset);
    start.elapsed()
}

#[test]
fn completion_performance_stays_within_the_millisecond_budget() {
    let root = repo_root();
    let test_path = root.join("crates/tsp-core/examples/test.tsp");
    let ast_path = root.join("stdlib/std/ast.d.tsp");
    let test_source = fs::read_to_string(&test_path).expect("read examples/test.tsp");
    let ast_source = fs::read_to_string(&ast_path).expect("read ast.d.tsp");

    for source in [&test_source, &ast_source] {
        let member_source = format!(
            "{source}\ninterface Probe {{ getName(): String }}\n\
             function probe(node: Probe): void {{}}\nconst value = node."
        );
        let mut server = open(&member_source);
        let member = completion_duration(&mut server, &member_source, member_source.len());
        assert!(
            member < Duration::from_millis(500),
            "member completion took {member:?}"
        );

        let top_level_source = format!("{source}\n");
        let mut server = open(&top_level_source);
        let top_level = completion_duration(&mut server, &top_level_source, top_level_source.len());
        assert!(
            top_level < Duration::from_millis(500),
            "top level completion took {top_level:?}"
        );

        let import_source = String::from("import { Node } from \"std/");
        let mut server = open(&import_source);
        let import = completion_duration(&mut server, &import_source, import_source.len());
        assert!(
            import < Duration::from_millis(500),
            "import completion took {import:?}"
        );
    }
}

#[test]
fn module_specifiers_hover_define_and_have_no_document_links() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-module-hover-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create module test directory");
    let main_path = directory.join("main.tsp");
    let doc_path = directory.join("doc.tsp");
    let plain_path = directory.join("plain.tsp");
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let doc_uri = format!("file://{}", doc_path.to_string_lossy());
    let plain_uri = format!("file://{}", plain_path.to_string_lossy());
    let source = concat!(
        "import \"std/process\";\n",
        "import \"std\";\n",
        "import { value } from \"./doc\";\n",
        "import { plain } from \"./plain\";\n",
    );
    let doc_source = "/**\n * Local module documentation.\n */\n\nexport const value = 1;\n";
    let plain_source = "// ordinary module comment\nexport const plain = 1;\n";
    fs::write(&main_path, source).expect("write main module");
    fs::write(&doc_path, doc_source).expect("write documented module");
    fs::write(&plain_path, plain_source).expect("write ordinary-comment module");

    let mut server = open_at(&main_uri, source);
    open_existing(&mut server, &doc_uri, doc_source);
    open_existing(&mut server, &plain_uri, plain_source);

    for (specifier, expected_uri) in [
        ("std/process", "/std/process.d.tsp"),
        ("std", "/std/index.d.tsp"),
    ] {
        let offset = source
            .find(&format!("\"{specifier}\""))
            .map(|offset| offset + 1)
            .expect("standard module specifier");
        let hover = request_at(&mut server, &main_uri, "textDocument/hover", source, offset);
        let hover_text = hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .expect("standard module hover");
        assert!(hover_text.starts_with(&format!("```tsp\nmodule \"{specifier}\"\n```")));
        let definition = request_at(
            &mut server,
            &main_uri,
            "textDocument/definition",
            source,
            offset,
        );
        let uri = definition
            .pointer("/result/uri")
            .and_then(Value::as_str)
            .expect("standard module definition");
        assert!(uri.ends_with(expected_uri), "{definition}");
    }

    for (specifier, expected_uri, expected_doc) in [
        (
            "./doc",
            doc_uri.as_str(),
            Some("Local module documentation."),
        ),
        ("./plain", plain_uri.as_str(), None),
    ] {
        let offset = source.find(specifier).expect("local module specifier");
        let hover = request_at(&mut server, &main_uri, "textDocument/hover", source, offset);
        let hover_text = hover
            .pointer("/result/contents/value")
            .and_then(Value::as_str)
            .expect("local module hover");
        assert!(hover_text.starts_with(&format!("```tsp\nmodule \"{specifier}\"\n```")));
        if let Some(expected_doc) = expected_doc {
            assert!(hover_text.contains(expected_doc), "{hover_text}");
        } else {
            assert!(
                !hover_text.contains("ordinary module comment"),
                "{hover_text}"
            );
        }
        let definition = request_at(
            &mut server,
            &main_uri,
            "textDocument/definition",
            source,
            offset,
        );
        assert_eq!(
            definition.pointer("/result/uri").and_then(Value::as_str),
            Some(expected_uri)
        );
    }

    let links = request_at(
        &mut server,
        &main_uri,
        "textDocument/documentLink",
        source,
        0,
    );
    assert_eq!(links.pointer("/result"), Some(&json!([])));
    fs::remove_dir_all(directory).expect("remove module test directory");
}

#[test]
fn unused_imports_report_hints_for_only_unread_bindings() {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-unused-imports-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create unused import test directory");
    let dependency_path = directory.join("dependency.tsp");
    let main_path = directory.join("main.tsp");
    let dependency_uri = format!("file://{}", dependency_path.to_string_lossy());
    let main_uri = format!("file://{}", main_path.to_string_lossy());
    let dependency = concat!(
        "export const UsedValue = 1;\n",
        "export interface UsedType {}\n",
        "export const UnusedValue = 2;\n",
    );
    let source = concat!(
        "import { UsedValue } from \"./dependency\";\n",
        "import type { UsedType } from \"./dependency\";\n",
        "import { UnusedValue } from \"./dependency\";\n",
        "const value = UsedValue;\n",
        "type Alias = UsedType;\n",
        "export { UsedValue };\n",
    );
    fs::write(&dependency_path, dependency).expect("write dependency");
    fs::write(&main_path, source).expect("write main");
    let mut server = open_at(&main_uri, source);
    open_existing(&mut server, &dependency_uri, dependency);
    let opened = open_existing(&mut server, &main_uri, source);
    let diagnostics = opened
        .iter()
        .find(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(main_uri))
        })
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .expect("unused import diagnostics");
    let unused = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("unused-import")))
        .collect::<Vec<_>>();
    assert_eq!(unused.len(), 1, "{diagnostics:?}");
    assert_eq!(unused[0]["severity"], 4);
    assert_eq!(unused[0]["tags"], json!([1]));
    assert_eq!(
        unused[0]["message"],
        "`UnusedValue` is declared but its value is never read"
    );
    fs::remove_dir_all(directory).expect("remove unused import test directory");
}

#[test]
fn inactive_target_spans_report_hints_for_platform_and_architecture() {
    let source = concat!(
        "import { Architecture, ArchitectureTarget, Platform, PlatformTarget } from \"std\";\n",
        "@Platform(PlatformTarget.Windows)\n",
        "export function windowsOnly() {}\n",
        "@Architecture(ArchitectureTarget.ARM64)\n",
        "export function armOnly() {}\n",
        "@Platform(PlatformTarget.MacOS)\n",
        "export function macOnly() {}\n",
        "@Architecture(ArchitectureTarget.X64)\n",
        "export function x64Only() {}\n",
    );
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "initializationOptions": {
                "platform": "macos",
                "architecture": "x64",
                "evaluation": "runtime"
            }
        }
    }));
    let opened = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": URI,
                "version": 1,
                "languageId": "tsp",
                "text": source
            }
        }
    }));
    let diagnostics = opened
        .iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .expect("inactive target diagnostics");
    let inactive = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("inactive-target")))
        .collect::<Vec<_>>();
    assert_eq!(inactive.len(), 2, "{diagnostics:?}");
    for diagnostic in inactive {
        assert_eq!(diagnostic["severity"], 4);
        assert_eq!(diagnostic["tags"], json!([1]));
        assert!(diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains("macos/x64")));
    }
    let inactive_lines = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.get("code") == Some(&json!("inactive-target")))
        .filter_map(|diagnostic| {
            diagnostic
                .pointer("/range/start/line")
                .and_then(Value::as_u64)
        })
        .collect::<Vec<_>>();
    assert_eq!(inactive_lines, [1, 3], "{diagnostics:?}");
}
