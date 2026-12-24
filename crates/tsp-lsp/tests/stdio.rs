use serde_json::{json, Value};
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tsp_lsp::protocol::{read_message, write_message};

const URI: &str = "file:///stdio-test.tsp";

fn temporary_directory(label: &str) -> PathBuf {
    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_nanos();
    let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("{label}-{}-{nanos}-{sequence}", std::process::id()));
    fs::create_dir_all(&path).expect("create temporary directory");
    path
}

fn file_uri(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

#[test]
fn serves_diagnostics_and_queries_over_stdio() {
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": URI,
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = ;"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": URI,
                    "version": 2
                },
                "contentChanges": [
                    {
                        "range": {
                            "start": {"line": 0, "character": 14},
                            "end": {"line": 0, "character": 15}
                        },
                        "text": "1;\nconst copy = value;\n"
                    }
                ]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 1, "character": 14}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);

    let initialize = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(1)))
        .expect("initialize response");
    assert_eq!(
        initialize.pointer("/result/capabilities/textDocumentSync/change"),
        Some(&json!(2))
    );
    assert_eq!(
        initialize.pointer("/result/serverInfo/name"),
        Some(&json!("tsp-lsp"))
    );

    let diagnostics = output
        .iter()
        .filter(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .collect::<Vec<_>>();
    assert_eq!(diagnostics.len(), 2);
    assert!(!diagnostics[0]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("first diagnostics array")
        .is_empty());
    assert_eq!(
        diagnostics[0].pointer("/params/diagnostics/0/data/phase"),
        Some(&json!("parse"))
    );
    assert!(diagnostics[1]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("second diagnostics array")
        .is_empty());

    let hover = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("hover response");
    assert!(hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("value")));

    let shutdown = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(3)))
        .expect("shutdown response");
    assert_eq!(shutdown.get("result"), Some(&Value::Null));
}

#[test]
fn rejects_malformed_did_change_and_keeps_serving() {
    let source = "const value = 1;\n";
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI, "version": 2},
                "contentChanges": [
                    {"text": "const value = 2;\n"},
                    {
                        "range": {
                            "start": {"line": 99, "character": 0},
                            "end": {"line": 99, "character": 0}
                        },
                        "text": ""
                    }
                ]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 0, "character": 7}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI, "version": 3},
                "contentChanges": [
                    {
                        "range": {
                            "start": {"line": 0, "character": 16},
                            "end": {"line": 0, "character": 15}
                        },
                        "text": ""
                    }
                ]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let log_messages = output
        .iter()
        .filter(|message| message.get("method") == Some(&json!("window/logMessage")))
        .collect::<Vec<_>>();
    assert_eq!(log_messages.len(), 2);

    let hover = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("hover response after malformed changes");
    assert!(hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("value")));

    let shutdown = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(3)))
        .expect("shutdown response");
    assert_eq!(shutdown.get("result"), Some(&Value::Null));
}

#[test]
fn rejects_invalid_did_change_shapes_atomically() {
    let source = "const value = \"😀\";\n";
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI},
                "contentChanges": [{"text": "const value = 2;\n"}]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI, "version": 2},
                "contentChanges": [{"text": 12}]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI, "version": 2},
                "contentChanges": [{
                    "range": null,
                    "text": "const value = 2;\n"
                }]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": URI, "version": 2},
                "contentChanges": [{
                    "range": {
                        "start": {"line": 0, "character": 16},
                        "end": {"line": 0, "character": 18}
                    },
                    "text": "ok"
                }]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 0, "character": 7}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let log_messages = output
        .iter()
        .filter(|message| message.get("method") == Some(&json!("window/logMessage")))
        .collect::<Vec<_>>();
    assert_eq!(log_messages.len(), 4);
    assert!(log_messages.iter().all(|message| {
        message
            .pointer("/params/message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains("didChange"))
    }));

    let hover = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("hover response after invalid didChange shapes");
    assert!(hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("value")));

    let shutdown = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(3)))
        .expect("shutdown response");
    assert_eq!(shutdown.get("result"), Some(&Value::Null));
}

#[test]
fn serves_signature_help_for_unfinished_calls() {
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": URI,
                    "version": 1,
                    "languageId": "tsp",
                    "text": "function greet(name: String, times?: Int): void {}\ngreet("
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/signatureHelp",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 1, "character": 6}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let initialize = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(1)))
        .expect("initialize response");
    assert_eq!(
        initialize.pointer("/result/capabilities/signatureHelpProvider/triggerCharacters"),
        Some(&json!(["(", ","]))
    );

    let signature = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("signature help response");
    assert_eq!(
        signature.pointer("/result/activeParameter"),
        Some(&json!(0))
    );
    assert!(signature
        .pointer("/result/signatures/0/label")
        .and_then(Value::as_str)
        .is_some_and(|label| label.contains("greet(name: String")));
}

#[test]
fn serves_parameter_name_inlay_hints_over_stdio() {
    let source = concat!(
        "function greet(name: String, times?: Int): void {}\n",
        "greet(\"Ada\", 2)\n",
    );
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": {"uri": URI},
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 2, "character": 0}
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let hints = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .and_then(|message| message.get("result"))
        .and_then(Value::as_array)
        .expect("inlay hints");
    assert_eq!(
        hints
            .iter()
            .filter_map(|hint| hint.get("label").and_then(Value::as_str))
            .collect::<Vec<_>>(),
        ["name:", "times:"]
    );
    assert_eq!(hints[0].pointer("/position/line"), Some(&json!(1)));
    assert_eq!(hints[0].pointer("/position/character"), Some(&json!(6)));
    assert_eq!(hints[1].pointer("/position/character"), Some(&json!(13)));
    assert!(hints.iter().all(|hint| hint.get("kind") == Some(&json!(2))
        && hint.get("paddingRight") == Some(&json!(true))));
}

#[test]
fn serves_std_completions_and_relative_module_definitions_without_document_links() {
    let source = concat!(
        "import {  } from \"std\";\n",
        "import * as Collections from \"std/collections\";\n",
        "import { Value } from \"./types\";\n",
        "Collections.Array",
    );
    let (definition_line, definition_character) = position_for(source, "\"std/collections\"", 0);
    let collections_literal = "\"std/collections\"";
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "capabilities": {
                    "textDocument": {
                        "definition": {
                            "linkSupport": true
                        }
                    }
                }
            }
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 0, "character": 8}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": 3, "character": "Collections.".len()}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": definition_line,
                    "character": definition_character + 5
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/documentLink",
            "params": {
                "textDocument": {"uri": URI}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let initialize = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(1)))
        .expect("initialize response");
    assert!(
        initialize
            .pointer("/result/capabilities/documentLinkProvider")
            .is_none(),
        "initialize must not advertise document links: {initialize:?}"
    );

    let import_completion = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(2)))
        .expect("std import completion");
    assert!(import_completion
        .pointer("/result/items")
        .and_then(Value::as_array)
        .is_some_and(|items| items
            .iter()
            .any(|item| item.get("label") == Some(&json!("Int")))));

    let namespace_completion = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(3)))
        .expect("std namespace completion");
    assert!(namespace_completion
        .pointer("/result/items")
        .and_then(Value::as_array)
        .is_some_and(|items| items
            .iter()
            .any(|item| item.get("label") == Some(&json!("Array")))));

    let definition = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(4)))
        .expect("std module definition");
    assert_eq!(
        definition.pointer("/result/0/originSelectionRange"),
        Some(&json!({
            "start": {
                "line": definition_line,
                "character": definition_character
            },
            "end": {
                "line": definition_line,
                "character": definition_character + collections_literal.len()
            }
        })),
        "{definition:?}"
    );
    assert!(
        definition
            .pointer("/result/0/targetUri")
            .and_then(Value::as_str)
            .is_some_and(|target| target.ends_with("std/collections.d.tsp")),
        "{definition:?}"
    );

    let links = output
        .iter()
        .find(|message| message.get("id") == Some(&json!(5)))
        .expect("document links");
    assert_eq!(links["result"], json!([]), "{links:?}");
}

#[test]
fn serves_named_imported_namespace_hover_definition_and_completion() {
    let directory = temporary_directory("tsp-lsp-named-namespace");
    let dependency_path = directory.join("dep.tsp");
    let main_path = directory.join("main.tsp");
    let dependency_text = concat!(
        "export namespace Models {\n",
        "  export function make(): User {\n",
        "    return new User();\n",
        "  }\n",
        "  export interface User {\n",
        "    name: String;\n",
        "  }\n",
        "  function hidden(): void {}\n",
        "}\n",
    );
    let main_text = concat!(
        "import { Models } from \"./dep\";\n",
        "const user = Models.make();\n",
        "type Name = Models.User;\n",
    );
    fs::write(&dependency_path, dependency_text).expect("write dependency");
    fs::write(&main_path, main_text).expect("write main");
    let dependency_uri = file_uri(&dependency_path);
    let main_uri = file_uri(&main_path);
    let incomplete_text = format!("{main_text}Models.");
    let (make_line, make_character) = position_for(main_text, "make", 0);
    let (completion_line, completion_character) = after_text(&incomplete_text, "Models.", 2);

    let output = run_session(vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": main_text
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": make_line, "character": make_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": make_line, "character": make_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": main_uri, "version": 2},
                "contentChanges": [{"text": incomplete_text}]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": main_uri},
                "position": {"line": completion_line, "character": completion_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ]);

    assert!(hover_text(response_with_id(&output, 2)).contains("function `make`"));
    let definition = response_with_id(&output, 3);
    assert_eq!(
        definition.pointer("/result/uri").and_then(Value::as_str),
        Some(dependency_uri.as_str())
    );
    let expected_line = dependency_text[..dependency_text.find("make").unwrap()]
        .matches('\n')
        .count();
    assert_eq!(
        definition.pointer("/result/range/start/line"),
        Some(&json!(expected_line))
    );
    let labels = completion_labels(response_with_id(&output, 4));
    for expected in ["make", "User"] {
        assert!(
            labels.contains(&expected),
            "missing `{expected}` in namespace completion: {labels:?}"
        );
    }
    assert!(!labels.contains(&"hidden"));

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn serves_type_definitions_for_value_declarations_and_annotations() {
    let source = concat!(
        "interface Named { name: String; }\n",
        "class Model { value: Int = 1; }\n",
        "enum Mode { On = 0, Off }\n",
        "type Alias = Int;\n",
        "class Holder {\n",
        "  field: Model = new Model();\n",
        "  method(value: Named, alias: Alias, mode: Mode): void {\n",
        "    const copy = value;\n",
        "  }\n",
        "}\n",
        "const item: Model = new Model();\n",
        "const plain = 1;\n",
    );
    let (item_line, item_character) = position_for(source, "item", 0);
    let (field_line, field_character) = position_for(source, "field", 0);
    let (value_line, value_character) = position_for(source, "value", 1);
    let (alias_line, alias_character) = position_for(source, "Alias", 1);
    let (mode_line, mode_character) = position_for(source, "Mode", 1);
    let (plain_line, plain_character) = position_for(source, "plain", 0);
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": item_line, "character": item_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": field_line, "character": field_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": value_line, "character": value_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": alias_line, "character": alias_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": mode_line, "character": mode_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/typeDefinition",
            "params": {
                "textDocument": {"uri": URI},
                "position": {"line": plain_line, "character": plain_character}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    assert_eq!(
        response_with_id(&output, 1).pointer("/result/capabilities/typeDefinitionProvider"),
        Some(&json!(true))
    );
    assert_eq!(
        response_with_id(&output, 2).pointer("/result/range/start"),
        Some(&json!({"line": 1, "character": 6}))
    );
    assert_eq!(
        response_with_id(&output, 3).pointer("/result/range/start"),
        Some(&json!({"line": 1, "character": 6}))
    );
    assert_eq!(
        response_with_id(&output, 4).pointer("/result/range/start"),
        Some(&json!({"line": 0, "character": 10}))
    );
    assert_eq!(
        response_with_id(&output, 5).pointer("/result/range/start"),
        Some(&json!({"line": 3, "character": 5}))
    );
    assert_eq!(
        response_with_id(&output, 6).pointer("/result/range/start"),
        Some(&json!({"line": 2, "character": 5}))
    );
    assert_eq!(
        response_with_id(&output, 7).get("result"),
        Some(&Value::Null)
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn serves_type_aware_bindings_and_std_signature_help() {
    let source = concat!(
        "import type {  } from \"std/async\";\n",
        "import {  } from \"std/async\";\n",
        "import { Promise } from \"std/async\";\n",
        "import { IteratorResult } from \"std/collections\";\n",
        "interface Named {\n",
        "  name: String;\n",
        "}\n",
        "interface Aged {\n",
        "  age: Int;\n",
        "}\n",
        "interface Payload {\n",
        "  label: String;\n",
        "}\n",
        "interface User {\n",
        "  name: String;\n",
        "}\n",
        "interface Resource {\n",
        "  label: String;\n",
        "  dispose(): void;\n",
        "}\n",
        "@Transparent\n",
        "interface Both<A, B> extends A, B {}\n",
        "enum Result<T, E> {\n",
        "  Ok(value: T),\n",
        "  Err(error: E),\n",
        "}\n",
        "function inspectTypes(both: Named & Aged, generic: Both<Named, Aged>): String {\n",
        "  both.__both\n",
        "  generic.__generic\n",
        "  return both.name\n",
        "}\n",
        "const result: Result<Payload, String> = Result.Ok(new Payload())\n",
        "match (result) {\n",
        "  Result.Ok(value) => {\n",
        "    value.__payload\n",
        "    const label = value.label\n",
        "  }\n",
        "  Result.Err(error) => {\n",
        "    const message = error\n",
        "  }\n",
        "}\n",
        "const numeric: Result<Int, String> = Result.Ok(1)\n",
        "match (numeric) {\n",
        "  Result.Ok(numberValue) => {\n",
        "    const amount = numberValue\n",
        "  }\n",
        "  Result.Err(error) => {}\n",
        "}\n",
        "const users: Array<User> = []\n",
        "for (const user of users) {\n",
        "  user.__user\n",
        "  const name = user.name\n",
        "}\n",
        "async function run(pending: Array<Promise<User>>, pendingUser: Promise<User>): Promise<void> {\n",
        "  for await (const user of pending) {\n",
        "    user.__forAwait\n",
        "    const name = user.name\n",
        "  }\n",
        "  const resolved = await pendingUser\n",
        "  resolved.__await\n",
        "  const name = resolved.name\n",
        "  await using resource = new Resource()\n",
        "  resource.__resource\n",
        "  const label = resource.label\n",
        "}\n",
        "Promise.__static\n",
        "const resolvedPromise = Promise.resolve(1)\n",
        "const yielded = IteratorResult.Yield(1)\n",
    );
    let mut next_id = 2;
    let mut messages = vec![json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    })];
    messages.push(json!({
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

    let both_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__both", 0),
    );
    let generic_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__generic", 0),
    );
    let definition = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/definition",
        after_text(source, "both.", 1),
    );
    let rename = next_id;
    next_id += 1;
    let (rename_line, rename_character) = after_text(source, "both.", 1);
    messages.push(json!({
        "jsonrpc": "2.0",
        "id": rename,
        "method": "textDocument/rename",
        "params": {
            "textDocument": {"uri": URI},
            "position": {"line": rename_line, "character": rename_character},
            "newName": "fullName"
        }
    }));
    let payload_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__payload", 0),
    );
    let payload_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "value.label", 0),
    );
    let numeric_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "numberValue", 0),
    );
    let user_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__user", 0),
    );
    let user_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "user.name", 0),
    );
    let for_await_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__forAwait", 0),
    );
    let for_await_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "user.name", 1),
    );
    let await_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "resolved.name", 0),
    );
    let resource_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__resource", 0),
    );
    let resource_hover = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/hover",
        position_for(source, "resource.label", 0),
    );
    let document_symbols = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/documentSymbol",
        (0, 0),
    );
    let type_import_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        after_text(source, "import type {", 0),
    );
    let value_import_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        after_text(source, "import {", 0),
    );
    let static_completion = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/completion",
        position_for(source, "__static", 0),
    );
    let promise_signature = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/signatureHelp",
        after_text(source, "Promise.resolve(", 0),
    );
    let yield_signature = push_request(
        &mut messages,
        &mut next_id,
        "textDocument/signatureHelp",
        after_text(source, "IteratorResult.Yield(", 0),
    );
    messages.push(json!({
        "jsonrpc": "2.0",
        "id": next_id,
        "method": "shutdown"
    }));
    messages.push(json!({
        "jsonrpc": "2.0",
        "method": "exit"
    }));

    let output = run_session(messages);
    for id in [both_completion, generic_completion] {
        let labels = completion_labels(response_with_id(&output, id));
        for expected in ["name", "age"] {
            assert!(
                labels.contains(&expected),
                "missing `{expected}` in completion response {id}: {labels:?}"
            );
        }
    }

    let expected_name = position_for(source, "name: String", 0);
    assert_eq!(
        response_with_id(&output, definition).pointer("/result/range/start"),
        Some(&json!({"line": expected_name.0, "character": expected_name.1}))
    );
    let rename_edits = response_with_id(&output, rename)
        .pointer("/result/changes")
        .and_then(|changes| changes.get(URI))
        .and_then(Value::as_array)
        .expect("rename edits");
    assert_eq!(rename_edits.len(), 2);
    let expected_usage = after_text(source, "both.", 1);
    for expected in [expected_name, expected_usage] {
        assert!(rename_edits.iter().any(|edit| {
            edit.pointer("/range/start")
                == Some(&json!({
                    "line": expected.0,
                    "character": expected.1
                }))
        }));
    }
    assert!(rename_edits
        .iter()
        .all(|edit| edit.get("newText") == Some(&json!("fullName"))));

    let payload_labels = completion_labels(response_with_id(&output, payload_completion));
    assert!(payload_labels.contains(&"label"));
    assert!(hover_text(response_with_id(&output, payload_hover)).contains("Payload"));
    assert!(hover_text(response_with_id(&output, numeric_hover)).contains("Int"));

    let user_labels = completion_labels(response_with_id(&output, user_completion));
    assert!(user_labels.contains(&"name"));
    assert!(hover_text(response_with_id(&output, user_hover)).contains("User"));
    let for_await_labels = completion_labels(response_with_id(&output, for_await_completion));
    assert!(for_await_labels.contains(&"name"));
    assert!(hover_text(response_with_id(&output, for_await_hover)).contains("User"));
    assert!(hover_text(response_with_id(&output, await_hover)).contains("User"));

    let resource_labels = completion_labels(response_with_id(&output, resource_completion));
    assert!(resource_labels.contains(&"label"));
    assert!(resource_labels.contains(&"dispose"));
    let resource_hover = hover_text(response_with_id(&output, resource_hover));
    assert!(resource_hover.contains("await using"));
    assert!(resource_hover.contains("Resource"));

    let symbols = response_with_id(&output, document_symbols)
        .pointer("/result")
        .and_then(Value::as_array)
        .expect("document symbols");
    let resource_symbol = symbols
        .iter()
        .find(|symbol| symbol.get("name") == Some(&json!("run")))
        .and_then(|symbol| symbol.get("children"))
        .and_then(Value::as_array)
        .and_then(|children| {
            children
                .iter()
                .find(|symbol| symbol.get("name") == Some(&json!("resource")))
        })
        .expect("await using document symbol");
    assert!(resource_symbol
        .get("detail")
        .and_then(Value::as_str)
        .is_some_and(|detail| detail.contains("await using")));

    let type_import_labels = completion_labels(response_with_id(&output, type_import_completion));
    assert!(type_import_labels.contains(&"Promise"));
    assert!(type_import_labels.contains(&"SettleMode"));
    assert!(type_import_labels.contains(&"Timer"));
    assert!(!type_import_labels.contains(&"setTimeout"));
    let value_import_labels = completion_labels(response_with_id(&output, value_import_completion));
    assert!(value_import_labels.contains(&"Promise"));
    assert!(value_import_labels.contains(&"Timer"));
    assert!(!value_import_labels.contains(&"setTimeout"));
    assert!(!value_import_labels.contains(&"clearTimeout"));

    let static_labels = completion_labels(response_with_id(&output, static_completion));
    for expected in ["resolve", "reject", "all"] {
        assert!(static_labels.contains(&expected));
    }
    assert!(response_with_id(&output, promise_signature)
        .pointer("/result/signatures/0/label")
        .and_then(Value::as_str)
        .is_some_and(|label| label.starts_with("Promise.resolve")));
    assert_eq!(
        response_with_id(&output, yield_signature)
            .pointer("/result/signatures/0/label")
            .and_then(Value::as_str),
        Some("IteratorResult.Yield(value: T)")
    );
}

#[test]
fn publishes_project_diagnostics_for_open_modules_and_clears_them_on_close() {
    let directory = temporary_directory("tsp-lsp-project-diagnostics");
    let models_path = directory.join("models.tsp");
    let main_path = directory.join("main.tsp");
    let models_text = "export const answer = 42;\n";
    let main_text = "import { missing } from \"./models\";\nconst value = missing;\n";
    fs::write(&models_path, models_text).expect("write models");
    fs::write(&main_path, main_text).expect("write main");
    let models_uri = file_uri(&models_path);
    let main_uri = file_uri(&main_path);

    let output = run_session(vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": models_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": models_text
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": main_text
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": {
                "textDocument": {
                    "uri": main_uri
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ]);

    let main_diagnostics = output
        .iter()
        .filter(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(main_uri))
        })
        .collect::<Vec<_>>();
    let project = main_diagnostics
        .iter()
        .find_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .and_then(|diagnostics| {
                    diagnostics.iter().find(|diagnostic| {
                        diagnostic.get("code") == Some(&json!("module-export-missing"))
                    })
                })
        })
        .expect("missing export diagnostic for the open importing module");
    assert_eq!(
        project.get("data").and_then(|data| data.get("phase")),
        Some(&json!("project"))
    );
    assert_eq!(project.pointer("/range/start/line"), Some(&json!(0)));

    let closed = main_diagnostics
        .last()
        .expect("diagnostics for the closed document");
    assert_eq!(
        closed.pointer("/params/diagnostics"),
        Some(&json!([])),
        "closed documents must not retain project diagnostics"
    );

    let models_missing = output.iter().any(|message| {
        message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
            && message.pointer("/params/uri") == Some(&json!(models_uri))
            && message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .is_some_and(|diagnostics| !diagnostics.is_empty())
    });
    assert!(
        !models_missing,
        "project diagnostics must stay on the importing document"
    );

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn loads_unopened_disk_dependencies_for_project_diagnostics() {
    let directory = temporary_directory("tsp-lsp-project-dependency");
    let models_path = directory.join("models.tsp");
    let main_path = directory.join("main.tsp");
    fs::write(&models_path, "export const answer = 42;\n").expect("write models");
    let main_text = "import { missing } from \"./models\";\nconst value = missing;\n";
    fs::write(&main_path, main_text).expect("write main");
    let main_uri = file_uri(&main_path);

    let output = run_session(vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": main_text
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ]);

    let diagnostic = output
        .iter()
        .find_map(|message| {
            message
                .pointer("/params/diagnostics")
                .and_then(Value::as_array)
                .and_then(|diagnostics| {
                    diagnostics.iter().find(|diagnostic| {
                        diagnostic.get("code") == Some(&json!("module-export-missing"))
                    })
                })
        })
        .expect("project diagnostics must load unopened dependencies from disk");
    assert_eq!(diagnostic.pointer("/data/phase"), Some(&json!("project")));

    let _ = fs::remove_dir_all(directory);
}

fn computed_import_session(dep_text: &str) -> (Value, Option<Value>) {
    let directory = temporary_directory("tsp-lsp-computed-import");
    let main_uri = file_uri(&directory.join("main.tsp"));
    let dep_uri = file_uri(&directory.join("dep.tsp"));
    let text = "import { path } from \"./paths\"\nconst loaded = await import(path)";
    fs::write(directory.join("main.tsp"), text).unwrap();
    fs::write(directory.join("paths.tsp"), "export const path = \"./dep\"").unwrap();
    fs::write(directory.join("dep.tsp"), dep_text).unwrap();
    fs::write(directory.join("unrelated.tsp"), "const =").unwrap();

    let output = run_session(vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":null,"capabilities":{}}}),
        json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{
            "textDocument":{"uri":main_uri,"languageId":"tsp","version":1,"text":text}
        }}),
        json!({"jsonrpc":"2.0","id":2,"method":"shutdown"}),
        json!({"jsonrpc":"2.0","method":"exit"}),
    ]);
    fs::remove_dir_all(&directory).unwrap();
    let diagnostics = |uri: &str| {
        output
            .iter()
            .find(|message| {
                message["method"] == "textDocument/publishDiagnostics"
                    && message["params"]["uri"] == uri
            })
            .map(|message| message["params"]["diagnostics"].clone())
    };
    assert!(diagnostics(&file_uri(&directory.join("unrelated.tsp"))).is_none());
    (
        diagnostics(&main_uri).expect("main diagnostics"),
        diagnostics(&dep_uri),
    )
}

#[test]
fn computed_import_loads_valid_unopened_target() {
    let (main, dep) = computed_import_session("export const value = 1");
    assert_eq!(main, json!([]));
    assert!(dep.is_none());
}

#[test]
fn computed_import_reports_unopened_target_parse_error() {
    let (main, dep) = computed_import_session("export const =");
    let dep = dep.expect("diagnostics on the unopened target");
    assert!(
        dep.as_array()
            .unwrap()
            .iter()
            .any(|d| d["data"]["phase"] == "parse"),
        "{dep}"
    );
    assert_eq!(main, json!([]));
}

fn completion_labels(response: &Value) -> Vec<&str> {
    response
        .pointer("/result/items")
        .and_then(Value::as_array)
        .expect("completion items")
        .iter()
        .filter_map(|item| item.get("label").and_then(Value::as_str))
        .collect()
}

fn push_request(
    messages: &mut Vec<Value>,
    next_id: &mut u64,
    method: &str,
    position: (usize, usize),
) -> u64 {
    let id = *next_id;
    *next_id += 1;
    messages.push(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": {
            "textDocument": {"uri": URI},
            "position": {"line": position.0, "character": position.1}
        }
    }));
    id
}

fn hover_text(response: &Value) -> &str {
    response
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

#[test]
fn serves_semantic_tokens_with_utf16_offsets_and_a_stable_legend() {
    let source = "const emoji = \"😀\"; const value = emoji;\n";
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": URI}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let initialize = response_with_id(&output, 1);
    assert_eq!(
        initialize.pointer("/result/capabilities/semanticTokensProvider/full"),
        Some(&json!(true))
    );
    assert_eq!(
        initialize.pointer("/result/capabilities/semanticTokensProvider/range"),
        Some(&json!(true))
    );
    assert_eq!(
        initialize.pointer("/result/capabilities/semanticTokensProvider/legend/tokenTypes"),
        Some(&json!([
            "namespace",
            "class",
            "interface",
            "enum",
            "type",
            "typeParameter",
            "function",
            "method",
            "variable",
            "parameter",
            "property",
            "enumMember",
            "decorator",
            "keyword",
            "annotation",
            "macro"
        ]))
    );
    assert_eq!(
        initialize.pointer("/result/capabilities/semanticTokensProvider/legend/tokenModifiers"),
        Some(&json!([]))
    );

    let tokens = decode_semantic_tokens(response_with_id(&output, 2));
    assert_eq!(tokens, vec![(0, 6, 5, 8), (0, 26, 5, 8), (0, 34, 5, 8),]);
    assert_non_overlapping(&tokens);
}

#[test]
fn serves_semantic_token_types_at_declaration_positions() {
    let source = concat!(
        "annotation Marker { constructor() {} }\n",
        "@Marker\n",
        "class Decorated {\n",
        "  decorated: Int;\n",
        "}\n",
        "\n",
        "namespace Geometry {\n",
        "  interface Shape {\n",
        "    size: Int;\n",
        "    draw(value: Int): void;\n",
        "  }\n",
        "  class Circle<T> implements Shape {\n",
        "    radius: T;\n",
        "    constructor(radius: T) {\n",
        "      this.radius = radius;\n",
        "    }\n",
        "    draw(value: T): void {\n",
        "      const scaled = value;\n",
        "    }\n",
        "  }\n",
        "  enum Color {\n",
        "    Red = 0,\n",
        "    Blue,\n",
        "  }\n",
        "  interface Pair<T> { first: T; second: T }\n",
        "  function paint(shape: Circle<Int>): void {}\n",
        "}\n",
    );
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": URI}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    let tokens = decode_semantic_tokens(response_with_id(&output, 2));
    let assert_token = |line: usize, needle: &str, token_type: usize| {
        let character = source
            .lines()
            .nth(line)
            .expect("source line")
            .find(needle)
            .expect("token text");
        let length = needle.encode_utf16().count();
        assert!(
            tokens.contains(&(line, character, length, token_type)),
            "missing ({line}, {character}, {length}, {token_type}) for {needle}"
        );
    };

    assert_token(1, "Marker", 14);
    assert_token(2, "Decorated", 1);
    assert_token(3, "decorated", 10);
    assert_token(6, "Geometry", 0);
    assert_token(7, "Shape", 2);
    assert_token(8, "size", 10);
    assert_token(9, "draw", 7);
    assert_token(9, "value", 9);
    assert_token(11, "Circle", 1);
    assert_token(11, "T", 5);
    assert_token(12, "radius", 10);
    assert_token(13, "radius", 9);
    assert_token(16, "draw", 7);
    assert_token(16, "value", 9);
    assert_token(17, "scaled", 8);
    assert_token(20, "Color", 3);
    assert_token(21, "Red", 11);
    assert_token(22, "Blue", 11);
    assert_token(24, "Pair", 2);
    assert_token(24, "T", 5);
    assert_token(24, "first", 10);
    assert_token(24, "second", 10);
    assert_token(25, "paint", 6);
    assert_token(25, "shape", 9);
    assert_token(25, "Circle", 1);
    assert_non_overlapping(&tokens);
}

#[test]
fn colors_imported_declarations_and_their_uses_in_full_and_range_requests() {
    let models = "export interface Shape {}\nexport class Circle {}\nexport type Label = String\nexport enum Color { Red = 0, Blue }\nexport function paint(): void {}";
    let source = concat!(
        "import { Shape as Form, Circle, Label, Color, paint } from \"./models\"\n",
        "import * as Models from \"./models\"\n",
        "function draw(value: Form, name: Label, shade: Color): Circle { paint(); return new Models.Circle() }\n",
        "function shadow(paint: Int): Int { return paint }\n",
    );
    let open = |uri: &str, text: &str| {
        json!({
            "jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"text":text,"languageId":"tsp","version":1}}
        })
    };
    let doc = json!({"uri":URI});
    let output = run_session(vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        open("file:///models.tsp", models),
        open(URI, source),
        json!({"jsonrpc":"2.0","id":2,"method":"textDocument/semanticTokens/full","params":{"textDocument":doc}}),
        json!({"jsonrpc":"2.0","id":3,"method":"textDocument/semanticTokens/range","params":{"textDocument":doc,"range":{"start":{"line":2,"character":0},"end":{"line":3,"character":0}}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"shutdown"}),
        json!({"jsonrpc":"2.0","method":"exit"}),
    ]);
    let full = decode_semantic_tokens(response_with_id(&output, 2));
    assert_non_overlapping(&full);
    for (name, kind, count) in [
        ("Shape", 2, 1),
        ("Form", 2, 2),
        ("Circle", 1, 3),
        ("Label", 4, 2),
        ("Color", 3, 2),
        ("paint", 6, 2),
    ] {
        for occurrence in 0..count {
            let (line, character) = position_for(source, name, occurrence);
            assert!(
                full.contains(&(line, character, name.len(), kind)),
                "missing {name} at {line}:{character}, {full:?}"
            );
        }
    }
    for occurrence in [2, 3] {
        let (line, character) = position_for(source, "paint", occurrence);
        assert!(full.contains(&(line, character, 5, 9)));
    }
    let range = decode_semantic_tokens(response_with_id(&output, 3));
    assert_eq!(
        range,
        full.into_iter()
            .filter(|token| token.0 == 2)
            .collect::<Vec<_>>()
    );
}

#[test]
fn returns_empty_semantic_tokens_for_missing_and_unparseable_documents() {
    let messages = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": URI,
                    "version": 1,
                    "languageId": "tsp",
                    "text": "const value = 1;\n"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": URI}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {
                    "uri": URI,
                    "version": 2
                },
                "contentChanges": [
                    {"text": "const value = \"\n"}
                ]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": URI}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/semanticTokens/full",
            "params": {
                "textDocument": {"uri": "file:///missing.tsp"}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "shutdown"
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        }),
    ];

    let output = run_session(messages);
    assert!(!decode_semantic_tokens(response_with_id(&output, 2)).is_empty());
    assert_eq!(
        response_with_id(&output, 3).pointer("/result/data"),
        Some(&json!([]))
    );
    assert_eq!(
        response_with_id(&output, 4).pointer("/result/data"),
        Some(&json!([]))
    );
}

fn response_with_id(output: &[Value], id: u64) -> &Value {
    output
        .iter()
        .find(|message| message.get("id") == Some(&json!(id)))
        .expect("response with id")
}

fn position_for(source: &str, needle: &str, occurrence: usize) -> (usize, usize) {
    let mut search_from = 0;
    let mut offset = 0;
    for index in 0..=occurrence {
        let relative = source[search_from..]
            .find(needle)
            .expect("needle occurrence");
        offset = search_from + relative;
        if index < occurrence {
            search_from = offset + needle.len();
        }
    }
    let prefix = &source[..offset];
    let line = prefix.matches('\n').count();
    let character = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count();
    (line, character)
}

fn after_text(source: &str, needle: &str, occurrence: usize) -> (usize, usize) {
    let (line, character) = position_for(source, needle, occurrence);
    (line, character + needle.encode_utf16().count())
}

fn decode_semantic_tokens(response: &Value) -> Vec<(usize, usize, usize, usize)> {
    let data = response
        .pointer("/result/data")
        .and_then(Value::as_array)
        .expect("semantic token data");
    assert_eq!(data.len() % 5, 0);

    let mut line = 0usize;
    let mut character = 0usize;
    let mut tokens = Vec::new();
    for index in (0..data.len()).step_by(5) {
        let Some(token) = data.get(index..index + 5) else {
            break;
        };
        let delta_line = token[0].as_u64().expect("delta line") as usize;
        let delta_character = token[1].as_u64().expect("delta character") as usize;
        let length = token[2].as_u64().expect("token length") as usize;
        let token_type = token[3].as_u64().expect("token type") as usize;
        let modifiers = token[4].as_u64().expect("token modifiers");
        assert_eq!(modifiers, 0);

        line += delta_line;
        character = if delta_line == 0 {
            character + delta_character
        } else {
            delta_character
        };
        tokens.push((line, character, length, token_type));
    }
    tokens
}

fn assert_non_overlapping(tokens: &[(usize, usize, usize, usize)]) {
    for pair in tokens.windows(2) {
        let (line, character, length, _) = pair[0];
        let (next_line, next_character, _, _) = pair[1];
        if line == next_line {
            assert!(character + length <= next_character);
        } else {
            assert!(line < next_line);
        }
    }
}

fn run_session(messages: Vec<Value>) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tsp-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tsp-lsp");

    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    let stdout_reader = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut output = Vec::new();
        loop {
            match read_message(&mut reader) {
                Ok(Some(message)) => output.push(message),
                Ok(None) => break,
                Err(error) => panic!("invalid LSP output: {error}"),
            }
        }
        output
    });
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut stderr = stderr;
        stderr.read_to_end(&mut bytes).expect("read stderr");
        String::from_utf8_lossy(&bytes).into_owned()
    });

    {
        let mut stdin = child.stdin.take().expect("stdin");
        for message in messages {
            write_message(&mut stdin, &message).expect("write LSP message");
        }
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for tsp-lsp") {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().expect("kill timed-out tsp-lsp");
            child.wait().expect("reap timed-out tsp-lsp");
            panic!("tsp-lsp did not exit within 10 seconds");
        }
        thread::sleep(Duration::from_millis(20));
    };

    let output = stdout_reader.join().expect("stdout reader");
    let stderr = stderr_reader.join().expect("stderr reader");
    assert!(status.success(), "tsp-lsp failed: {stderr}");
    output
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("repository root")
        .to_path_buf()
}

fn line_of(source: &str, needle: &str) -> usize {
    let offset = source.find(needle).expect("needle in source");
    source[..offset].matches('\n').count()
}

#[test]
fn serves_namespace_factory_hover_and_definitions_over_stdio() {
    let source = concat!(
        "import { Identifier, Diagnostic, CallExpression } from \"std/ast\"\n",
        "const id: Identifier = Identifier.create(\"test\")\n",
        "const diagnostic: Diagnostic = Diagnostic.create(\"msg\")\n",
        "const expression: CallExpression = CallExpression.create(id)\n",
    );
    let ast_source =
        fs::read_to_string(repo_root().join("stdlib/std/ast.d.tsp")).expect("read real ast.d.tsp");
    let uri = "file:///namespace-factory.tsp";
    let mut messages = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        json!({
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
        }),
    ];
    for (id, owner) in [
        (2u64, "Identifier"),
        (3, "Diagnostic"),
        (4, "CallExpression"),
    ] {
        let (line, character) = position_for(source, &format!("{owner}.create"), 0);
        let character = character + owner.len() + 1;
        messages.push(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
        messages.push(json!({
            "jsonrpc": "2.0",
            "id": id + 10,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character}
            }
        }));
    }
    messages.extend([
        json!({"jsonrpc": "2.0", "id": 99, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ]);
    let output = run_session(messages);

    let identifier_hover = hover_text(response_with_id(&output, 2));
    assert!(
        identifier_hover.contains("Identifier.create(name: String, unique?: Boolean): Identifier"),
        "{identifier_hover}"
    );
    assert!(
        identifier_hover.contains("Creates an identifier node."),
        "{identifier_hover}"
    );
    assert_eq!(
        identifier_hover
            .matches("Creates an identifier node.")
            .count(),
        1,
        "{identifier_hover}"
    );
    assert!(
        !identifier_hover.contains("Diagnostic.create"),
        "{identifier_hover}"
    );

    let diagnostic_hover = hover_text(response_with_id(&output, 3));
    assert!(diagnostic_hover.contains("Diagnostic.create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic"), "{diagnostic_hover}");
    assert!(
        diagnostic_hover.contains("Creates a diagnostic value."),
        "{diagnostic_hover}"
    );
    assert_eq!(
        diagnostic_hover
            .matches("Creates a diagnostic value.")
            .count(),
        1,
        "{diagnostic_hover}"
    );
    assert!(
        !diagnostic_hover.contains("Identifier.create"),
        "{diagnostic_hover}"
    );

    let call_hover = hover_text(response_with_id(&output, 4));
    assert!(call_hover.contains("CallExpression.create(callee: Expression, arguments?: Expression[], typeArguments?: TypeNode[]): CallExpression"), "{call_hover}");
    assert!(
        call_hover.contains("Creates a call expression node."),
        "{call_hover}"
    );
    assert_eq!(
        call_hover
            .matches("Creates a call expression node.")
            .count(),
        1,
        "{call_hover}"
    );
    assert!(!call_hover.contains("Diagnostic.create"), "{call_hover}");

    for (id, signature, owner) in [
        (
            12u64,
            "export function create(name: String, unique?: Boolean): Identifier",
            "Identifier",
        ),
        (
            13,
            "export function create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic",
            "Diagnostic",
        ),
        (
            14,
            "export function create(callee: Expression, arguments?: Expression[], typeArguments?: TypeNode[]): CallExpression",
            "CallExpression",
        ),
    ] {
        let definition = response_with_id(&output, id);
        let definition_uri = definition
            .pointer("/result/uri")
            .and_then(Value::as_str)
            .expect("definition uri");
        assert!(definition_uri.ends_with("ast.d.tsp"), "{owner}: {definition_uri}");
        assert_eq!(
            definition.pointer("/result/range/start/line"),
            Some(&json!(line_of(&ast_source, signature))),
            "{owner}: {definition}"
        );
    }
}

#[test]
fn serves_ast_macro_hover_and_navigation_over_stdio() {
    let root = repo_root();
    let test_source = format!(
        "{}\nimport {{ useMacroContext }} from \"std/ast\"\nimport type {{ FunctionDeclaration, Node }} from \"std/ast\"\n",
        fs::read_to_string(root.join("crates/tsp-core/examples/test.tsp"))
            .expect("read examples/test.tsp")
    );
    let ast_source =
        fs::read_to_string(root.join("stdlib/std/ast.d.tsp")).expect("read real ast.d.tsp");
    let test_uri = "file:///ast-macro-example.tsp";
    let mut messages = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": test_uri,
                    "version": 1,
                    "languageId": "tsp",
                    "text": test_source
                }
            }
        }),
    ];
    let mut next_id = 2u64;
    let mut requests = Vec::new();
    for (needle, occurrence) in [
        ("Node", 0usize),
        ("FunctionDeclaration", 0),
        ("useMacroContext", 0),
    ] {
        let (line, character) = position_for(&test_source, needle, occurrence);
        messages.push(json!({
            "jsonrpc": "2.0",
            "id": next_id,
            "method": "textDocument/definition",
            "params": {
                "textDocument": {"uri": test_uri},
                "position": {"line": line, "character": character}
            }
        }));
        requests.push((
            next_id,
            needle,
            line_of(
                &ast_source,
                match needle {
                    "Node" => "export interface Node",
                    "FunctionDeclaration" => "export interface FunctionDeclaration",
                    _ => "export function useMacroContext",
                },
            ),
        ));
        next_id += 1;
    }

    let macro_source = concat!(
        "import type { FunctionDeclaration, ReadonlyIdentifier, ReadonlyNode } from \"std/ast\"\n",
        "export async macro Deferred(node: FunctionDeclaration): Promise<FunctionDeclaration> {\n",
        "  return node\n",
        "}\n",
        "type Copy = ReadonlyIdentifier\n",
        "const node: ReadonlyNode | undefined = undefined\n",
    );
    let macro_uri = "file:///async-macro.tsp";
    messages.push(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": macro_uri,
                "version": 1,
                "languageId": "tsp",
                "text": macro_source
            }
        }
    }));
    let (macro_line, macro_character) = position_for(macro_source, "Deferred", 0);
    messages.push(json!({
        "jsonrpc": "2.0",
        "id": next_id,
        "method": "textDocument/hover",
        "params": {
            "textDocument": {"uri": macro_uri},
            "position": {"line": macro_line, "character": macro_character}
        }
    }));
    let macro_hover_id = next_id;
    next_id += 1;
    let (readonly_line, readonly_character) = position_for(macro_source, "ReadonlyIdentifier", 1);
    messages.push(json!({
        "jsonrpc": "2.0",
        "id": next_id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": {"uri": macro_uri},
            "position": {"line": readonly_line, "character": readonly_character}
        }
    }));
    let readonly_definition_id = next_id;
    next_id += 1;
    messages.extend([
        json!({"jsonrpc": "2.0", "id": next_id, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ]);

    let output = run_session(messages);
    for (id, needle, expected_line) in requests {
        let definition = response_with_id(&output, id);
        let uri = definition
            .pointer("/result/uri")
            .and_then(Value::as_str)
            .expect("ast definition uri");
        assert!(uri.ends_with("ast.d.tsp"), "{needle}: {definition}");
        assert_eq!(
            definition.pointer("/result/range/start/line"),
            Some(&json!(expected_line)),
            "{needle}: {definition}"
        );
    }
    let macro_hover = hover_text(response_with_id(&output, macro_hover_id));
    assert!(macro_hover.contains("macro `Deferred`"), "{macro_hover}");
    assert!(
        macro_hover.contains("async macro Deferred"),
        "{macro_hover}"
    );
    let readonly_definition = response_with_id(&output, readonly_definition_id);
    assert!(readonly_definition
        .pointer("/result/uri")
        .and_then(Value::as_str)
        .is_some_and(|uri| uri.ends_with("ast.d.tsp")));
    assert_eq!(
        readonly_definition.pointer("/result/range/start/line"),
        Some(&json!(line_of(
            &ast_source,
            "export interface ReadonlyIdentifier"
        )))
    );
}

#[test]
fn macro_console_info_and_stdlib_do_not_corrupt_stdio() {
    let source = concat!(
        "import { Console } from \"std/process\"\n",
        "import { absolute } from \"std/math\"\n",
        "import { Base64, TextEncoding } from \"std/encoding\"\n",
        "import type { ClassDeclaration } from \"std/ast\"\n",
        "\n",
        "macro Check(node: ClassDeclaration): ClassDeclaration {\n",
        "  Console.info((1.233).toFixed())\n",
        "  const distance = absolute(-42)\n",
        "  const encoded = Base64.encode(TextEncoding.encode(\"hi\"))\n",
        "  return quote {\n",
        "    class Generated {\n",
        "      distance: Int = 0\n",
        "      encoded: String = \"\"\n",
        "      describe(g: Generated): String {\n",
        "        return g.encoded\n",
        "      }\n",
        "    }\n",
        "  }\n",
        "}\n",
        "\n",
        "@Check\n",
        "class Subject {}\n",
    );
    let completion_offset = position_for(source, "g.encoded", 0);
    let completion_position = (completion_offset.0, completion_offset.1 + "g.".len());
    let hover_position = completion_position;
    let messages = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/completion",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": completion_position.0,
                    "character": completion_position.1
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": hover_position.0,
                    "character": hover_position.1
                }
            }
        }),
        json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ];
    let output = run_session(messages);
    for message in &output {
        assert_eq!(
            message.get("jsonrpc"),
            Some(&json!("2.0")),
            "stdout must stay a pure JSON-RPC stream: {message}"
        );
    }

    let diagnostics = output
        .iter()
        .filter(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .find(|message| message.pointer("/params/uri") == Some(&json!(URI)))
        .expect("diagnostics notification for the opened document");
    let error_count = diagnostics
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("diagnostics array")
        .iter()
        .filter(|diagnostic| diagnostic.get("severity") == Some(&json!(1)))
        .count();
    assert_eq!(error_count, 0, "{diagnostics}");

    let labels = completion_labels(response_with_id(&output, 2));
    for expected in ["distance", "encoded", "describe"] {
        assert!(
            labels.contains(&expected),
            "missing generated member `{expected}` in {labels:?}"
        );
    }

    let hover = hover_text(response_with_id(&output, 3));
    assert!(hover.contains("field `encoded`"), "{hover}");

    assert_eq!(
        response_with_id(&output, 4).get("result"),
        Some(&Value::Null)
    );
}

#[test]
fn macro_reported_diagnostics_and_std_member_hovers_reach_stdio() {
    let source = concat!(
        "import type { FunctionDeclaration } from \"std/ast\"\n",
        "import { Diagnostic, DiagnosticSeverity, useMacroContext } from \"std/ast\"\n",
        "\n",
        "macro ReportWarning(target: FunctionDeclaration): void {\n",
        "  const context = useMacroContext()\n",
        "  context.report(\n",
        "    Diagnostic.create(\"warn\")\n",
        "      .setSeverity(DiagnosticSeverity.Warning)\n",
        "      .setCode(\"W1\"),\n",
        "  )\n",
        "}\n",
        "\n",
        "macro ReportInfo(target: FunctionDeclaration): void {\n",
        "  const context = useMacroContext()\n",
        "  context.report(Diagnostic.create(\"info\", DiagnosticSeverity.Info).setCode(\"I1\"))\n",
        "}\n",
        "\n",
        "macro ReportError(target: FunctionDeclaration): void {\n",
        "  const context = useMacroContext()\n",
        "  context.report(Diagnostic.create(\"error\", DiagnosticSeverity.Error).setCode(\"E1\"))\n",
        "}\n",
        "\n",
        "@ReportWarning\n",
        "function WarningSubject() {}\n",
        "\n",
        "@ReportInfo\n",
        "function InfoSubject() {}\n",
        "\n",
        "@ReportError\n",
        "function ErrorSubject() {}\n",
    );
    let report_position = position_for(source, "context.report", 0);
    let create_position = position_for(source, "Diagnostic.create", 0);
    let severity_position = position_for(source, ".setSeverity", 0);
    let messages = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        json!({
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
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": report_position.0,
                    "character": report_position.1 + "context.".len()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": create_position.0,
                    "character": create_position.1 + "Diagnostic.".len()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/hover",
            "params": {
                "textDocument": {"uri": URI},
                "position": {
                    "line": severity_position.0,
                    "character": severity_position.1 + 1
                }
            }
        }),
        json!({"jsonrpc": "2.0", "id": 5, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ];
    let output = run_session(messages);
    for message in &output {
        assert_eq!(
            message.get("jsonrpc"),
            Some(&json!("2.0")),
            "stdout must stay a pure JSON-RPC stream: {message}"
        );
    }

    let diagnostics = output
        .iter()
        .find(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(URI))
        })
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .expect("diagnostics notification for the opened document");
    for (code, expected_severity) in [("W1", 2), ("I1", 3), ("E1", 1)] {
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.get("code") == Some(&json!(code)))
            .unwrap_or_else(|| panic!("missing diagnostic `{code}`: {diagnostics:?}"));
        assert_eq!(
            diagnostic.get("severity"),
            Some(&json!(expected_severity)),
            "diagnostic `{code}`: {diagnostic}"
        );
    }

    for (id, signature, documentation) in [
        (
            2,
            "report(diagnostic: Diagnostic): void",
            "Reports a diagnostic through the compiler diagnostics channel.",
        ),
        (
            3,
            "function Diagnostic.create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic",
            "Creates a diagnostic value.",
        ),
        (
            4,
            "setSeverity(severity: DiagnosticSeverity): this",
            "Replaces the diagnostic severity.",
        ),
    ] {
        let hover = hover_text(response_with_id(&output, id));
        assert!(
            hover.contains(&format!("```tsp\n{signature}\n```")),
            "hover {id} should use a tsp code fence: {hover}"
        );
        assert!(
            hover.contains(documentation),
            "hover {id} should include JSDoc: {hover}"
        );
        assert!(
            !hover.contains("Return type:"),
            "hover {id} should not use the legacy return-type format: {hover}"
        );
    }
    assert_eq!(
        response_with_id(&output, 5).get("result"),
        Some(&Value::Null)
    );
}

struct LspProcess {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
}

impl LspProcess {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tsp-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn tsp-lsp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        Self {
            child,
            stdin,
            reader: BufReader::new(stdout),
        }
    }

    fn send(&mut self, message: &Value) {
        write_message(&mut self.stdin, message).expect("write LSP message");
        let _ = std::io::Write::flush(&mut self.stdin);
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn wait_for_id(&mut self, id: u64) -> Value {
        loop {
            match read_message(&mut self.reader).expect("read LSP message") {
                Some(message) if message.get("id") == Some(&json!(id)) => return message,
                Some(_) => {}
                None => panic!("tsp-lsp exited before response {id}"),
            }
        }
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> (Value, Duration) {
        let started = Instant::now();
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        let response = self.wait_for_id(id);
        (response, started.elapsed())
    }

    fn shutdown(mut self) {
        let (_, _) = self.request(9999, "shutdown", json!(null));
        self.notify("exit", json!(null));
        drop(self.stdin);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if self.child.try_wait().expect("wait tsp-lsp").is_some() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn performance_regression_on_test_example_and_real_ast_stdlib() {
    let root = repo_root();
    let test_path = root.join("crates/tsp-core/examples/test.tsp");
    let ast_path = root.join("stdlib/std/ast.d.tsp");
    let test_source = format!(
        "{}\nimport {{ Identifier }} from \"std/ast\"\nimport type {{ Node }} from \"std/ast\"\nconst identifier = Identifier.create(\"test\")\n",
        fs::read_to_string(&test_path).expect("read examples/test.tsp")
    );
    let ast_source = fs::read_to_string(&ast_path).expect("read real ast.d.tsp");
    let test_uri = file_uri(&test_path);
    let ast_uri = file_uri(&ast_path);

    let mut session = LspProcess::start();
    let (initialize, initialize_elapsed) =
        session.request(1, "initialize", json!({"capabilities": {}}));
    assert!(initialize.pointer("/result/capabilities").is_some());
    assert!(
        initialize_elapsed < Duration::from_millis(1500),
        "initialize took {initialize_elapsed:?}"
    );
    session.notify("initialized", json!({}));

    session.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": test_uri,
                "version": 1,
                "languageId": "tsp",
                "text": test_source
            }
        }),
    );
    let (node_line, node_character) = position_for(&test_source, "Node", 0);
    let (node_definition, node_definition_elapsed) = session.request(
        2,
        "textDocument/definition",
        json!({
            "textDocument": {"uri": test_uri},
            "position": {"line": node_line, "character": node_character}
        }),
    );
    assert!(node_definition
        .pointer("/result/uri")
        .and_then(Value::as_str)
        .is_some_and(|uri| uri.ends_with("ast.d.tsp")));
    assert!(
        node_definition_elapsed < Duration::from_millis(2000),
        "didOpen(test.tsp) + definition(Node) took {node_definition_elapsed:?}"
    );

    let ast_last_line = ast_source.matches('\n').count();
    session.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": ast_uri,
                "version": 1,
                "languageId": "tsp",
                "text": ast_source
            }
        }),
    );
    let (create_line, create_character) =
        position_for(&ast_source, "export function create(name: String", 0);
    let create_character = create_character + "export function ".len();
    let (ast_hover, ast_hover_elapsed) = session.request(
        3,
        "textDocument/hover",
        json!({
            "textDocument": {"uri": ast_uri},
            "position": {"line": create_line, "character": create_character}
        }),
    );
    assert!(ast_hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("create")));
    assert!(
        ast_hover_elapsed < Duration::from_millis(3000),
        "didOpen(ast.d.tsp) + hover took {ast_hover_elapsed:?}"
    );

    let (tokens, tokens_elapsed) = session.request(
        4,
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": ast_uri}}),
    );
    assert!(tokens
        .pointer("/result/data")
        .and_then(Value::as_array)
        .is_some_and(|data| !data.is_empty()));
    assert!(
        tokens_elapsed < Duration::from_millis(1000),
        "semanticTokens/full(ast.d.tsp) took {tokens_elapsed:?}"
    );

    let (highlight, highlight_elapsed) = session.request(
        5,
        "textDocument/documentHighlight",
        json!({
            "textDocument": {"uri": ast_uri},
            "position": {"line": create_line, "character": create_character}
        }),
    );
    assert!(highlight.pointer("/result").is_some());
    assert!(
        highlight_elapsed < Duration::from_millis(500),
        "documentHighlight(ast.d.tsp) took {highlight_elapsed:?}"
    );

    let (references, references_elapsed) = session.request(
        6,
        "textDocument/references",
        json!({
            "textDocument": {"uri": ast_uri},
            "position": {"line": create_line, "character": create_character},
            "context": {"includeDeclaration": true}
        }),
    );
    assert!(references.pointer("/result").is_some());
    assert!(
        references_elapsed < Duration::from_millis(500),
        "references(ast.d.tsp) took {references_elapsed:?}"
    );

    let (hints, hints_elapsed) = session.request(
        7,
        "textDocument/inlayHint",
        json!({
            "textDocument": {"uri": ast_uri},
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": ast_last_line, "character": 0}
            }
        }),
    );
    assert!(hints.pointer("/result").is_some());
    assert!(
        hints_elapsed < Duration::from_millis(500),
        "inlayHint(ast.d.tsp) took {hints_elapsed:?}"
    );

    let updated_test = format!("{test_source}\n// updated\n");
    session.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": test_uri, "version": 2},
            "contentChanges": [{"text": updated_test}]
        }),
    );
    let (create_line, create_character) = position_for(&test_source, "Identifier.create", 0);
    let create_character = create_character + "Identifier.".len();
    let (changed_hover, changed_hover_elapsed) = session.request(
        8,
        "textDocument/hover",
        json!({
            "textDocument": {"uri": test_uri},
            "position": {"line": create_line, "character": create_character}
        }),
    );
    assert!(changed_hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|value| value.contains("Identifier.create")));
    assert!(
        changed_hover_elapsed < Duration::from_millis(1000),
        "didChange(test.tsp) + hover took {changed_hover_elapsed:?}"
    );

    session.shutdown();
}

#[test]
fn keyword_hover_follows_initialize_locale_over_stdio() {
    fn keyword_hovers(locale: Option<&str>) -> Vec<(String, String)> {
        let source = concat!(
            "declare global { interface Box { readonly value: Int } }\n",
            "type Alias = Int\n",
            "async function load() {}\n",
            "class Holder { static count: Int = 0 }\n",
            "export default function foo() {}\n",
        );
        let keywords = ["default", "declare", "readonly", "type", "async", "static"];
        let mut session = LspProcess::start();
        let mut params = json!({});
        if let Some(locale) = locale {
            params["locale"] = json!(locale);
        }
        session.send(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": params
        }));
        let _ = session.wait_for_id(1);
        session.notify("initialized", json!({}));
        session.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": URI,
                    "version": 1,
                    "languageId": "tsp",
                    "text": source
                }
            }),
        );
        let mut hovers = Vec::new();
        for (index, keyword) in keywords.iter().enumerate() {
            let (line, character) = position_for(source, keyword, 0);
            let (response, _) = session.request(
                10 + index as u64,
                "textDocument/hover",
                json!({
                    "textDocument": {"uri": URI},
                    "position": {"line": line, "character": character}
                }),
            );
            hovers.push(((*keyword).to_owned(), hover_text(&response).to_owned()));
        }
        session.shutdown();
        hovers
    }

    let expected_chinese = [
        ("default", "默认导出"),
        ("declare", "声明上下文"),
        ("readonly", "只读"),
        ("type", "类型别名"),
        ("async", "异步函数"),
        ("static", "类本身"),
    ];
    let expected_english = [
        ("default", "default export"),
        ("declare", "declaration context"),
        ("readonly", "readonly"),
        ("type", "type alias"),
        ("async", "async function"),
        ("static", "class itself"),
    ];
    for locale in ["zh-cn", "zh-TW"] {
        let hovers = keyword_hovers(Some(locale));
        for (keyword, needle) in expected_chinese {
            let text = hovers
                .iter()
                .find(|(name, _)| name == keyword)
                .map(|(_, text)| text)
                .expect("keyword hover");
            assert!(
                text.contains(needle),
                "locale `{locale}` keyword `{keyword}` hover: {text}"
            );
        }
    }
    for locale in [Some("en-US"), None] {
        let hovers = keyword_hovers(locale);
        for (keyword, needle) in expected_english {
            let text = hovers
                .iter()
                .find(|(name, _)| name == keyword)
                .map(|(_, text)| text)
                .expect("keyword hover");
            assert!(
                text.contains(needle),
                "locale `{locale:?}` keyword `{keyword}` hover: {text}"
            );
        }
    }
}
