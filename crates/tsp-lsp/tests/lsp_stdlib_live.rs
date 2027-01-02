//! Live `--stdlib-dir` loading and cache invalidation end-to-end coverage.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use tsp_lsp::position::path_to_uri;
use tsp_lsp::LspServer;

const STRING_DECLARATION: &str = "export class String implements";

struct TempTree(PathBuf);

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_tree() -> TempTree {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "tsp-lsp-live-stdlib-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create temporary directory");
    TempTree(path)
}

fn copy_repo_stdlib(destination: &Path) -> PathBuf {
    let repo_stdlib = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../stdlib");
    let source_std = std::fs::canonicalize(repo_stdlib.join("std")).expect("repo stdlib/std");
    let destination_std = destination.join("std");
    std::fs::create_dir_all(&destination_std).expect("create temp stdlib/std");
    for entry in std::fs::read_dir(source_std).expect("read repo stdlib/std") {
        let entry = entry.expect("stdlib directory entry");
        if entry.file_type().expect("stdlib entry type").is_file() {
            std::fs::copy(entry.path(), destination_std.join(entry.file_name()))
                .expect("copy stdlib declaration");
        }
    }
    std::fs::canonicalize(destination).expect("canonical temporary stdlib")
}

fn insert_blank_lines_before(text: &str, marker: &str, count: usize) -> String {
    let offset = text
        .find(marker)
        .unwrap_or_else(|| panic!("`{marker}` not found"));
    let mut shifted = String::with_capacity(text.len() + count);
    shifted.push_str(&text[..offset]);
    for _ in 0..count {
        shifted.push('\n');
    }
    shifted.push_str(&text[offset..]);
    shifted
}

fn line_of(text: &str, marker: &str) -> u64 {
    let offset = text
        .find(marker)
        .unwrap_or_else(|| panic!("`{marker}` not found"));
    text[..offset].matches('\n').count() as u64
}

fn request(server: &mut LspServer, id: u64, method: &str, params: Value) -> Value {
    server
        .handle_message(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .into_iter()
        .find(|message| message.get("id").is_some())
        .and_then(|message| message.get("result").cloned())
        .unwrap_or_else(|| panic!("no result for {method}"))
}

fn notify(server: &mut LspServer, method: &str, params: Value) {
    let _ = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    }));
}

fn definition_line(server: &mut LspServer, uri: &str, id: u64) -> (String, u64) {
    let location = request(
        server,
        id,
        "textDocument/definition",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 12 },
        }),
    );
    (
        location["uri"]
            .as_str()
            .expect("definition URI")
            .to_string(),
        location["range"]["start"]["line"]
            .as_u64()
            .expect("definition line"),
    )
}

#[test]
fn stdlib_dir_reads_disk_and_overlays_and_invalidates_open_documents() {
    let tree = temp_tree();
    let stdlib_dir = copy_repo_stdlib(&tree.0.join("stdlib"));
    let index_path = stdlib_dir.join("std/index.d.tsp");
    let embedded_text = std::fs::read_to_string(&index_path).expect("read temp stdlib index");

    let disk_text = insert_blank_lines_before(&embedded_text, STRING_DECLARATION, 5);
    std::fs::write(&index_path, &disk_text).expect("write shifted stdlib index");

    let embedded_line = line_of(&embedded_text, STRING_DECLARATION);
    let disk_line = line_of(&disk_text, STRING_DECLARATION);
    assert_eq!(disk_line, embedded_line + 5);

    let mut server = LspServer::with_stdlib_dir(Some(stdlib_dir.clone()));
    request(
        &mut server,
        1,
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    );

    let user_uri = "tsp://workspace/live_stdlib.tsp";
    let user_source = "let value: String = \"hello\";\n";
    notify(
        &mut server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": user_uri,
                "languageId": "tsp",
                "version": 1,
                "text": user_source,
            },
        }),
    );

    let index_uri = path_to_uri(&index_path.to_string_lossy(), false);
    let (uri, line) = definition_line(&mut server, user_uri, 2);
    assert_eq!(
        uri, index_uri,
        "definition must point at the live stdlib file"
    );
    assert_eq!(
        line, disk_line,
        "definition must use the shifted line number from disk"
    );

    // Opening the real stdlib file and editing its overlay must shift the
    // definition immediately without recompiling the language server.
    notify(
        &mut server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": index_uri,
                "languageId": "tsp",
                "version": 1,
                "text": disk_text,
            },
        }),
    );
    let overlay_text = insert_blank_lines_before(&disk_text, STRING_DECLARATION, 3);
    let overlay_line = line_of(&overlay_text, STRING_DECLARATION);
    assert_eq!(overlay_line, disk_line + 3);
    notify(
        &mut server,
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": index_uri, "version": 2 },
            "contentChanges": [{ "text": overlay_text }],
        }),
    );
    let (uri, line) = definition_line(&mut server, user_uri, 3);
    assert_eq!(uri, index_uri);
    assert_eq!(
        line, overlay_line,
        "definition must reflect an unsaved stdlib overlay"
    );

    // didSave carries a replacement text; the dependent user model must be
    // invalidated just like it is for didChange.
    let saved_text = insert_blank_lines_before(&overlay_text, STRING_DECLARATION, 2);
    let saved_line = line_of(&saved_text, STRING_DECLARATION);
    notify(
        &mut server,
        "textDocument/didSave",
        json!({ "textDocument": { "uri": index_uri }, "text": saved_text }),
    );
    let (_, line) = definition_line(&mut server, user_uri, 4);
    assert_eq!(line, saved_line, "definition must reflect didSave text");

    // Closing the overlay returns to the on-disk version.
    notify(
        &mut server,
        "textDocument/didClose",
        json!({ "textDocument": { "uri": index_uri } }),
    );
    let (_, line) = definition_line(&mut server, user_uri, 5);
    assert_eq!(line, disk_line, "definition must return to the disk text");

    // A disk edit announced through didChangeWatchedFiles invalidates cached
    // semantic models and is picked up on the next query.
    let watched_text = insert_blank_lines_before(&disk_text, STRING_DECLARATION, 2);
    let watched_line = line_of(&watched_text, STRING_DECLARATION);
    std::fs::write(&index_path, &watched_text).expect("rewrite stdlib index");
    notify(
        &mut server,
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": index_uri, "type": 2 }] }),
    );
    let (_, line) = definition_line(&mut server, user_uri, 6);
    assert_eq!(
        line, watched_line,
        "definition must reflect a watched on-disk stdlib edit"
    );
}
