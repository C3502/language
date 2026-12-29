//! End-to-end JSON-RPC tests for Milestone P4 production LSP features:
//! signature help, references, rename, code-action auto import, and target
//! configuration.

use std::path::PathBuf;

use serde_json::{json, Value};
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
    assert!(
        response.get("error").is_none(),
        "unexpected JSON-RPC error: {response}"
    );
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

fn initialize_with_options(server: &mut LspServer, options: Value) {
    let response = request(
        server,
        1,
        "initialize",
        json!({
            "processId": null,
            "rootUri": null,
            "capabilities": {},
            "initializationOptions": options,
        }),
    );
    assert!(
        response.get("error").is_none(),
        "initialize failed: {response}"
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

fn offset_of(text: &str, needle: &str, occurrence: usize) -> usize {
    text.match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| panic!("`{needle}` occurrence {occurrence} not found"))
        .0
}

fn position_at_offset(text: &str, index: usize) -> Value {
    let prefix = &text[..index];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |position| position + 1);
    let character = prefix[line_start..].encode_utf16().count() as u32;
    json!({ "line": line, "character": character })
}

fn position_of(text: &str, needle: &str, occurrence: usize) -> Value {
    position_at_offset(text, offset_of(text, needle, occurrence))
}

fn offset_after(text: &str, context: &str, needle: &str) -> usize {
    let base = text
        .find(context)
        .unwrap_or_else(|| panic!("context `{context}` not found"));
    base + text[base..]
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not found after `{context}`"))
}

fn position_after(text: &str, context: &str, needle: &str) -> Value {
    position_at_offset(text, offset_after(text, context, needle))
}

fn range_of(text: &str, needle: &str, occurrence: usize) -> Value {
    let start = offset_of(text, needle, occurrence);
    json!({
        "start": position_at_offset(text, start),
        "end": position_at_offset(text, start + needle.len()),
    })
}

fn range_from(start: &Value, end: &Value) -> Value {
    json!({ "start": start, "end": end })
}

fn diagnostic_codes(notification: &Value) -> Vec<String> {
    notification["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|diagnostic| diagnostic["code"].as_str().map(str::to_string))
        .collect()
}

fn signature_help(server: &mut LspServer, uri: &str, position: Value) -> Value {
    result(request(
        server,
        100,
        "textDocument/signatureHelp",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
            "context": { "triggerKind": 2, "triggerCharacter": "," },
        }),
    ))
}

fn signature_matching<'a>(help: &'a Value, needle: &str) -> &'a Value {
    help["signatures"]
        .as_array()
        .expect("signature array")
        .iter()
        .find(|signature| {
            signature["label"]
                .as_str()
                .is_some_and(|label| label.contains(needle))
        })
        .unwrap_or_else(|| panic!("no signature containing `{needle}` in {help}"))
}

fn find_references(
    server: &mut LspServer,
    uri: &str,
    position: Value,
    include_declaration: bool,
) -> Value {
    result(request(
        server,
        101,
        "textDocument/references",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
            "context": { "includeDeclaration": include_declaration },
        }),
    ))
}

fn code_actions(server: &mut LspServer, uri: &str, range: Value) -> Value {
    result(request(
        server,
        102,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": range,
            "context": { "diagnostics": [] },
        }),
    ))
}

#[test]
fn signature_help_for_overloads_and_methods() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/signature.tsp";
    let source = "\
/**
 * Sum two values.
 * @param left The left operand.
 * @param right The right operand.
 */
function sum(left: Int, right: Int): Int { return left + right; }

/**
 * Scale one value.
 * @param value The single operand.
 */
function sum(value: Int): Int { return value; }

class Calculator {
  /**
   * Adds two values.
   * @param a First addend.
   * @param b Second addend.
   */
  add(a: Int, b: Int): Int { return a + b; }
}

let first = sum(1, 2);
let second = sum(3);
let calculator = Calculator();
let total = calculator.add(4, 5);
";
    open(&mut server, uri, source);

    let two_arg = signature_help(&mut server, uri, position_after(source, "sum(1, 2)", "2"));
    assert_eq!(two_arg["activeParameter"], 1);
    assert_eq!(two_arg["activeSignature"], 0);
    let signatures = two_arg["signatures"].as_array().expect("signatures");
    assert_eq!(signatures.len(), 2);
    let binary = signature_matching(&two_arg, "sum(left: Int, right: Int): Int");
    assert_eq!(binary["label"], "function sum(left: Int, right: Int): Int");
    assert_eq!(
        binary["parameters"],
        json!([
            {
                "label": "left: Int",
                "documentation": { "kind": "markdown", "value": "The left operand." },
            },
            {
                "label": "right: Int",
                "documentation": { "kind": "markdown", "value": "The right operand." },
            },
        ])
    );
    assert!(
        binary["documentation"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("Sum two values.")),
        "missing overload documentation: {binary}"
    );

    let one_arg = signature_help(&mut server, uri, position_after(source, "sum(3)", "3"));
    assert_eq!(one_arg["activeParameter"], 0);
    assert_eq!(one_arg["activeSignature"], 1);
    let unary = signature_matching(&one_arg, "sum(value: Int): Int");
    assert_eq!(unary["parameters"][0]["label"], "value: Int");
    assert_eq!(
        unary["parameters"][0]["documentation"]["value"],
        "The single operand."
    );

    let method = signature_help(
        &mut server,
        uri,
        position_after(source, "calculator.add(4, 5)", "5"),
    );
    assert_eq!(method["activeParameter"], 1);
    assert_eq!(method["activeSignature"], 0);
    assert_eq!(
        method["signatures"].as_array().expect("signatures").len(),
        1
    );
    let add = signature_matching(&method, "Calculator.add(a: Int, b: Int): Int");
    assert_eq!(add["label"], "(method) Calculator.add(a: Int, b: Int): Int");
    assert_eq!(
        add["parameters"][0]["documentation"]["value"],
        "First addend."
    );
    assert_eq!(
        add["parameters"][1]["documentation"]["value"],
        "Second addend."
    );
    assert!(
        add["documentation"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("Adds two values.")),
        "missing method documentation: {add}"
    );
}

#[test]
fn signature_help_for_stdlib_member() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/console.tsp";
    let source = "\
import { Console } from \"std/process\";

let written = Console.info(\"hello\");
";
    open(&mut server, uri, source);

    let help = signature_help(
        &mut server,
        uri,
        position_after(source, "Console.info(", "\"hello\""),
    );
    assert_eq!(help["activeParameter"], 0);
    assert_eq!(help["activeSignature"], 0);
    assert_eq!(help["signatures"].as_array().expect("signatures").len(), 1);
    let info = signature_matching(&help, "Console.info(message: String): void");
    assert_eq!(
        info["label"],
        "(method) Console.info(message: String): void"
    );
    assert_eq!(
        info["parameters"],
        json!([
            {
                "label": "message: String",
                "documentation": {
                    "kind": "markdown",
                    "value": "The text to write.",
                },
            },
        ])
    );
    assert!(
        info["documentation"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("Writes one informational line")),
        "missing stdlib JSDoc: {info}"
    );
}

fn reference_fixture() -> (&'static str, &'static str, &'static str, &'static str) {
    let lib_uri = "tsp://workspace/reference_lib.tsp";
    let main_uri = "tsp://workspace/reference_main.tsp";
    let lib_source = "\
/**
 * Says hello to the supplied name.
 * @param name The person to address.
 */
export function greet(name: String): String {
  return name;
}
";
    let main_source = "\
import { greet } from \"./reference_lib\";

function run(): String {
  return greet(\"world\");
}
";
    (lib_uri, main_uri, lib_source, main_source)
}

#[test]
fn find_references_across_modules_with_and_without_declaration() {
    let mut server = server_with_stdlib();
    let (lib_uri, main_uri, lib_source, main_source) = reference_fixture();
    open(&mut server, lib_uri, lib_source);
    open(&mut server, main_uri, main_source);

    let call_position = position_of(main_source, "greet", 1);
    let call_edit_range = range_of(main_source, "greet", 1);
    let import_range = range_of(main_source, "greet", 0);
    let declaration_range = range_of(lib_source, "greet", 0);

    let with_declaration = find_references(&mut server, main_uri, call_position.clone(), true);
    let with_declaration = with_declaration.as_array().expect("locations");
    assert_eq!(
        *with_declaration,
        vec![
            json!({ "uri": lib_uri, "range": declaration_range }),
            json!({ "uri": main_uri, "range": import_range }),
            json!({ "uri": main_uri, "range": call_edit_range }),
        ],
        "unexpected locations with declaration"
    );

    let without_declaration = find_references(&mut server, main_uri, call_position, false);
    let without_declaration = without_declaration.as_array().expect("locations");
    assert_eq!(
        *without_declaration,
        vec![
            json!({ "uri": main_uri, "range": import_range }),
            json!({ "uri": main_uri, "range": call_edit_range }),
        ],
        "unexpected locations without declaration"
    );
}

#[test]
fn prepare_rename_and_rename_across_modules() {
    let mut server = server_with_stdlib();
    let (lib_uri, main_uri, lib_source, main_source) = reference_fixture();
    open(&mut server, lib_uri, lib_source);
    open(&mut server, main_uri, main_source);

    let call_position = position_of(main_source, "greet", 1);
    let prepared = result(request(
        &mut server,
        110,
        "textDocument/prepareRename",
        json!({
            "textDocument": { "uri": main_uri },
            "position": call_position.clone(),
        }),
    ));
    assert_eq!(
        prepared,
        json!({
            "range": range_of(main_source, "greet", 1),
            "placeholder": "greet",
        })
    );

    let renamed = result(request(
        &mut server,
        111,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": main_uri },
            "position": call_position,
            "newName": "welcome",
        }),
    ));
    let changes = renamed["changes"].as_object().expect("changes map");
    assert_eq!(changes.len(), 2);
    assert_eq!(
        changes[lib_uri],
        json!([{
            "range": range_of(lib_source, "greet", 0),
            "newText": "welcome",
        }])
    );
    assert_eq!(
        changes[main_uri],
        json!([
            {
                "range": range_of(main_source, "greet", 0),
                "newText": "welcome",
            },
            {
                "range": range_of(main_source, "greet", 1),
                "newText": "welcome",
            },
        ])
    );
    assert_eq!(
        changes
            .values()
            .map(|edits| edits.as_array().expect("edits").len())
            .sum::<usize>(),
        3
    );
}

#[test]
fn rename_refuses_stdlib_symbols_and_invalid_identifiers() {
    let mut server = server_with_stdlib();
    let uri = "tsp://workspace/stdio_rename.tsp";
    let source = "\
import { Console } from \"std/process\";

Console.info(\"hello\");
";
    open(&mut server, uri, source);
    let console_import = position_of(source, "Console", 0);
    let console_member = position_of(source, "Console", 1);

    let prepare_import = result(request(
        &mut server,
        120,
        "textDocument/prepareRename",
        json!({ "textDocument": { "uri": uri }, "position": console_import }),
    ));
    assert_eq!(prepare_import, Value::Null);

    let prepare_member = result(request(
        &mut server,
        121,
        "textDocument/prepareRename",
        json!({ "textDocument": { "uri": uri }, "position": console_member.clone() }),
    ));
    assert_eq!(prepare_member, Value::Null);

    let info_position = position_of(source, "info", 0);
    let prepare_info = result(request(
        &mut server,
        122,
        "textDocument/prepareRename",
        json!({ "textDocument": { "uri": uri }, "position": info_position }),
    ));
    assert_eq!(prepare_info, Value::Null);

    // References still resolve stdlib symbols, proving rename's `null` is a
    // refusal for standard-library targets rather than a resolution failure.
    let console_references = find_references(&mut server, uri, console_import, false);
    assert_eq!(
        console_references.as_array().map(Vec::len),
        Some(2),
        "expected import and member-object references to Console: {console_references}"
    );

    let rename_stdlib = result(request(
        &mut server,
        123,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": uri },
            "position": console_member.clone(),
            "newName": "Log",
        }),
    ));
    assert_eq!(rename_stdlib, Value::Null);

    for (id, new_name) in [(124, "class"), (125, "1bad"), (126, "has space")] {
        let response = request(
            &mut server,
            id,
            "textDocument/rename",
            json!({
                "textDocument": { "uri": uri },
                "position": console_member,
                "newName": new_name,
            }),
        );
        assert_eq!(
            response["error"]["code"], -32602,
            "expected invalid-params error for `{new_name}`: {response}"
        );
        assert!(response.get("result").is_none());
    }
}

#[test]
fn code_action_auto_import_stdlib_and_merge_existing_import() {
    let mut server = server_with_stdlib();

    // 1. Missing value symbol without imports inserts at the top of the file.
    let console_uri = "tsp://workspace/auto_console.tsp";
    let console_source = "Console.info(\"hello\");\n";
    open(&mut server, console_uri, console_source);
    let actions = code_actions(
        &mut server,
        console_uri,
        range_of(console_source, "Console", 0),
    );
    let console_action = actions
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["title"] == "Import 'Console' from \"std/process\"")
        .unwrap_or_else(|| panic!("missing Console quick fix in {actions}"));
    assert_eq!(console_action["kind"], "quickfix");
    assert_eq!(
        console_action["edit"]["changes"][console_uri],
        json!([{
            "range": range_from(&json!({ "line": 0, "character": 0 }), &json!({ "line": 0, "character": 0 })),
            "newText": "import { Console } from \"std/process\"\n",
        }])
    );

    // 2. Missing type symbol resolves to the stdlib collections module.
    let generator_uri = "tsp://workspace/auto_generator.tsp";
    let generator_source = "\
interface Holder {
  value: Generator<Int>;
}
";
    open(&mut server, generator_uri, generator_source);
    let actions = code_actions(
        &mut server,
        generator_uri,
        range_of(generator_source, "Generator", 0),
    );
    let generator_action = actions
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["title"] == "Import 'Generator' from \"std/collections\"")
        .unwrap_or_else(|| panic!("missing Generator quick fix in {actions}"));
    assert_eq!(generator_action["kind"], "quickfix");
    assert_eq!(
        generator_action["edit"]["changes"][generator_uri],
        json!([{
            "range": range_from(&json!({ "line": 0, "character": 0 }), &json!({ "line": 0, "character": 0 })),
            "newText": "import type { Generator } from \"std/collections\"\n",
        }])
    );

    // 3. An existing named import from the same specifier is extended in place.
    let merge_uri = "tsp://workspace/auto_merge.tsp";
    let merge_source = "\
import { Process } from \"std/process\";

let current = Process.getCurrentProcess();
Console.info(\"hello\");
";
    open(&mut server, merge_uri, merge_source);
    let actions = code_actions(&mut server, merge_uri, range_of(merge_source, "Console", 0));
    let merge_action = actions
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["title"] == "Import 'Console' from \"std/process\"")
        .unwrap_or_else(|| panic!("missing merged Console quick fix in {actions}"));
    let insert_offset = offset_of(merge_source, "Process", 0) + "Process".len();
    let expected_range = range_from(
        &position_at_offset(merge_source, insert_offset),
        &position_at_offset(merge_source, insert_offset),
    );
    assert_eq!(
        merge_action["edit"]["changes"][merge_uri],
        json!([{
            "range": expected_range,
            "newText": ", Console",
        }])
    );
}

#[test]
fn did_change_configuration_updates_and_clears_target_diagnostics() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib_dir()));
    initialize_with_options(&mut server, json!({ "platform": "windows" }));
    assert_eq!(
        server.workspace().target().platform,
        tsp_sema::PlatformTarget::Windows
    );

    let main_uri = "tsp://workspace/target_main.tsp";
    let main_source = "\
import { Platform, PlatformTarget } from \"std\";

@Platform(PlatformTarget.Windows)
function windowsOnly(): String {
  return \"win\";
}

function run(): String {
  return windowsOnly();
}
";
    let main_diagnostics = open(&mut server, main_uri, main_source);
    assert!(
        !diagnostic_codes(&main_diagnostics).contains(&"E2008".to_string()),
        "windows target should keep windowsOnly active: {main_diagnostics}"
    );

    let other_uri = "tsp://workspace/target_other.tsp";
    let other_source = "\
import { Platform, PlatformTarget } from \"std\";

@Platform(PlatformTarget.Windows)
function onlyWindows(): Int { return 1; }

let value: Int = onlyWindows();
";
    let other_diagnostics = open(&mut server, other_uri, other_source);
    assert!(
        !diagnostic_codes(&other_diagnostics).contains(&"E2008".to_string()),
        "windows target should keep onlyWindows active: {other_diagnostics}"
    );

    let notifications = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({
            "settings": {
                "tsp": {
                    "platform": "linux",
                    "architecture": "x64",
                    "evaluation": "runtime",
                },
            },
        }),
    );
    let published: Vec<Value> = notifications
        .into_iter()
        .filter(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .collect();
    assert_eq!(
        published.len(),
        2,
        "expected diagnostics for every open document: {published:?}"
    );
    assert_eq!(
        server.workspace().target().platform,
        tsp_sema::PlatformTarget::Linux
    );
    assert_eq!(
        server.workspace().target().architecture,
        tsp_sema::ArchitectureTarget::X64
    );
    assert_eq!(
        server.workspace().target().evaluation,
        tsp_sema::EvaluationPhase::Runtime
    );

    let by_uri = |uri: &str| -> Value {
        published
            .iter()
            .find(|message| message["params"]["uri"] == uri)
            .cloned()
            .unwrap_or_else(|| panic!("missing diagnostics for {uri}: {published:?}"))
    };
    let main_after = by_uri(main_uri);
    let main_messages: Vec<&str> = main_after["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .collect();
    assert!(
        main_messages
            .iter()
            .any(|message| message.contains("cannot find name `windowsOnly`")),
        "missing windowsOnly diagnostic after platform switch: {main_after}"
    );
    let other_after = by_uri(other_uri);
    let other_messages: Vec<&str> = other_after["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .collect();
    assert!(
        other_messages
            .iter()
            .any(|message| message.contains("cannot find name `onlyWindows`")),
        "missing onlyWindows diagnostic after platform switch: {other_after}"
    );

    let invalid_notifications = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({
            "settings": {
                "tsp": {
                    "platform": "not-a-platform",
                    "architecture": "not-an-architecture",
                    "evaluation": "not-an-evaluation",
                },
            },
        }),
    );
    assert_eq!(
        server.workspace().target(),
        tsp_sema::CompilationTarget {
            platform: tsp_sema::PlatformTarget::Linux,
            architecture: tsp_sema::ArchitectureTarget::X64,
            evaluation: tsp_sema::EvaluationPhase::Runtime,
        }
    );
    assert_eq!(
        invalid_notifications
            .iter()
            .filter(
                |message| message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
            )
            .count(),
        2
    );

    let clear_notifications = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({
            "settings": {
                "tsp": {
                    "platform": "",
                    "architecture": null,
                    "evaluation": null,
                },
            },
        }),
    );
    let default_target = tsp_sema::CompilationTarget::host();
    assert_eq!(server.workspace().target(), default_target);
    let clear_published: Vec<&Value> = clear_notifications
        .iter()
        .filter(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .collect();
    assert_eq!(clear_published.len(), 2);
    let main_after_clear = clear_published
        .iter()
        .find(|message| message["params"]["uri"] == main_uri)
        .expect("missing cleared diagnostics for main document");
    let main_has_windows_error = main_after_clear["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .any(|message| message.contains("cannot find name `windowsOnly`"));
    assert_eq!(
        main_has_windows_error,
        default_target.platform != tsp_sema::PlatformTarget::Windows,
        "diagnostics did not reflect the cleared host target: {main_after_clear}"
    );
}
