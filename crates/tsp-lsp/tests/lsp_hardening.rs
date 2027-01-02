//! Regression coverage for Wave 1-C LSP protocol hardening and cache fixes.

mod common;

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tsp_lsp::position::{path_to_uri, LineIndex, Position};
use tsp_lsp::protocol::{read_message, write_message};
use tsp_lsp::LspServer;

use common::{initialize, open, position_at, position_in, repo_stdlib};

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

fn did_change(server: &mut LspServer, uri: &str, version: i64, changes: Vec<Value>) -> Vec<Value> {
    notify(
        server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": changes,
        }),
    )
}

fn temp_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("tsp-lsp-{name}-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&path).expect("create temporary directory");
    path
}

#[test]
fn line_index_and_incremental_edits_support_lf_crlf_and_standalone_cr() {
    for separator in ["\n", "\r\n", "\r"] {
        let text = format!("let 名字 = \"😀x\";{separator}let value = 1;");
        let index = LineIndex::new(&text);
        let second_line = text.find("let value").expect("second line") as u32;
        assert_eq!(index.position(&text, second_line), Position::new(1, 0));
        let emoji = text.find('😀').expect("emoji") as u32;
        let emoji_position = index.position(&text, emoji);
        assert_eq!(emoji_position, Position::new(0, 10));
        assert_eq!(index.offset(&text, emoji_position), emoji);
        let x = text.find('x').expect("x") as u32;
        let x_position = index.position(&text, x);
        assert_eq!(index.offset(&text, x_position), x);

        let mut server = LspServer::new();
        initialize(&mut server);
        let uri = format!("tsp://workspace/line-{}.tsp", separator.len());
        open(&mut server, &uri, &text);
        let start = json!({ "line": 0, "character": 10 });
        let end = json!({ "line": 0, "character": 12 });
        did_change(
            &mut server,
            &uri,
            2,
            vec![json!({ "range": { "start": start, "end": end }, "text": "🚀" })],
        );
        assert_eq!(
            server.workspace().text(&uri),
            Some(text.replace("😀x", "🚀x").as_str())
        );
    }
}

#[test]
fn incremental_change_inside_utf16_surrogate_pair_stays_synchronized() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/surrogate-pair.tsp";
    open(&mut server, uri, "😀x");

    let responses = did_change(
        &mut server,
        uri,
        2,
        vec![json!({
            "range": {
                "start": { "line": 0, "character": 1 },
                "end": { "line": 0, "character": 1 },
            },
            "text": "?",
        })],
    );

    assert!(
        responses.iter().any(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
        }),
        "surrogate-pair edit should be applied: {responses:?}"
    );
    assert_eq!(server.workspace().text(uri), Some("😀?x"));
    assert_eq!(server.workspace().version(uri), Some(2));
}

struct FailingWriter;

impl std::io::Write for FailingWriter {
    fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "test writer failure",
        ))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn run_returns_writer_error_without_leaking_reader_cleanup() {
    let mut input = Vec::new();
    write_message(
        &mut input,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "capabilities": {} },
        }),
    )
    .expect("initialize frame");

    let result = LspServer::new().run(Cursor::new(input), FailingWriter);
    let error = result.expect_err("writer failure must be returned");
    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
}

#[test]
fn invalid_incremental_change_desynchronizes_then_full_change_recovers_and_stale_is_ignored() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/recovery.tsp";
    let original = "let value = 1;\n";
    open(&mut server, uri, original);

    let invalid = did_change(
        &mut server,
        uri,
        2,
        vec![json!({
            "range": {
                "start": { "line": 0, "character": 14 },
                "end": { "line": 0, "character": 13 }
            },
            "text": "9"
        })],
    );
    assert!(
        invalid.is_empty(),
        "invalid incremental change must not publish"
    );
    assert_eq!(server.workspace().text(uri), Some(original));
    assert_eq!(server.workspace().version(uri), Some(1));

    // Incremental changes remain blocked while the overlay is desynchronized.
    assert!(did_change(
        &mut server,
        uri,
        3,
        vec![json!({
            "range": {
                "start": { "line": 0, "character": 8 },
                "end": { "line": 0, "character": 9 }
            },
            "text": "2"
        })]
    )
    .is_empty());
    assert_eq!(server.workspace().text(uri), Some(original));

    did_change(
        &mut server,
        uri,
        4,
        vec![json!({ "text": "let value = 7;\n" })],
    );
    assert_eq!(server.workspace().text(uri), Some("let value = 7;\n"));
    assert_eq!(server.workspace().version(uri), Some(4));

    // A stale version must never regress the recovered overlay.
    assert!(did_change(
        &mut server,
        uri,
        3,
        vec![json!({ "text": "let value = 3;\n" })]
    )
    .is_empty());
    assert_eq!(server.workspace().text(uri), Some("let value = 7;\n"));
    assert_eq!(server.workspace().version(uri), Some(4));
}

#[test]
fn empty_content_changes_preserve_sync_for_follow_up_edits_and_requests() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/empty-change.tsp";
    let source = "function foo(): Int { return 1 }\nlet value = foo()\n";
    open(&mut server, uri, source);

    let empty = did_change(&mut server, uri, 2, vec![]);
    assert!(
        empty.iter().any(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
        }),
        "empty didChange remains a valid no-op event: {empty:?}"
    );
    assert_eq!(server.workspace().text(uri), Some(source));
    assert_eq!(server.workspace().version(uri), Some(2));

    let one = source.find('1').expect("return value");
    let updated = "function foo(): Int { return 2 }\nlet value = foo()\n";
    let follow_up = did_change(
        &mut server,
        uri,
        3,
        vec![json!({
            "range": {
                "start": position_at(source, one),
                "end": position_at(source, one + 1),
            },
            "text": "2",
        })],
    );
    assert!(
        follow_up.iter().any(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
        }),
        "incremental edit after empty didChange remains active: {follow_up:?}"
    );
    assert_eq!(server.workspace().text(uri), Some(updated));
    assert_eq!(server.workspace().version(uri), Some(3));

    let hover = request(
        &mut server,
        10,
        "textDocument/hover",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(updated, "let value = foo()", "foo"),
        }),
    );
    assert!(
        hover.get("error").is_none() && !hover["result"].is_null(),
        "hover must continue to work after an empty and incremental change: {hover}"
    );
}

#[test]
fn semantic_tokens_reuse_result_id_after_unrelated_edit() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let a = "tsp://workspace/a.tsp";
    let b = "tsp://workspace/b.tsp";
    open(&mut server, a, "function alpha(): Int { return 1 }\n");
    open(&mut server, b, "function beta(): Int { return 2 }\n");

    let first = request(
        &mut server,
        2,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": a } }),
    );
    let first_id = first["result"]["resultId"]
        .as_str()
        .expect("result id")
        .to_string();
    assert!(!first["result"]["data"]
        .as_array()
        .expect("token data")
        .is_empty());

    did_change(
        &mut server,
        b,
        2,
        vec![json!({ "text": "function beta(): Int { return 99 }\n" })],
    );
    let second = request(
        &mut server,
        3,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": a } }),
    );
    assert_eq!(second["result"]["resultId"], first_id);

    let delta = request(
        &mut server,
        4,
        "textDocument/semanticTokens/full/delta",
        json!({
            "textDocument": { "uri": a },
            "previousResultId": first_id,
        }),
    );
    assert_eq!(delta["result"]["resultId"], second["result"]["resultId"]);
    assert_eq!(delta["result"]["edits"], json!([]));
}

#[test]
fn equivalent_uri_aliases_keep_overlay_until_last_close() {
    let dir = temp_dir("uri-alias");
    let path = dir.join("same file.tsp");
    let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
    let encoded = path_to_uri(&canonical.to_string_lossy(), false);
    let localhost = encoded.replacen("file://", "file://localhost", 1);

    let mut server = LspServer::new();
    initialize(&mut server);
    open(&mut server, &encoded, "let value = 1;\n");
    open(&mut server, &localhost, "let value = 2;\n");
    assert_eq!(server.workspace().text(&encoded), Some("let value = 2;\n"));

    assert_eq!(server.workspace().open_uris(), vec![localhost.clone()]);

    notify(
        &mut server,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": &encoded } }),
    );
    assert_eq!(server.workspace().text(&encoded), None);
    assert_eq!(
        server.workspace().text(&localhost),
        Some("let value = 2;\n")
    );
    assert_eq!(server.workspace().open_uris(), vec![localhost.clone()]);

    did_change(
        &mut server,
        &localhost,
        3,
        vec![json!({ "text": "let value = 3;\n" })],
    );
    assert_eq!(
        server.workspace().text(&localhost),
        Some("let value = 3;\n")
    );

    notify(
        &mut server,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": &localhost } }),
    );
    assert_eq!(server.workspace().text(&localhost), None);
    assert!(server.workspace().open_uris().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn invalid_json_body_returns_parse_error_and_server_continues() {
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "processId": null, "capabilities": {} },
    });
    let shutdown = json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null });
    let exit = json!({ "jsonrpc": "2.0", "method": "exit" });
    let mut input = Vec::new();
    input.extend_from_slice(b"Content-Length: 9\r\n\r\nnot-json!");
    write_message(&mut input, &initialize).expect("initialize frame");
    write_message(&mut input, &shutdown).expect("shutdown frame");
    write_message(&mut input, &exit).expect("exit frame");

    let mut output = Vec::new();
    let clean = LspServer::new()
        .run(Cursor::new(input), &mut output)
        .expect("server run");
    assert!(clean);
    let mut reader = Cursor::new(output);
    let mut responses = Vec::new();
    while let Some(message) = read_message(&mut reader).expect("read response") {
        responses.push(message);
    }
    assert_eq!(responses.len(), 3, "unexpected responses: {responses:?}");
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["id"], 1);
    assert!(responses[1].get("result").is_some(), "{}", responses[1]);
    assert_eq!(responses[2]["id"], 2);
    assert_eq!(responses[2]["result"], Value::Null);
}

#[test]
fn invalid_content_length_returns_json_rpc_parse_error_and_exits() {
    let mut output = Vec::new();
    let result = LspServer::new()
        .run(
            Cursor::new(b"Content-Length: nope\r\n\r\n".to_vec()),
            &mut output,
        )
        .expect("framing error should be reported, not returned as an I/O failure");
    assert!(!result);

    let response = read_message(&mut Cursor::new(output))
        .expect("parse-error response")
        .expect("parse-error frame");
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], Value::Null);
    assert_eq!(response["error"]["code"], -32700);
    assert!(
        response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("invalid Content-Length")),
        "{response}"
    );
}

#[test]
fn missing_content_length_returns_json_rpc_parse_error_and_exits() {
    let mut output = Vec::new();
    let result = LspServer::new()
        .run(
            Cursor::new(
                b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}".to_vec(),
            ),
            &mut output,
        )
        .expect("framing error should be reported, not returned as an I/O failure");
    assert!(!result);

    let response = read_message(&mut Cursor::new(output))
        .expect("parse-error response")
        .expect("parse-error frame");
    assert_eq!(response["id"], Value::Null);
    assert_eq!(response["error"]["code"], -32700);
    assert!(
        response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("missing Content-Length")),
        "{response}"
    );
}

#[test]
fn zero_argument_signature_help_omits_active_parameter() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/zero-arg.tsp";
    let source = "function foo(): Int { return 1 }\nlet value = foo()\n";
    open(&mut server, uri, source);
    let position =
        json!({ "line": 1, "character": source.lines().nth(1).unwrap().len() as u32 - 1 });
    let response = request(
        &mut server,
        2,
        "textDocument/signatureHelp",
        json!({
            "textDocument": { "uri": uri },
            "position": position,
            "context": { "triggerKind": 2, "triggerCharacter": "(" },
        }),
    );
    let result = response["result"].clone();
    assert!(result["signatures"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
    assert!(
        result.get("activeParameter").is_none(),
        "zero-argument signatures omit activeParameter: {result}"
    );
}

#[cfg(unix)]
#[test]
fn active_cancel_request_returns_minus_32800_and_server_stays_alive() {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::thread;

    let dir = temp_dir("cancel");
    for index in 0..2000 {
        let mut source = String::new();
        for line in 0..100 {
            source.push_str(&format!(
                "function symbol_{index}_{line}(): Int {{ return {index} + {line} }}\n"
            ));
        }
        std::fs::write(dir.join(format!("file_{index}.tsp")), source).expect("write fixture");
    }
    let root_uri = path_to_uri(&dir.to_string_lossy(), false);
    let (server_stream, mut client_stream) = UnixStream::pair().expect("unix stream pair");
    let server_read = server_stream.try_clone().expect("clone server read");
    let server_write = server_stream;
    let server_thread = thread::spawn(move || {
        let mut server = LspServer::new();
        server.run(BufReader::new(server_read), server_write)
    });

    write_message(
        &mut client_stream,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "rootUri": root_uri,
                "capabilities": {},
            },
        }),
    )
    .expect("initialize request");
    let mut client_reader = BufReader::new(client_stream.try_clone().expect("clone client read"));
    let initialize_response = read_message(&mut client_reader)
        .expect("initialize response")
        .unwrap();
    assert_eq!(initialize_response["id"], 1);

    write_message(
        &mut client_stream,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "workspace/symbol",
            "params": { "query": "symbol_" },
        }),
    )
    .expect("expensive request");
    write_message(
        &mut client_stream,
        &json!({
            "jsonrpc": "2.0",
            "method": "$/cancelRequest",
            "params": { "id": 2 },
        }),
    )
    .expect("cancel request");

    let response = read_message(&mut client_reader)
        .expect("cancelled response")
        .expect("cancelled response frame");
    assert_eq!(response["id"], 2, "unexpected response: {response}");
    assert_eq!(
        response["error"]["code"], -32800,
        "unexpected response: {response}"
    );

    write_message(
        &mut client_stream,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "tsp://workspace/cancel-diagnostics.tsp",
                    "version": 1,
                    "text": "let value = missing\n",
                },
            },
        }),
    )
    .expect("didOpen after cancellation");
    let diagnostics = read_message(&mut client_reader)
        .expect("diagnostics response")
        .expect("diagnostics frame");
    assert_eq!(diagnostics["method"], "textDocument/publishDiagnostics");
    assert!(
        diagnostics["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["code"] == "E2008")),
        "{diagnostics}"
    );

    write_message(
        &mut client_stream,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": "tsp://workspace/missing.tsp" },
                "position": { "line": 0, "character": 0 },
            },
        }),
    )
    .expect("follow-up request");
    let follow_up = read_message(&mut client_reader)
        .expect("follow-up response")
        .expect("follow-up response frame");
    assert_eq!(follow_up["id"], 3);

    write_message(
        &mut client_stream,
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null }),
    )
    .expect("shutdown request");
    let shutdown = read_message(&mut client_reader)
        .expect("shutdown response")
        .expect("shutdown response frame");
    assert_eq!(shutdown["id"], 4);
    write_message(
        &mut client_stream,
        &json!({ "jsonrpc": "2.0", "method": "exit" }),
    )
    .expect("exit notification");
    drop(client_stream);
    assert!(server_thread
        .join()
        .expect("server thread")
        .expect("server run"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rename_rejects_same_scope_collision_and_cross_file_rebinding() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/rename-collision.tsp";
    let source = "function old(): Int { return 1 }\nfunction existing(): Int { return 2 }\n";
    let diagnostics = open(&mut server, uri, source);
    let blocking: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != 4)
        .collect();
    assert!(
        blocking.is_empty(),
        "rename fixture should have no blocking diagnostics: {blocking:?}"
    );
    let response = request(
        &mut server,
        20,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "function old", "old"),
            "newName": "existing",
        }),
    );
    assert_eq!(response["error"]["code"], -32602, "{response}");
    assert!(response["error"]["message"]
        .as_str()
        .is_some_and(|message| message.contains("same scope")));

    let variable_uri = "tsp://workspace/rename-variable-collision.tsp";
    let variable_source = "let old = 1\nlet existing = 2\nold\n";
    open(&mut server, variable_uri, variable_source);
    let response = request(
        &mut server,
        23,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": variable_uri },
            "position": position_in(variable_source, "let old", "old"),
            "newName": "existing",
        }),
    );
    assert_eq!(response["error"]["code"], -32602, "{response}");

    let dir = temp_dir("rename-import");
    let a_path = dir.join("a.tsp");
    let b_path = dir.join("b.tsp");
    let a_uri = path_to_uri(&a_path.to_string_lossy(), false);
    let b_uri = path_to_uri(&b_path.to_string_lossy(), false);
    let a_source = "export function old(): Int { return 1 }\n";
    let b_source = "import { old } from \"./a.tsp\"\nlet existing = 1\nold()\n";
    std::fs::write(&a_path, a_source).expect("write a");
    std::fs::write(&b_path, b_source).expect("write b");
    open(&mut server, &a_uri, a_source);
    open(&mut server, &b_uri, b_source);
    let response = request(
        &mut server,
        21,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": a_uri },
            "position": position_in(a_source, "function old", "old"),
            "newName": "existing",
        }),
    );
    assert_eq!(response["error"]["code"], -32602, "{response}");

    let aliased = "import { old as local } from \"./a.tsp\"\nlocal()\n";
    std::fs::write(&b_path, aliased).expect("write aliased");
    let b_uri = path_to_uri(&b_path.to_string_lossy(), false);
    open(&mut server, &b_uri, aliased);
    let response = request(
        &mut server,
        22,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": a_uri },
            "position": position_in(a_source, "function old", "old"),
            "newName": "renamed",
        }),
    );
    assert!(response.get("error").is_none(), "{response}");
    assert!(response["result"]["changes"].is_object());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn run_returns_promptly_on_reader_eof_and_after_one_frame() {
    let (done, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut server = LspServer::new();
        let mut output = Vec::new();
        done.send(server.run(Cursor::new(Vec::<u8>::new()), &mut output))
            .expect("send eof result");
    });
    assert!(receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("immediate EOF must return")
        .is_ok());

    let mut input = Vec::new();
    write_message(
        &mut input,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
    )
    .expect("frame");
    let (done, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut server = LspServer::new();
        let mut output = Vec::new();
        done.send(server.run(Cursor::new(input), &mut output))
            .expect("send frame result");
    });
    assert!(receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("EOF after frame must return")
        .is_ok());
}

#[test]
fn exit_with_closed_input_returns_and_reclaims_reader_thread() {
    let mut input = Vec::new();
    write_message(&mut input, &json!({ "jsonrpc": "2.0", "method": "exit" })).expect("exit frame");

    let mut output = Vec::new();
    let result = LspServer::new()
        .run(Cursor::new(input), &mut output)
        .expect("exit should return");
    assert!(!result);
    assert!(output.is_empty(), "exit notification has no response");
}

#[test]
fn uri_aliases_close_in_either_order_and_virtual_remove_cleans_every_mapping() {
    let dir = temp_dir("uri-alias-orders");
    let path = dir.join("same.tsp");
    let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
    let encoded = path_to_uri(&canonical.to_string_lossy(), false);
    let localhost = encoded.replacen("file://", "file://localhost", 1);
    for (first, second) in [(&encoded, &localhost), (&localhost, &encoded)] {
        let mut server = LspServer::new();
        initialize(&mut server);
        open(&mut server, first, "let value = 1;\n");
        open(&mut server, second, "let value = 2;\n");
        notify(
            &mut server,
            "textDocument/didClose",
            json!({ "textDocument": { "uri": first } }),
        );
        assert_eq!(server.workspace().text(second), Some("let value = 2;\n"));
        notify(
            &mut server,
            "textDocument/didClose",
            json!({ "textDocument": { "uri": second } }),
        );
        assert!(server.workspace().open_uris().is_empty());
    }
    let virtual_uri = "tsp://workspace/virtual.tsp";
    let mut server = LspServer::new();
    initialize(&mut server);
    let result = request(
        &mut server,
        30,
        "tsp/setVirtualFile",
        json!({ "uri": virtual_uri, "source": "let value = 1;\n" }),
    );
    assert_eq!(result["result"], true);
    let result = request(
        &mut server,
        31,
        "tsp/removeVirtualFile",
        json!({ "uri": virtual_uri }),
    );
    assert_eq!(result["result"], true);
    assert!(server.workspace().path(virtual_uri).is_none());
    assert!(server.workspace().text(virtual_uri).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn desynchronized_semantic_tokens_and_save_wait_for_full_resync() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/desync.tsp";
    let source = "let value = 1;\n";
    open(&mut server, uri, source);
    did_change(
        &mut server,
        uri,
        2,
        vec![json!({
            "range": {
                "start": { "line": 0, "character": 20 },
                "end": { "line": 0, "character": 19 }
            },
            "text": "x"
        })],
    );
    for (id, method, extra) in [
        (40, "textDocument/semanticTokens/full", json!({})),
        (
            41,
            "textDocument/semanticTokens/full/delta",
            json!({ "previousResultId": "missing" }),
        ),
        (
            42,
            "textDocument/semanticTokens/range",
            json!({
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }
            }),
        ),
    ] {
        let mut params = json!({ "textDocument": { "uri": uri } });
        if let Some(object) = extra.as_object() {
            for (key, value) in object {
                params[key] = value.clone();
            }
        }
        let response = request(&mut server, id, method, params);
        assert_eq!(response["result"], Value::Null, "{method}: {response}");
    }
    for (id, method, extra) in [
        (
            43,
            "textDocument/hover",
            json!({ "position": { "line": 0, "character": 4 } }),
        ),
        (
            44,
            "textDocument/definition",
            json!({ "position": { "line": 0, "character": 4 } }),
        ),
        (
            45,
            "textDocument/completion",
            json!({ "position": { "line": 0, "character": 4 } }),
        ),
    ] {
        let mut params = json!({ "textDocument": { "uri": uri } });
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        assert_eq!(
            request(&mut server, id, method, params)["result"],
            Value::Null
        );
    }
    let rename = request(
        &mut server,
        46,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 4 },
            "newName": "other",
        }),
    );
    assert_eq!(rename["error"]["code"], -32602);
    let watched = notify(
        &mut server,
        "workspace/didChangeWatchedFiles",
        json!({
            "changes": [{ "uri": uri, "type": 2 }]
        }),
    );
    assert!(
        !watched
            .iter()
            .any(|message| message["method"] == "textDocument/publishDiagnostics"),
        "stale diagnostics: {watched:?}"
    );
    let save = notify(
        &mut server,
        "textDocument/didSave",
        json!({ "textDocument": { "uri": uri } }),
    );
    assert!(save
        .iter()
        .any(|message| message["method"] == "window/logMessage"));
    let save = notify(
        &mut server,
        "textDocument/didSave",
        json!({ "textDocument": { "uri": uri }, "text": "let value = 2;\n" }),
    );
    assert!(save
        .iter()
        .any(|message| message["method"] == "textDocument/publishDiagnostics"));
}

#[test]
fn rename_rejects_lexical_capture_but_allows_unused_shadowing() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/rename-capture.tsp";
    for (id, source, expected_error) in [
        (
            60,
            "const outer: Int = 10\nfunction f(): Int {\n  const inner: Int = 1\n  return outer\n}\n",
            true,
        ),
        (
            61,
            "const outer: Int = 10\nfunction f(): Int {\n  const inner: Int = 1\n  return inner + outer\n}\n",
            true,
        ),
        (
            62,
            "const outer: Int = 10\nfunction f(): Int {\n  const inner: Int = 1\n  return inner\n}\n",
            false,
        ),
        (
            63,
            "const outer: Int = 10\nfunction f(): Int {\n  const inner: Int = 1\n  {\n    const outer: Int = 2\n    return inner\n  }\n}\n",
            true,
        ),
    ] {
        open(&mut server, uri, source);
        let response = request(
            &mut server,
            id,
            "textDocument/rename",
            json!({
                "textDocument": { "uri": uri },
                "position": position_in(source, "const inner", "inner"),
                "newName": "outer",
            }),
        );
        if expected_error {
            assert_eq!(response["error"]["code"], -32602, "{response}");
        } else {
            assert!(response.get("error").is_none(), "{response}");
        }
    }
}

#[test]
fn rename_rejects_module_scope_capture_in_both_directions() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/rename-module-capture.tsp";

    for (id, source) in [
        (64, "let old = 1\n{\n  let x = 2\n  let y = old\n}\n"),
        (
            65,
            "let old = 1\nfunction f(): Int {\n  let x = 2\n  return old\n}\n",
        ),
    ] {
        open(&mut server, uri, source);
        let response = request(
            &mut server,
            id,
            "textDocument/rename",
            json!({
                "textDocument": { "uri": uri },
                "position": position_in(source, "let old", "old"),
                "newName": "x",
            }),
        );
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }

    let source = "let old = 1\nlet a = old\n{\n  let x = 2\n  let b = x\n}\n";
    open(&mut server, uri, source);
    let response = request(
        &mut server,
        66,
        "textDocument/rename",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "let old", "old"),
            "newName": "x",
        }),
    );
    assert!(response.get("error").is_none(), "{response}");
}

#[test]
fn compound_assignment_member_accesses_resolve_to_setters() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/compound-accessors.tsp";
    let mut request_id = 70;

    for source in [
        "/** Getter documentation. */\nclass Counter {\n  /** Getter documentation. */\n  get value(): Int { return 1 }\n  /** Setter documentation. */\n  set value(v: Int) {}\n}\nlet counter = Counter()\n".to_string(),
        "/** Getter documentation. */\nclass Base {\n  /** Getter documentation. */\n  get value(): Int { return 1 }\n}\nclass Child extends Base {\n  /** Setter documentation. */\n  set value(v: Int) {}\n}\nlet counter = Child()\n".to_string(),
    ] {
        for op in ["+=", "-=", "*=", "/="] {
            let source = format!(
                "{source}let read = counter.value\nlet write = counter.value {op} 2\n"
            );
            open(&mut server, uri, &source);

            let getter = position_in(&source, "get value", "value");
            let setter = position_in(&source, "set value", "value");
            let read_position = position_in(&source, "let read = counter.value", "value");
            let write_position = position_in(&source, &format!("counter.value {op}"), "value");

            let read_definition = request(
                &mut server,
                request_id,
                "textDocument/definition",
                json!({
                    "textDocument": { "uri": uri },
                    "position": read_position,
                }),
            );
            request_id += 1;
            assert_eq!(
                read_definition["result"]["range"]["start"], getter,
                "{op}: {read_definition}"
            );

            let write_definition = request(
                &mut server,
                request_id,
                "textDocument/definition",
                json!({
                    "textDocument": { "uri": uri },
                    "position": write_position,
                }),
            );
            request_id += 1;
            assert_eq!(
                write_definition["result"]["range"]["start"], setter,
                "{op}: {write_definition}"
            );

            let read_hover = request(
                &mut server,
                request_id,
                "textDocument/hover",
                json!({
                    "textDocument": { "uri": uri },
                    "position": read_position,
                }),
            );
            request_id += 1;
            let read_hover = read_hover["result"]["contents"]["value"]
                .as_str()
                .unwrap_or_default();
            assert!(read_hover.contains("Getter documentation."), "{read_hover}");
            assert!(
                !read_hover.contains("Setter documentation."),
                "{read_hover}"
            );

            let write_hover = request(
                &mut server,
                request_id,
                "textDocument/hover",
                json!({
                    "textDocument": { "uri": uri },
                    "position": write_position,
                }),
            );
            request_id += 1;
            let write_hover = write_hover["result"]["contents"]["value"]
                .as_str()
                .unwrap_or_default();
            assert!(
                write_hover.contains("Setter documentation."),
                "{write_hover}"
            );
            assert!(
                !write_hover.contains("Getter documentation."),
                "{write_hover}"
            );
        }
    }
}

#[test]
fn embedded_cancel_request_does_not_clear_following_diagnostics() {
    let mut server = LspServer::new();
    initialize(&mut server);
    assert!(notify(&mut server, "$/cancelRequest", json!({ "id": 77 }),).is_empty());
    let messages = notify(
        &mut server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": "tsp://workspace/cancel-embedded.tsp",
                "version": 1,
                "text": "let value = missing\n",
            }
        }),
    );
    assert!(
        messages.iter().any(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|diagnostics| diagnostics.iter().any(|d| d["code"] == "E2008"))
        }),
        "diagnostics were cleared: {messages:?}"
    );
}

#[test]
fn shutdown_rejects_subsequent_requests_and_exit_is_clean() {
    let mut input = Vec::new();
    write_message(
        &mut input,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
    )
    .unwrap();
    write_message(
        &mut input,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
    )
    .unwrap();
    write_message(
        &mut input,
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "workspace/symbol", "params": { "query": "x" } }),
    )
    .unwrap();
    write_message(&mut input, &json!({ "jsonrpc": "2.0", "method": "exit" })).unwrap();
    let mut output = Vec::new();
    assert!(LspServer::new()
        .run(Cursor::new(input), &mut output)
        .expect("server run"));
    let mut reader = Cursor::new(output);
    let mut responses = Vec::new();
    while let Some(message) = read_message(&mut reader).unwrap() {
        responses.push(message);
    }
    assert_eq!(responses[1]["result"], Value::Null);
    assert_eq!(responses[2]["error"]["code"], -32600);
}

#[test]
fn narrowed_member_completion_and_hover_use_flow_type() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let uri = "tsp://workspace/narrowed.tsp";
    let source = "class C { length: Int = 1; onlyC: Int = 2 }\nclass D { other: Int = 3 }\nfunction f(x: C | D): Int { if (x instanceof C) { x. } return 1 }\n";
    open(&mut server, uri, source);
    let offset = source.find("x. }").unwrap() + 2;
    let prefix = &source[..offset];
    let line = prefix.matches('\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let position = json!({
        "line": line,
        "character": prefix[line_start..].encode_utf16().count() as u32,
    });
    let completion = request(
        &mut server,
        70,
        "textDocument/completion",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    );
    let labels: Vec<_> = completion["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(labels.contains(&"length"), "{labels:?}");
    assert!(labels.contains(&"onlyC"), "{labels:?}");
    assert!(
        !labels.contains(&"other"),
        "narrowed completion leaked D: {labels:?}"
    );

    let source = "class C { onlyC: Int = 2 }\nclass D { other: Int = 3 }\nfunction f(x: C | D): Int { if (x instanceof C) { return x.onlyC } return 1 }\n";
    open(&mut server, uri, source);
    let use_hover = request(
        &mut server,
        71,
        "textDocument/hover",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "return x.onlyC", "x"),
        }),
    );
    let declaration_hover = request(
        &mut server,
        72,
        "textDocument/hover",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "function f(x: C | D)", "x"),
        }),
    );
    assert!(use_hover["result"]["contents"]["value"]
        .as_str()
        .is_some_and(|text| text.contains("x: C") && !text.contains("C | D")));
    assert!(declaration_hover["result"]["contents"]["value"]
        .as_str()
        .is_some_and(|text| text.contains("x: C | D")));
}

#[test]
fn accessor_navigation_uses_read_getter_and_write_setter() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/accessors.tsp";
    let source = "class Base { get value(): Int { return 1 } set value(v: Int) {} }\nclass Child extends Base { set value(v: Int) {} }\nlet child = Child()\nlet read = child.value\nchild.value = 2\n";
    open(&mut server, uri, source);
    let read = request(
        &mut server,
        73,
        "textDocument/definition",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "let read = child.value", "value"),
        }),
    );
    let write = request(
        &mut server,
        74,
        "textDocument/definition",
        json!({
            "textDocument": { "uri": uri },
            "position": position_in(source, "child.value = 2", "value"),
        }),
    );
    assert_eq!(
        read["result"]["range"]["start"],
        json!({ "line": 0, "character": 17 }),
        "{read}"
    );
    assert_eq!(
        write["result"]["range"]["start"],
        json!({ "line": 1, "character": 31 }),
        "{write}"
    );
}

#[test]
fn macro_hygiene_locals_are_not_completion_labels() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let uri = "tsp://workspace/macro-hygiene-completion.tsp";
    let source = r#"import { Node } from "std/ast"
macro probe(body: Node): Node {
  return quote { { const x: Int = 1; ${body} } }
}
@probe
function seeded(): Int {
  return 0
}
"#;
    let diagnostics = open(&mut server, uri, source);
    assert!(
        diagnostics.is_empty(),
        "macro fixture should analyze cleanly: {diagnostics:?}"
    );
    let position = {
        let offset = source.find("return 0").expect("return expression") + "return ".len();
        let prefix = &source[..offset];
        let line = prefix.matches('\n').count() as u32;
        let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
        json!({
            "line": line,
            "character": prefix[line_start..].encode_utf16().count() as u32,
        })
    };
    let completion = request(
        &mut server,
        75,
        "textDocument/completion",
        json!({ "textDocument": { "uri": uri }, "position": position }),
    );
    let labels: Vec<_> = completion["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        !labels.is_empty(),
        "completion should return ordinary labels"
    );
    assert!(
        !labels.iter().any(|label| label.starts_with("__tsp_hyg_")),
        "synthetic hygiene local leaked into completion: {labels:?}"
    );

    let authored_uri = "tsp://workspace/authored-hygiene-name.tsp";
    let authored_source = "const __tsp_hyg_user: Int = 1\n";
    open(&mut server, authored_uri, authored_source);
    let authored_completion = request(
        &mut server,
        76,
        "textDocument/completion",
        json!({
            "textDocument": { "uri": authored_uri },
            "position": position_at(authored_source, authored_source.len()),
        }),
    );
    let authored_labels: Vec<_> = authored_completion["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        authored_labels.contains(&"__tsp_hyg_user"),
        "user-authored reserved-looking names must remain completable: {authored_labels:?}"
    );
}
