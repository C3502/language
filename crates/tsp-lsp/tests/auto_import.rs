use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use tsp_lsp::server::Server;

const URI: &str = "file:///auto-import.tsp";

fn open_at(uri: &str, source: &str) -> (Server, Vec<Value>) {
    let mut server = Server::new();
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "capabilities": {} }
    }));
    let notifications = open_existing(&mut server, uri, source);
    (server, notifications)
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

fn position(source: &str, offset: usize) -> (u64, u64) {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() as u64;
    let line_start = prefix.rfind('\n').map(|index| index + 1).unwrap_or(0);
    (line, (offset - line_start) as u64)
}

fn request_at(server: &mut Server, uri: &str, method: &str, source: &str, offset: usize) -> Value {
    let (line, character) = position(source, offset);
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": method,
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": { "triggerKind": 1 }
            }
        }))
        .into_iter()
        .next()
        .unwrap_or(Value::Null)
}

fn completion_items_at(server: &mut Server, uri: &str, source: &str, offset: usize) -> Vec<Value> {
    request_at(server, uri, "textDocument/completion", source, offset)
        .pointer("/result/items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn completion_items(source: &str, offset: usize) -> Vec<Value> {
    let (mut server, _) = open_at(URI, source);
    completion_items_at(&mut server, URI, source, offset)
}

fn auto_items(items: &[Value]) -> Vec<&Value> {
    items
        .iter()
        .filter(|item| {
            item.get("detail")
                .and_then(Value::as_str)
                .is_some_and(|detail| detail.starts_with("Auto import from "))
        })
        .collect()
}

fn find_auto_item<'a>(items: &'a [Value], label: &str, specifier: &str) -> &'a Value {
    auto_items(items)
        .into_iter()
        .find(|item| {
            item.get("label").and_then(Value::as_str) == Some(label)
                && item
                    .get("detail")
                    .and_then(Value::as_str)
                    .is_some_and(|detail| detail.contains(&format!("\"{specifier}\"")))
        })
        .unwrap_or_else(|| panic!("missing auto import `{label}` from `{specifier}` in {items:#?}"))
}

fn has_auto_item(items: &[Value], label: &str, specifier: &str) -> bool {
    auto_items(items).into_iter().any(|item| {
        item.get("label").and_then(Value::as_str) == Some(label)
            && item
                .get("detail")
                .and_then(Value::as_str)
                .is_some_and(|detail| detail.contains(&format!("\"{specifier}\"")))
    })
}

fn offset_of_position(source: &str, line: u64, character: u64) -> usize {
    let mut current_line = 0u64;
    let mut line_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if current_line == line {
            break;
        }
        if byte == b'\n' {
            current_line += 1;
            line_start = index + 1;
        }
    }
    assert_eq!(current_line, line, "line {line} out of range");
    line_start + character as usize
}

fn edit_range(source: &str, range: &Value) -> (usize, usize) {
    let start = offset_of_position(
        source,
        range["start"]["line"].as_u64().expect("start line"),
        range["start"]["character"]
            .as_u64()
            .expect("start character"),
    );
    let end = offset_of_position(
        source,
        range["end"]["line"].as_u64().expect("end line"),
        range["end"]["character"].as_u64().expect("end character"),
    );
    (start, end)
}

fn collect_edits(source: &str, edits: &mut Vec<(usize, usize, String)>, edit: &Value) {
    let (start, end) = edit_range(source, &edit["range"]);
    edits.push((
        start,
        end,
        edit["newText"].as_str().expect("edit newText").to_owned(),
    ));
}

fn apply_edits(source: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    for pair in edits.windows(2) {
        assert!(
            pair[0].1 <= pair[1].0,
            "overlapping edits: {:?} and {:?}",
            pair[0],
            pair[1]
        );
    }
    let mut result = source.to_owned();
    for (start, end, text) in edits.into_iter().rev() {
        result.replace_range(start..end, &text);
    }
    result
}

fn apply_completion_item(source: &str, item: &Value) -> String {
    let mut edits = Vec::new();
    collect_edits(source, &mut edits, &item["textEdit"]);
    if let Some(additional) = item.get("additionalTextEdits").and_then(Value::as_array) {
        for edit in additional {
            collect_edits(source, &mut edits, edit);
        }
    }
    apply_edits(source, edits)
}

fn apply_code_action(source: &str, action: &Value) -> String {
    let edits = action
        .pointer("/edit/changes")
        .and_then(Value::as_object)
        .and_then(|changes| changes.values().next())
        .and_then(Value::as_array)
        .expect("action edits");
    let mut collected = Vec::new();
    for edit in edits {
        collect_edits(source, &mut collected, edit);
    }
    apply_edits(source, collected)
}

fn temp_directory(label: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "tsp-lsp-auto-import-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create temp directory");
    directory
}

fn file_uri(path: &std::path::Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

fn diagnostics_for(server: &mut Server, uri: &str, source: &str) -> Vec<Value> {
    let notifications = open_existing(server, uri, source);
    notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

fn code_actions_for_diagnostic(server: &mut Server, uri: &str, diagnostic: &Value) -> Vec<Value> {
    let response = server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": uri },
                "range": diagnostic["range"],
                "context": { "diagnostics": [diagnostic] }
            }
        }))
        .into_iter()
        .next()
        .unwrap_or(Value::Null);
    response["result"].as_array().cloned().unwrap_or_default()
}

#[test]
fn stdlib_module_symbols_are_auto_imported_in_matching_contexts() {
    struct Case {
        specifier: &'static str,
        label: &'static str,
        source: &'static str,
        kind: u8,
    }

    let cases = [
        // std
        Case {
            specifier: "std",
            label: "Error",
            source: "const value = Erro",
            kind: 7,
        },
        Case {
            specifier: "std",
            label: "Platform",
            source: "@Plat",
            kind: 27,
        },
        Case {
            specifier: "std",
            label: "Retention",
            source: "@Retent",
            kind: 26,
        },
        // std/operator
        Case {
            specifier: "std/operator",
            label: "Ordering",
            source: "const value = Order",
            kind: 13,
        },
        Case {
            specifier: "std/operator",
            label: "Addition",
            source: "let value: Addit",
            kind: 8,
        },
        // std/types
        Case {
            specifier: "std/types",
            label: "Optional",
            source: "let value: Opt",
            kind: 8,
        },
        Case {
            specifier: "std/types",
            label: "Disposable",
            source: "let value: Dispos",
            kind: 8,
        },
        // std/collections
        Case {
            specifier: "std/collections",
            label: "Array",
            source: "const value = Arra",
            kind: 7,
        },
        Case {
            specifier: "std/collections",
            label: "Map",
            source: "const value = Ma",
            kind: 7,
        },
        Case {
            specifier: "std/collections",
            label: "Set",
            source: "const value = Set",
            kind: 7,
        },
        Case {
            specifier: "std/collections",
            label: "Iterator",
            source: "const value = Iterat",
            kind: 8,
        },
        Case {
            specifier: "std/collections",
            label: "ReadonlyArray",
            source: "let value: ReadonlyAr",
            kind: 8,
        },
        // std/async
        Case {
            specifier: "std/async",
            label: "Promise",
            source: "const value = Prom",
            kind: 7,
        },
        Case {
            specifier: "std/async",
            label: "SettleMode",
            source: "const value = Settle",
            kind: 13,
        },
        Case {
            specifier: "std/async",
            label: "AbortController",
            source: "const value = AbortContr",
            kind: 7,
        },
        Case {
            specifier: "std/async",
            label: "AbortSignal",
            source: "const value = AbortSig",
            kind: 7,
        },
        Case {
            specifier: "std/async",
            label: "Timer",
            source: "const value = Tim",
            kind: 7,
        },
        // std/math
        Case {
            specifier: "std/math",
            label: "absolute",
            source: "const value = absolut",
            kind: 3,
        },
        Case {
            specifier: "std/math",
            label: "getPi",
            source: "const value = getP",
            kind: 3,
        },
        Case {
            specifier: "std/math",
            label: "squareRoot",
            source: "const value = squareR",
            kind: 3,
        },
        // std/time
        Case {
            specifier: "std/time",
            label: "Date",
            source: "const value = Da",
            kind: 7,
        },
        Case {
            specifier: "std/time",
            label: "Month",
            source: "const value = Mon",
            kind: 13,
        },
        Case {
            specifier: "std/time",
            label: "Weekday",
            source: "const value = Week",
            kind: 13,
        },
        // std/encoding
        Case {
            specifier: "std/encoding",
            label: "Json",
            source: "const value = Json",
            kind: 9,
        },
        Case {
            specifier: "std/encoding",
            label: "JsonValue",
            source: "const value = JsonV",
            kind: 13,
        },
        Case {
            specifier: "std/encoding",
            label: "Base64",
            source: "const value = Base6",
            kind: 9,
        },
        Case {
            specifier: "std/encoding",
            label: "TextEncoding",
            source: "const value = TextEnc",
            kind: 13,
        },
        // std/process
        Case {
            specifier: "std/process",
            label: "Console",
            source: "const value = Cons",
            kind: 9,
        },
        Case {
            specifier: "std/process",
            label: "Process",
            source: "const value = Proc",
            kind: 7,
        },
        // std/ast
        Case {
            specifier: "std/ast",
            label: "useMacroContext",
            source: "const value = useMacro",
            kind: 3,
        },
        Case {
            specifier: "std/ast",
            label: "Identifier",
            source: "let value: Identifi",
            kind: 8,
        },
        Case {
            specifier: "std/ast",
            label: "ClassDeclaration",
            source: "let value: ClassDeclar",
            kind: 8,
        },
    ];

    for case in cases {
        let offset = case.source.len();
        let items = completion_items(case.source, offset);
        let item = find_auto_item(&items, case.label, case.specifier);
        assert!(
            item.pointer("/detail")
                .and_then(Value::as_str)
                .is_some_and(|detail| detail == format!("Auto import from \"{}\"", case.specifier)),
            "unexpected detail for {}: {item:?}",
            case.label
        );
        assert_eq!(
            item["kind"].as_u64(),
            Some(case.kind as u64),
            "unexpected kind for {}: {item:?}",
            case.label
        );
        let edited = apply_completion_item(case.source, item);
        assert!(
            edited.contains(case.label),
            "edited source lost `{}`: {edited}",
            case.label
        );
        assert!(
            edited.contains(&format!("from \"{}\"", case.specifier)),
            "edited source did not import from `{}`: {edited}",
            case.specifier
        );
        assert!(
            edited.contains(&format!("{{ {} }}", case.label))
                || edited.contains(&format!("{{ type {} }}", case.label)),
            "edited source did not import `{}`: {edited}",
            case.label
        );
        if case.label == "Error" {
            assert!(
                item.pointer("/documentation/value")
                    .and_then(Value::as_str)
                    .is_some_and(|docs| docs.contains("recoverable failure")),
                "missing stdlib documentation for Error: {item:?}"
            );
        }
    }
}

#[test]
fn stdlib_prelude_members_are_not_auto_imported() {
    for prefix in ["Int", "Float", "String", "Boolean", "Object", "RegExp"] {
        let source = format!("const value = {prefix}");
        let items = completion_items(&source, source.len());
        assert!(
            !has_auto_item(&items, prefix, "std"),
            "prelude member `{prefix}` must not be auto imported: {items:#?}"
        );
    }
}

#[test]
fn type_only_exports_are_absent_from_value_positions() {
    let source = "const value = Opt";
    let items = completion_items(source, source.len());
    assert!(
        !has_auto_item(&items, "Optional", "std/types"),
        "type-only `Optional` must not complete in value position: {items:#?}"
    );
    let source = "const value = Dispos";
    let items = completion_items(source, source.len());
    assert!(
        !has_auto_item(&items, "Disposable", "std/types"),
        "type-only `Disposable` must not complete in value position: {items:#?}"
    );
}

#[test]
fn type_contexts_cover_generics_heritage_casts_and_unions() {
    struct Case {
        source: &'static str,
        label: &'static str,
        specifier: &'static str,
    }

    let cases = [
        Case {
            source: "let value: Map<String, JsonV",
            label: "JsonValue",
            specifier: "std/encoding",
        },
        Case {
            source: "interface Box extends Dispos",
            label: "Disposable",
            specifier: "std/types",
        },
        Case {
            source: "class Box implements Iterat",
            label: "Iterator",
            specifier: "std/collections",
        },
        Case {
            source: "const value = input as Arra",
            label: "Array",
            specifier: "std/collections",
        },
        Case {
            source: "function load(): Prom",
            label: "Promise",
            specifier: "std/async",
        },
        Case {
            source: "type Alias = String | Week",
            label: "Weekday",
            specifier: "std/time",
        },
        Case {
            source: "type Alias = String & Hash",
            label: "Hashable",
            specifier: "std/types",
        },
        Case {
            source: "export type Alias = Opt",
            label: "Optional",
            specifier: "std/types",
        },
    ];

    for case in cases {
        let items = completion_items(case.source, case.source.len());
        find_auto_item(&items, case.label, case.specifier);
    }

    let source = "const value = new AbortContr";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "AbortController", "std/async");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { AbortController } from \"std/async\"\nconst value = new AbortController"
    );
}

#[test]
fn type_position_imports_type_only_symbols_with_type_keyword() {
    let source = "let value: Opt";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Optional", "std/types");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import type { Optional } from \"std/types\"\nlet value: Optional"
    );
}

#[test]
fn annotation_context_only_offers_annotations_and_macros() {
    let source = "@Plat";
    let items = completion_items(source, source.len());
    let labels = auto_items(&items)
        .into_iter()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert!(labels.contains(&"Platform".to_owned()), "{items:#?}");
    assert!(
        !labels.contains(&"Optional".to_owned()),
        "annotations must not offer types: {items:#?}"
    );
    assert!(
        !labels.contains(&"Error".to_owned()),
        "annotations must not offer values: {items:#?}"
    );

    let item = find_auto_item(&items, "Platform", "std");
    let edited = apply_completion_item(source, item);
    assert_eq!(edited, "import { Platform } from \"std\"\n@Platform");
}

#[test]
fn merges_into_existing_same_source_imports() {
    let source = "import { Console } from \"std/process\"\nconst value = Proc";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Process", "std/process");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { Console, Process } from \"std/process\"\nconst value = Process"
    );

    let source = "import { Array } from \"std/collections\"\nlet value: ReadonlyAr";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "ReadonlyArray", "std/collections");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { Array, type ReadonlyArray } from \"std/collections\"\nlet value: ReadonlyArray"
    );
}

#[test]
fn merging_preserves_single_quote_style() {
    let source = "import { Console } from 'std/process'\nconst value = Proc";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Process", "std/process");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { Console, Process } from 'std/process'\nconst value = Process"
    );
}

#[test]
fn value_import_does_not_merge_into_type_only_import() {
    let source = "import type { Array } from \"std/collections\"\nconst value = Ma";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Map", "std/collections");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import type { Array } from \"std/collections\"\nimport { Map } from \"std/collections\"\nconst value = Map"
    );
}

#[test]
fn type_import_merges_into_type_only_import_without_duplicate_type() {
    let source = "import type { Array } from \"std/collections\"\nlet value: ReadonlyAr";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "ReadonlyArray", "std/collections");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import type { Array, ReadonlyArray } from \"std/collections\"\nlet value: ReadonlyArray"
    );
}

#[test]
fn insertion_happens_after_header_doc_comment() {
    let source = "/** Module docs. */\nconst value = Erro";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Error", "std");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "/** Module docs. */\nimport { Error } from \"std\"\nconst value = Error"
    );
}

#[test]
fn insertion_happens_after_shebang_and_leading_comments() {
    let source = "#!/usr/bin/env tsp\n// leading note\nconst value = Erro";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Error", "std");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "#!/usr/bin/env tsp\n// leading note\nimport { Error } from \"std\"\nconst value = Error"
    );
}

#[test]
fn insertion_happens_after_last_top_level_import() {
    let source = "import { Array } from \"std/collections\"\nimport { Promise } from \"std/async\"\nconst value = Erro";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Error", "std");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { Array } from \"std/collections\"\nimport { Promise } from \"std/async\"\nimport { Error } from \"std\"\nconst value = Error"
    );
}

#[test]
fn prefix_at_zero_uses_one_combined_edit() {
    let source = "Err";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Error", "std");
    assert!(
        item.get("additionalTextEdits").is_none(),
        "prefix at offset zero must not use additionalTextEdits: {item:?}"
    );
    let edited = apply_completion_item(source, item);
    assert_eq!(edited, "import { Error } from \"std\"\nError");
}

#[test]
fn insertion_at_prefix_start_after_header_uses_one_combined_edit() {
    let source = "/** Module docs. */\nErr";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "Error", "std");
    assert!(
        item.get("additionalTextEdits").is_none(),
        "insertion at prefix start must not use additionalTextEdits: {item:?}"
    );
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "/** Module docs. */\nimport { Error } from \"std\"\nError"
    );
}

#[test]
fn case_insensitive_prefix_matches_and_keeps_exact_prefix_first() {
    let source = "const value = squarer";
    let items = completion_items(source, source.len());
    let item = find_auto_item(&items, "squareRoot", "std/math");
    let edited = apply_completion_item(source, item);
    assert_eq!(
        edited,
        "import { squareRoot } from \"std/math\"\nconst value = squareRoot"
    );

    let source = "const value = err";
    let items = completion_items(source, source.len());
    let labels = auto_items(&items)
        .into_iter()
        .filter_map(|item| item["label"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert!(labels.contains(&"Error".to_owned()), "{items:#?}");
}

#[test]
fn already_bound_and_imported_names_are_skipped() {
    let source = "import { Map } from \"std/collections\"\nconst value = Ma";
    let items = completion_items(source, source.len());
    assert!(
        !has_auto_item(&items, "Map", "std/collections"),
        "imported `Map` must not be offered again: {items:#?}"
    );

    let source = "const Console = 1\nconst value = Cons";
    let items = completion_items(source, source.len());
    assert!(
        !has_auto_item(&items, "Console", "std/process"),
        "bound `Console` must not be offered again: {items:#?}"
    );

    let source = "const Error = 1\nconst value = Erro";
    let items = completion_items(source, source.len());
    assert!(
        !has_auto_item(&items, "Error", "std"),
        "bound `Error` must not be offered again: {items:#?}"
    );
}

#[test]
fn local_binding_sorts_before_auto_import_items() {
    let source = "const Error = 1\nconst value = Erro";
    let items = completion_items(source, source.len());
    let local = items
        .iter()
        .position(|item| {
            item["label"] == "Error"
                && item.get("detail") != Some(&json!("Auto import from \"std\""))
        })
        .unwrap_or_else(|| panic!("missing local completion: {items:#?}"));
    let auto = auto_items(&items);
    let auto_positions = auto
        .iter()
        .filter_map(|item| {
            items
                .iter()
                .position(|candidate| std::ptr::eq(candidate, *item))
        })
        .collect::<Vec<_>>();
    assert!(
        auto_positions.iter().all(|position| local < *position),
        "local completion should come before auto imports: {items:#?}"
    );
}

#[test]
fn workspace_modules_offer_values_types_and_custom_annotations() {
    let directory = temp_directory("workspace");
    let other_path = directory.join("other.tsp");
    let main_path = directory.join("main.tsp");
    let other = concat!(
        "/** Local helper. */\nexport function LocalFunction(): Int { return 1 }\n",
        "export class LocalClass {}\n",
        "export interface LocalType { value: Int }\n",
        "export type LocalAlias = Int\n",
        "export annotation MyAnnotation {}\n",
        "export macro MyMacro<T>(declaration: T): T { return declaration }\n",
    );
    let other_uri = file_uri(&other_path);
    let main_uri = file_uri(&main_path);
    fs::write(&other_path, other).expect("write other module");

    let value_source = "const value = LocalFunc";
    fs::write(&main_path, value_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, value_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, value_source, value_source.len());
    let item = find_auto_item(&items, "LocalFunction", "./other");
    let edited = apply_completion_item(value_source, item);
    assert_eq!(
        edited,
        "import { LocalFunction } from \"./other\"\nconst value = LocalFunction"
    );
    assert!(
        item.pointer("/documentation/value")
            .and_then(Value::as_str)
            .is_some_and(|docs| docs.contains("Local helper.")),
        "workspace docs missing: {item:?}"
    );

    let class_source = "const value = new LocalCla";
    fs::write(&main_path, class_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, class_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, class_source, class_source.len());
    let item = find_auto_item(&items, "LocalClass", "./other");
    let edited = apply_completion_item(class_source, item);
    assert_eq!(
        edited,
        "import { LocalClass } from \"./other\"\nconst value = new LocalClass"
    );

    let type_source = "let value: LocalTy";
    fs::write(&main_path, type_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, type_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, type_source, type_source.len());
    let item = find_auto_item(&items, "LocalType", "./other");
    let edited = apply_completion_item(type_source, item);
    assert_eq!(
        edited,
        "import type { LocalType } from \"./other\"\nlet value: LocalType"
    );

    let alias_source = "let value: LocalAli";
    fs::write(&main_path, alias_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, alias_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, alias_source, alias_source.len());
    let item = find_auto_item(&items, "LocalAlias", "./other");
    let edited = apply_completion_item(alias_source, item);
    assert_eq!(
        edited,
        "import type { LocalAlias } from \"./other\"\nlet value: LocalAlias"
    );

    let annotation_source = "@MyAnnot";
    fs::write(&main_path, annotation_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, annotation_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(
        &mut server,
        &main_uri,
        annotation_source,
        annotation_source.len(),
    );
    let item = find_auto_item(&items, "MyAnnotation", "./other");
    let edited = apply_completion_item(annotation_source, item);
    assert_eq!(
        edited,
        "import { MyAnnotation } from \"./other\"\n@MyAnnotation"
    );

    let macro_source = "@MyMa";
    fs::write(&main_path, macro_source).expect("write main module");
    let (mut server, _) = open_at(&main_uri, macro_source);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, macro_source, macro_source.len());
    let item = find_auto_item(&items, "MyMacro", "./other");
    let edited = apply_completion_item(macro_source, item);
    assert_eq!(edited, "import { MyMacro } from \"./other\"\n@MyMacro");

    fs::remove_dir_all(&directory).expect("remove workspace temp directory");
}

#[test]
fn stdlib_declaration_files_are_not_offered_as_relative_workspace_imports() {
    let directory = temp_directory("stdlib-filter");
    let stdlib_std = directory.join("stdlib").join("std");
    let packages_stdlib_std = directory.join("packages").join("stdlib").join("std");
    let src = directory.join("src");
    fs::create_dir_all(&stdlib_std).expect("create stdlib/std");
    fs::create_dir_all(&packages_stdlib_std).expect("create packages/stdlib/std");
    fs::create_dir_all(&src).expect("create src");

    let first_path = stdlib_std.join("extra.d.tsp");
    let second_path = packages_stdlib_std.join("extra.d.tsp");
    let main_path = src.join("main.tsp");
    let first =
        "export interface StdlibOnlyType {}\nexport function StdlibOnlyValue(): Int { return 1 }\n";
    let second = "export interface PackagedOnlyType {}\n";
    let main = "let value: StdlibOnly";
    let first_uri = file_uri(&first_path);
    let second_uri = file_uri(&second_path);
    let main_uri = file_uri(&main_path);
    fs::write(&first_path, first).expect("write stdlib decl");
    fs::write(&second_path, second).expect("write packaged stdlib decl");
    fs::write(&main_path, main).expect("write main");

    let (mut server, _) = open_at(&main_uri, main);
    open_existing(&mut server, &first_uri, first);
    open_existing(&mut server, &second_uri, second);
    let items = completion_items_at(&mut server, &main_uri, main, main.len());
    assert!(
        auto_items(&items).is_empty(),
        "stdlib declaration files must not produce relative imports: {items:#?}"
    );

    let main_value = "const value = StdlibOnlyVal";
    fs::write(&main_path, main_value).expect("write main");
    let (mut server, _) = open_at(&main_uri, main_value);
    open_existing(&mut server, &first_uri, first);
    let items = completion_items_at(&mut server, &main_uri, main_value, main_value.len());
    assert!(
        auto_items(&items).is_empty(),
        "stdlib declaration files must not produce relative imports: {items:#?}"
    );

    fs::remove_dir_all(&directory).expect("remove filter temp directory");
}

#[test]
fn duplicate_symbol_from_workspace_and_stdlib_is_not_swallowed() {
    let directory = temp_directory("duplicate");
    let other_path = directory.join("other.tsp");
    let main_path = directory.join("main.tsp");
    let other = "export class Array {}\n";
    let main = "const value = Arra";
    let other_uri = file_uri(&other_path);
    let main_uri = file_uri(&main_path);
    fs::write(&other_path, other).expect("write other");
    fs::write(&main_path, main).expect("write main");

    let (mut server, _) = open_at(&main_uri, main);
    open_existing(&mut server, &other_uri, other);
    let items = completion_items_at(&mut server, &main_uri, main, main.len());
    let std_item = find_auto_item(&items, "Array", "std/collections");
    let workspace_item = find_auto_item(&items, "Array", "./other");
    let std_sort = std_item["sortText"].as_str().expect("std sortText");
    let workspace_sort = workspace_item["sortText"]
        .as_str()
        .expect("workspace sortText");
    assert!(
        std_sort < workspace_sort,
        "stdlib auto import should sort before workspace import: {std_sort} vs {workspace_sort}"
    );

    fs::remove_dir_all(&directory).expect("remove duplicate temp directory");
}

#[test]
fn quick_fix_matches_completion_for_values_types_and_annotations() {
    // Value position.
    let source = "const value = Console\n";
    let (mut server, notifications) = open_at(URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["message"] == "cannot find name `Console`")
        .unwrap_or_else(|| panic!("missing value diagnostic: {diagnostics:#?}"));
    let actions = code_actions_for_diagnostic(&mut server, URI, diagnostic);
    let action = actions
        .iter()
        .find(|action| action["title"] == "Import `Console` from `std/process`")
        .unwrap_or_else(|| panic!("missing value quick fix: {actions:#?}"));
    let completion_items = completion_items_at(
        &mut server,
        URI,
        source,
        source.find("Console").unwrap() + "Console".len(),
    );
    let completion_item = find_auto_item(&completion_items, "Console", "std/process");
    assert_eq!(
        apply_code_action(source, action),
        apply_completion_item(source, completion_item)
    );
    assert_eq!(
        apply_code_action(source, action),
        "import { Console } from \"std/process\"\nconst value = Console\n"
    );

    // Type position.
    let source = "type Alias = Optional<Int>\n";
    let (mut server, notifications) = open_at(URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["message"] == "cannot find type name `Optional`")
        .unwrap_or_else(|| panic!("missing type diagnostic: {diagnostics:#?}"));
    let actions = code_actions_for_diagnostic(&mut server, URI, diagnostic);
    let action = actions
        .iter()
        .find(|action| action["title"] == "Import `Optional` from `std/types`")
        .unwrap_or_else(|| panic!("missing type quick fix: {actions:#?}"));
    assert_eq!(
        apply_code_action(source, action),
        "import type { Optional } from \"std/types\"\ntype Alias = Optional<Int>\n"
    );

    // Annotation position.
    let source = "@Retention(AnnotationRetention.RUNTIME)\nexport function f() {}\n";
    let (mut server, notifications) = open_at(URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["message"] == "unknown annotation or macro `@Retention`")
        .unwrap_or_else(|| panic!("missing annotation diagnostic: {diagnostics:#?}"));
    let actions = code_actions_for_diagnostic(&mut server, URI, diagnostic);
    let action = actions
        .iter()
        .find(|action| action["title"] == "Import `Retention` from `std`")
        .unwrap_or_else(|| panic!("missing annotation quick fix: {actions:#?}"));
    assert_eq!(
        apply_code_action(source, action),
        "import { Retention } from \"std\"\n@Retention(AnnotationRetention.RUNTIME)\nexport function f() {}\n"
    );
}

#[test]
fn quick_fix_merges_existing_import_like_completion() {
    let source = "import { Console } from \"std/process\"\nconst value = Process\n";
    let (mut server, notifications) = open_at(URI, source);
    let diagnostics = notifications
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .flat_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["message"] == "cannot find name `Process`")
        .unwrap_or_else(|| panic!("missing diagnostic: {diagnostics:#?}"));
    let actions = code_actions_for_diagnostic(&mut server, URI, diagnostic);
    let action = actions
        .iter()
        .find(|action| action["title"] == "Import `Process` from `std/process`")
        .unwrap_or_else(|| panic!("missing quick fix: {actions:#?}"));
    assert_eq!(
        apply_code_action(source, action),
        "import { Console, Process } from \"std/process\"\nconst value = Process\n"
    );
}

#[test]
fn quick_fix_works_for_workspace_modules() {
    let directory = temp_directory("workspace-quick-fix");
    let other_path = directory.join("other.tsp");
    let main_path = directory.join("main.tsp");
    let other = "export function LocalFunction(): Int { return 1 }\n";
    let main = "const value = LocalFunction\n";
    let other_uri = file_uri(&other_path);
    let main_uri = file_uri(&main_path);
    fs::write(&other_path, other).expect("write other");
    fs::write(&main_path, main).expect("write main");

    let (mut server, _) = open_at(&main_uri, main);
    open_existing(&mut server, &other_uri, other);
    let diagnostics = diagnostics_for(&mut server, &main_uri, main);
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["message"] == "cannot find name `LocalFunction`")
        .unwrap_or_else(|| panic!("missing diagnostic: {diagnostics:#?}"));
    let actions = code_actions_for_diagnostic(&mut server, &main_uri, diagnostic);
    let action = actions
        .iter()
        .find(|action| action["title"] == "Import `LocalFunction` from `./other`")
        .unwrap_or_else(|| panic!("missing workspace quick fix: {actions:#?}"));
    assert_eq!(
        apply_code_action(main, action),
        "import { LocalFunction } from \"./other\"\nconst value = LocalFunction\n"
    );

    fs::remove_dir_all(&directory).expect("remove workspace quick fix directory");
}
