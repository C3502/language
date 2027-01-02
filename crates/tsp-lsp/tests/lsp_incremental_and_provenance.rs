//! Focused tests for Track D1 LSP infrastructure upgrades:
//! incremental `didChange` sync, dependency-closure cache invalidation,
//! macro expansion span provenance, and watched-file invalidation.

mod common;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tsp_lsp::position::path_to_uri;
use tsp_lsp::LspServer;

use common::{initialize, initialize_with_options, line_of, open, position_at, repo_stdlib};

fn did_change(server: &mut LspServer, uri: &str, version: i64, changes: Vec<Value>) -> Vec<Value> {
    server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": changes,
        },
    }))
}

fn range_edit(start: (u32, u32), end: (u32, u32), text: &str) -> Value {
    json!({
        "range": {
            "start": { "line": start.0, "character": start.1 },
            "end": { "line": end.0, "character": end.1 },
        },
        "text": text,
    })
}

#[test]
fn initialize_advertises_incremental_sync() {
    let mut server = LspServer::new();
    let result = initialize(&mut server);
    assert_eq!(
        result["capabilities"]["textDocumentSync"]["openClose"],
        true
    );
    assert_eq!(result["capabilities"]["textDocumentSync"]["change"], 2);
    assert_eq!(
        result["capabilities"]["textDocumentSync"]["save"]["includeText"],
        true
    );
}

#[test]
fn cancelled_request_returns_request_cancelled_error() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let cancel = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "$/cancelRequest",
        "params": { "id": 77 },
    }));
    assert!(cancel.is_empty());
    let responses = server.handle_message(json!({
        "jsonrpc": "2.0",
        "id": 77,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": "tsp://workspace/missing.tsp" },
            "position": { "line": 0, "character": 0 },
        },
    }));
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], 77);
    assert_eq!(responses[0]["error"]["code"], -32800);
}

#[test]
fn incremental_did_change_handles_ranges_utf16_and_full_fallback() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/incremental.tsp";
    let source = "let a = 1;\nlet b = 2;\nlet c = \"😀x\";\n";
    open(&mut server, uri, source);
    assert_eq!(server.workspace().version(uri), Some(1));

    // 1. Single UTF-16 range edit.
    did_change(&mut server, uri, 2, vec![range_edit((0, 8), (0, 9), "42")]);
    assert_eq!(
        server.workspace().text(uri),
        Some("let a = 42;\nlet b = 2;\nlet c = \"😀x\";\n")
    );
    assert_eq!(server.workspace().version(uri), Some(2));

    // 2. Multiple sequential range edits in one notification. Every edit is
    // interpreted against the buffer produced by the previous edit.
    did_change(
        &mut server,
        uri,
        3,
        vec![
            range_edit((0, 8), (0, 10), "7"),
            range_edit((1, 8), (1, 9), "99"),
            range_edit((1, 0), (1, 11), "let b = 99;\nlet d = 5;"),
        ],
    );
    assert_eq!(
        server.workspace().text(uri),
        Some("let a = 7;\nlet b = 99;\nlet d = 5;\nlet c = \"😀x\";\n")
    );
    assert_eq!(server.workspace().version(uri), Some(3));

    // 3. UTF-16 surrogate pair range edit: the emoji occupies two UTF-16 code
    // units, and the follow-up edit observes the refreshed line index.
    did_change(
        &mut server,
        uri,
        4,
        vec![
            range_edit((3, 9), (3, 11), "🚀"),
            range_edit((3, 11), (3, 12), "y"),
        ],
    );
    assert_eq!(
        server.workspace().text(uri),
        Some("let a = 7;\nlet b = 99;\nlet d = 5;\nlet c = \"🚀y\";\n")
    );

    // 4. Full-text fallback when `range` is absent.
    did_change(&mut server, uri, 5, vec![json!({ "text": "let z = 9;\n" })]);
    assert_eq!(server.workspace().text(uri), Some("let z = 9;\n"));
    assert_eq!(server.workspace().version(uri), Some(5));
}

#[test]
fn malformed_did_change_is_atomic_and_publishes_nothing() {
    let mut server = LspServer::new();
    initialize(&mut server);
    let uri = "tsp://workspace/atomic-change.tsp";
    let original = "let value = 1;\n";
    open(&mut server, uri, original);

    let messages = did_change(
        &mut server,
        uri,
        2,
        vec![
            range_edit((0, 12), (0, 13), "2"),
            json!({
                "range": {
                    "start": { "line": 99, "character": 0 },
                    "end": { "line": 99, "character": 1 },
                },
                "text": "3",
            }),
        ],
    );
    assert!(
        messages.is_empty(),
        "malformed change must not publish: {messages:?}"
    );
    assert_eq!(server.workspace().text(uri), Some(original));
    assert_eq!(server.workspace().version(uri), Some(1));

    let messages = did_change(
        &mut server,
        uri,
        3,
        vec![json!({ "text": "let value = 9;\n" }), json!({})],
    );
    assert!(messages.is_empty());
    assert_eq!(server.workspace().text(uri), Some(original));
    assert_eq!(server.workspace().version(uri), Some(1));
}

#[test]
fn dependency_closure_preserves_unrelated_cached_models() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let uri_a = "tsp://workspace/cache_a.tsp";
    let uri_b = "tsp://workspace/cache_b.tsp";
    open(&mut server, uri_a, "function a(): Int { return 1 }\n");
    open(&mut server, uri_b, "function b(): Int { return 2 }\n");
    assert!(server.workspace_mut().analysis(uri_a).is_some());
    assert!(server.workspace_mut().analysis(uri_b).is_some());
    assert_eq!(server.workspace().cached_model_count(), 2);
    assert_eq!(server.workspace().cache_stats().models, 2);

    // Editing A must evict only A's dependency closure. B is unrelated and
    // must keep its cached semantic model.
    did_change(
        &mut server,
        uri_a,
        2,
        vec![json!({ "text": "function a(): Int { return 3 }\n" })],
    );
    assert_eq!(
        server.workspace().cached_model_count(),
        2,
        "editing A must not invalidate unrelated cached model B"
    );
    assert_eq!(server.workspace().cache_stats().models, 2);
    assert_eq!(
        server.workspace().text(uri_a),
        Some("function a(): Int { return 3 }\n")
    );
}

#[test]
fn dependency_change_evicts_dependent_models_only() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let uri_dep = "tsp://workspace/dep_closure.tsp";
    let uri_main = "tsp://workspace/main_closure.tsp";
    let uri_unrelated = "tsp://workspace/unrelated_closure.tsp";
    server
        .workspace_mut()
        .set_virtual(uri_dep, "export function depValue(): Int { return 1 }\n");
    open(
        &mut server,
        uri_main,
        "import { depValue } from \"./dep_closure.tsp\"\nfunction main(): Int { return depValue() }\n",
    );
    open(
        &mut server,
        uri_unrelated,
        "function unrelated(): Int { return 9 }\n",
    );
    assert!(server.workspace_mut().analysis(uri_main).is_some());
    assert!(server.workspace_mut().analysis(uri_unrelated).is_some());
    assert_eq!(server.workspace().cached_model_count(), 2);

    // Editing the dependency evicts `main` (which depends on it) but keeps
    // the unrelated model cached until it is requested again.
    server
        .workspace_mut()
        .set_virtual(uri_dep, "export function depValue(): Int { return 2 }\n");
    assert_eq!(
        server.workspace().cached_model_count(),
        1,
        "dependent main model must be evicted, unrelated model preserved"
    );
    let _ = uri_dep;
}

#[test]
fn macro_diagnostic_maps_to_invocation_despite_duplicate_lines() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize_with_options(&mut server, json!({ "platform": "macos" }));

    // The expanded error line is byte-for-byte identical to the inactive
    // Linux line below. Line-text matching would wrongly point at that earlier
    // duplicate (or line 0); span provenance must point at `@faulty`.
    let source = "\
import { Platform, PlatformTarget } from \"std\"
import { FunctionDeclaration, Node } from \"std/ast\"

@Platform(PlatformTarget.Linux)
function target(): Int { return missingValue }

macro faulty(fn: FunctionDeclaration): Node {
  const prefix = \"function \"
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? \"\"}(): Int { return missingValue } }
}

@faulty
function target(): Int { return 0 }
";
    let uri = "tsp://workspace/provenance_duplicate_lines.tsp";
    let diagnostics = open(&mut server, uri, source);
    let duplicate_line = line_of(source, "@Platform(PlatformTarget.Linux)") + 1;
    let invocation_line = line_of(source, "@faulty");
    assert_ne!(duplicate_line, invocation_line);

    let error = diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic["severity"] == 1
                && diagnostic["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("missingValue"))
        })
        .unwrap_or_else(|| panic!("expected missingValue error diagnostic, got {diagnostics:?}"));
    let start = &error["range"]["start"];
    let invocation = position_at(source, source.find("@faulty").expect("@faulty"));
    assert_eq!(
        start, &invocation,
        "diagnostic must start at the exact macro invocation, got {error}"
    );
    assert_ne!(
        start["line"].as_u64().unwrap(),
        duplicate_line as u64,
        "diagnostic mapped to the earlier identical inactive line: {error}"
    );
    assert_ne!(
        start["line"].as_u64().unwrap(),
        0,
        "diagnostic fell back to line 0: {error}"
    );
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("tsp-lsp-{label}-{}-{nanos}", std::process::id()))
}

#[test]
fn watched_file_changes_refresh_disk_backed_diagnostics() {
    let dir = unique_temp_dir("watched");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let dep_path = dir.join("dep.tsp");
    let main_path = dir.join("main.tsp");
    std::fs::write(&dep_path, "export function helper(): Int { return 1 }\n").expect("write dep");
    let main_source = "\
import { helper } from \"./dep.tsp\"

export function main(): Int {
  return helper()
}


";
    std::fs::write(&main_path, main_source).expect("write main");

    let main_uri = path_to_uri(&main_path.to_string_lossy(), false);
    let dep_uri = path_to_uri(&dep_path.to_string_lossy(), false);
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);

    let diagnostics = open(&mut server, &main_uri, main_source);
    assert!(
        diagnostics.is_empty(),
        "expected clean diagnostics before disk edit: {diagnostics:?}"
    );

    // Remove the export on disk; the open main document now has a broken
    // import that must surface after `workspace/didChangeWatchedFiles`.
    std::fs::write(&dep_path, "function helper(): Int { return 1 }\n").expect("rewrite dep");
    let messages = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "workspace/didChangeWatchedFiles",
        "params": {
            "changes": [{ "uri": dep_uri, "type": 2 }],
        },
    }));
    let published = messages
        .iter()
        .find(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(main_uri))
        })
        .cloned()
        .unwrap_or_else(|| panic!("missing publishDiagnostics for main: {messages:?}"));
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !diagnostics.is_empty(),
        "expected dependency diagnostics after watched-file change"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn watched_dependency_delete_and_recreate_refreshes_diagnostics() {
    let dir = unique_temp_dir("watched-recreate");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let dep_path = dir.join("dep.tsp");
    let main_path = dir.join("main.tsp");
    let dep_source = "export function helper(): Int { return 1 }\n";
    let main_source =
        "import { helper } from \"./dep.tsp\"\nexport function main(): Int { return helper() }\n";
    std::fs::write(&dep_path, dep_source).expect("write dep");
    std::fs::write(&main_path, main_source).expect("write main");
    let main_uri = path_to_uri(&main_path.to_string_lossy(), false);
    let dep_uri = path_to_uri(&dep_path.to_string_lossy(), false);
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    assert!(open(&mut server, &main_uri, main_source).is_empty());

    std::fs::remove_file(&dep_path).expect("delete dep");
    let deleted = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "workspace/didChangeWatchedFiles",
        "params": { "changes": [{ "uri": dep_uri, "type": 3 }] },
    }));
    assert!(!diagnostics_for(&deleted, &main_uri).is_empty());

    std::fs::write(&dep_path, dep_source).expect("recreate dep");
    let created = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "workspace/didChangeWatchedFiles",
        "params": { "changes": [{ "uri": dep_uri, "type": 1 }] },
    }));
    assert!(
        diagnostics_for(&created, &main_uri).is_empty(),
        "recreated dependency must clear stale diagnostics: {created:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn diagnostics_for(messages: &[Value], uri: &str) -> Vec<Value> {
    messages
        .iter()
        .find(|message| {
            message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && message.pointer("/params/uri") == Some(&json!(uri))
        })
        .and_then(|message| message.pointer("/params/diagnostics"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}
