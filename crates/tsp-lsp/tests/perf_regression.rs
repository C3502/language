//! End-to-end performance regression tests for the language server.
//!
//! Each case performs one tiny warm-up document to populate process-wide
//! standard-library caches, then prints wall-clock milliseconds for the
//! latency-sensitive LSP requests and enforces generous upper bounds.

mod common;
#[path = "../../../tools/test_support/showcase.rs"]
mod showcase;

use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Value};
use tsp_lsp::position::{path_to_uri, LineIndex};
use tsp_lsp::LspServer;

use common::{
    completion_labels, definition, hover, initialize, open, position_at, position_in, repo_stdlib,
    request,
};

static PERF_LOCK: Mutex<()> = Mutex::new(());

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn timed<T>(label: &str, operation: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let result = operation();
    let millis = elapsed_ms(start);
    println!("[perf] {label}: {millis:.2} ms");
    (result, millis)
}

fn assert_budget(label: &str, millis: f64, budget_ms: f64) {
    assert!(
        millis < budget_ms,
        "{label} took {millis:.2} ms, exceeding the {budget_ms:.2} ms budget"
    );
}

fn warmup_stdlib() {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let uri = "tsp://workspace/perf-warmup.tsp";
    let source = concat!(
        "function warmup(value: Int): Int {\n",
        "  Console.info(value.toString())\n",
        "  return value\n",
        "}\n",
    );
    let diagnostics = open(&mut server, uri, source);
    assert!(
        !diagnostics.is_empty(),
        "missing Console import should produce a warmup diagnostic"
    );
    let actions = request(
        &mut server,
        1,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_at(source, 0),
                "end": position_at(source, source.len()),
            },
            "context": { "diagnostics": diagnostics },
        }),
    );
    assert!(
        actions
            .as_array()
            .is_some_and(|actions| !actions.is_empty()),
        "warmup codeAction should offer the Console import"
    );
    let response = request(
        &mut server,
        2,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    );
    assert!(!response["data"]
        .as_array()
        .expect("warmup tokens")
        .is_empty());
}

fn semantic_tokens(server: &mut LspServer, id: u64, uri: &str) -> Value {
    request(
        server,
        id,
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    )
}

fn token_count(response: &Value) -> usize {
    response["data"].as_array().expect("token data").len() / 5
}

fn did_change(server: &mut LspServer, uri: &str, version: u32, text: &str) -> Vec<Value> {
    let messages = server.handle_message(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{ "text": text }],
        },
    }));
    messages
        .into_iter()
        .find(|message| message.get("method") == Some(&json!("textDocument/publishDiagnostics")))
        .and_then(|message| message["params"]["diagnostics"].as_array().cloned())
        .expect("publishDiagnostics after didChange")
}

#[test]
fn hello_showcase_lsp_latency() {
    let _guard = PERF_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    warmup_stdlib();

    let (path, text) = showcase::strict_hello();
    let uri = format!("file://{}", path.display());
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);

    let (diagnostics, did_open_ms) = timed("[hello] didOpen", || open(&mut server, &uri, &text));
    assert!(
        diagnostics.iter().all(|diagnostic| {
            diagnostic["severity"]
                .as_u64()
                .is_some_and(|severity| severity == 4)
                && matches!(
                    diagnostic["code"].as_str(),
                    Some("inactive-code" | "unused-import")
                )
        }),
        "expected only inactive-code and unused-import hints for showcase.tsp: {diagnostics:?}"
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "inactive-code")
            .count(),
        2,
        "expected two inactive-code hints for showcase.tsp: {diagnostics:?}"
    );
    assert_budget("[hello] didOpen", did_open_ms, 2_000.0);

    let (tokens, semantic_ms) = timed("[hello] semanticTokens/full", || {
        semantic_tokens(&mut server, 2, &uri)
    });
    let first_token_count = token_count(&tokens);
    println!("[perf] [hello] semantic token count: {first_token_count}");
    assert!(
        first_token_count > 500,
        "expected a dense hello token stream, got {first_token_count}"
    );
    assert_budget("[hello] semanticTokens/full", semantic_ms, 40.0);

    let vec2_position = position_in(&text, "extends Vec2", "Vec2");
    let (hover_response, hover_ms) = timed("[hello] hover", || {
        hover(&mut server, &uri, vec2_position.clone())
    });
    assert!(
        hover_response["contents"]["value"]
            .as_str()
            .is_some_and(|value| value.contains("class Vec2")),
        "unexpected hover response: {hover_response}"
    );
    assert_budget("[hello] hover", hover_ms, 500.0);

    let (definition_response, definition_ms) = timed("[hello] definition", || {
        definition(&mut server, &uri, vec2_position)
    });
    assert_eq!(
        definition_response["uri"], uri,
        "unexpected definition response: {definition_response}"
    );
    assert_budget("[hello] definition", definition_ms, 500.0);

    let completion_offset = text.find("Console.info").expect("Console.info") + "Console.".len();
    let completion_position = position_at(&text, completion_offset);
    let (labels, completion_ms) = timed("[hello] completion", || {
        completion_labels(&mut server, &uri, completion_position)
    });
    assert!(
        labels.iter().any(|label| label == "info"),
        "missing Console.info completion: {labels:?}"
    );
    assert_budget("[hello] completion", completion_ms, 500.0);

    let signature_offset = text.find("describe(42)").expect("describe(42)") + "describe(".len();
    let signature_position = position_at(&text, signature_offset);
    let (signature_response, signature_ms) = timed("[hello] signatureHelp", || {
        request(
            &mut server,
            3,
            "textDocument/signatureHelp",
            json!({
                "textDocument": { "uri": uri },
                "position": signature_position,
                "context": { "triggerKind": 2, "triggerCharacter": "(" },
            }),
        )
    });
    assert!(
        signature_response["signatures"]
            .as_array()
            .is_some_and(|signatures| !signatures.is_empty()),
        "unexpected signatureHelp response: {signature_response}"
    );
    assert_budget("[hello] signatureHelp", signature_ms, 500.0);

    let describe_position = position_in(&text, "function describe(value: Int)", "describe");
    let (reference_response, references_ms) = timed("[hello] references", || {
        request(
            &mut server,
            4,
            "textDocument/references",
            json!({
                "textDocument": { "uri": uri },
                "position": describe_position,
                "context": { "includeDeclaration": true },
            }),
        )
    });
    assert!(
        reference_response
            .as_array()
            .is_some_and(|locations| locations.len() >= 3),
        "unexpected references response: {reference_response}"
    );
    assert_budget("[hello] references", references_ms, 1_000.0);

    let file_start = position_at(&text, 0);
    let file_end = position_at(&text, text.len());
    let (code_actions, code_action_ms) = timed("[hello] codeAction", || {
        request(
            &mut server,
            5,
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": { "start": file_start, "end": file_end },
                "context": { "diagnostics": [] },
            }),
        )
    });
    assert!(code_actions.is_array(), "codeAction must return an array");
    assert_budget("[hello] codeAction", code_action_ms, 1_000.0);

    let changed_text = format!("{text}\n// latency regression probe\n");
    let (changed_diagnostics, did_change_ms) = timed("[hello] didChange", || {
        did_change(&mut server, &uri, 2, &changed_text)
    });
    assert!(
        changed_diagnostics.iter().all(|diagnostic| {
            diagnostic["severity"]
                .as_u64()
                .is_some_and(|severity| severity == 4)
                && matches!(
                    diagnostic["code"].as_str(),
                    Some("inactive-code" | "unused-import")
                )
        }),
        "expected only inactive-code and unused-import hints after change: {changed_diagnostics:?}"
    );
    assert_eq!(
        changed_diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "inactive-code")
            .count(),
        2,
        "expected two inactive-code hints after change: {changed_diagnostics:?}"
    );
    assert_budget("[hello] didChange", did_change_ms, 2_000.0);

    let (changed_tokens, changed_semantic_ms) =
        timed("[hello] semanticTokens/full (after change)", || {
            semantic_tokens(&mut server, 6, &uri)
        });
    assert_eq!(
        token_count(&changed_tokens),
        first_token_count,
        "comment-only edit should preserve the token count"
    );
    assert_budget(
        "[hello] semanticTokens/full (after change)",
        changed_semantic_ms,
        40.0,
    );
}

fn generate_large_source() -> String {
    let mut lines = vec![
        "import { Console } from \"std/process\"".to_string(),
        String::new(),
    ];
    for group in 0..12 {
        for (suffix, ty) in [("int", "Int"), ("float", "Float"), ("string", "String")] {
            lines.push(format!(
                "function overloaded{group}_{suffix}(value: {ty}): {ty} {{"
            ));
            lines.push("  return value".to_string());
            lines.push("}".to_string());
        }
    }
    lines.push(String::new());
    lines.push("class GeneratedBase {".to_string());
    lines.push("  constructor(public value: Int) {}".to_string());
    lines.push("  baseValue(): Int {".to_string());
    lines.push("    return this.value".to_string());
    lines.push("  }".to_string());
    lines.push("}".to_string());
    for index in 0..39 {
        lines.push(format!("class Generated{index} extends GeneratedBase {{"));
        lines.push("  constructor(value: Int, public tag: Int) {".to_string());
        lines.push("    super(value)".to_string());
        lines.push("  }".to_string());
        lines.push("  compute(other: Int): Int {".to_string());
        lines.push("    return this.value + other + this.tag".to_string());
        lines.push("  }".to_string());
        lines.push("  label(): String {".to_string());
        lines.push("    return this.tag.toString()".to_string());
        lines.push("  }".to_string());
        lines.push("}".to_string());
    }
    lines.push(String::new());
    lines.push("function runGenerated(): void {".to_string());
    for index in 0..120 {
        let class_index = index % 39;
        let overload_group = index % 12;
        lines.push(format!(
            "  const generated{index} = new Generated{class_index}({index}, {index} + 1)"
        ));
        lines.push(format!(
            "  Console.info(generated{index}.compute({index}).toString())"
        ));
        lines.push(format!("  Console.info(generated{index}.label())"));
        lines.push(format!(
            "  Console.info(overloaded{overload_group}_int({index}).toString())"
        ));
        lines.push(format!(
            "  Console.info(overloaded{overload_group}_float({index}.0).toString())"
        ));
        lines.push(format!(
            "  Console.info(overloaded{overload_group}_string(\"{index}\"))"
        ));
    }
    let mut padding = 0;
    while lines.len() < 1_499 {
        lines.push(format!("  Console.info(\"padding {padding}\")"));
        padding += 1;
    }
    lines.push("}".to_string());
    lines.join("\n")
}

#[test]
fn large_file_lsp_scaling() {
    let _guard = PERF_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    warmup_stdlib();

    let text = generate_large_source();
    assert_eq!(
        text.lines().count(),
        1_500,
        "large fixture must be 1,500 lines"
    );
    let uri = "tsp://workspace/large-scaling.tsp";
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);

    let (diagnostics, did_open_ms) = timed("[large] didOpen", || open(&mut server, uri, &text));
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic["severity"] == 4),
        "large fixture produced blocking diagnostics: {diagnostics:?}"
    );
    assert_budget("[large] didOpen", did_open_ms, 2_000.0);

    let (tokens, semantic_ms) = timed("[large] semanticTokens/full", || {
        semantic_tokens(&mut server, 2, uri)
    });
    let large_token_count = token_count(&tokens);
    println!("[perf] [large] semantic token count: {large_token_count}");
    assert!(
        large_token_count > 3_000,
        "expected a large token stream, got {large_token_count}"
    );
    assert_budget("[large] semanticTokens/full", semantic_ms, 500.0);

    let hover_position = position_in(&text, "generated0.compute(0)", "compute");
    let (hover_response, hover_ms) =
        timed("[large] hover", || hover(&mut server, uri, hover_position));
    assert!(
        hover_response["contents"]["value"]
            .as_str()
            .is_some_and(|value| value.contains("compute")),
        "unexpected large-file hover: {hover_response}"
    );
    assert_budget("[large] hover", hover_ms, 500.0);

    let completion_offset = text.find("Console.info").expect("Console.info") + "Console.".len();
    let completion_position = position_at(&text, completion_offset);
    let (labels, completion_ms) = timed("[large] completion", || {
        completion_labels(&mut server, uri, completion_position)
    });
    assert!(
        labels.iter().any(|label| label == "info"),
        "missing Console.info completion in large file"
    );
    assert_budget("[large] completion", completion_ms, 500.0);

    let changed_text = format!("{text}\n// latency regression edit\n");
    let (changed_diagnostics, did_change_ms) = timed("[large] didChange", || {
        did_change(&mut server, uri, 2, &changed_text)
    });
    assert!(
        changed_diagnostics
            .iter()
            .all(|diagnostic| diagnostic["severity"] == 4),
        "changed large-file diagnostics blocking: {changed_diagnostics:?}"
    );
    assert_budget("[large] didChange", did_change_ms, 2_000.0);

    let (changed_tokens, changed_semantic_ms) =
        timed("[large] semanticTokens/full (after change)", || {
            semantic_tokens(&mut server, 3, uri)
        });
    assert!(
        token_count(&changed_tokens) >= large_token_count,
        "edited large file lost semantic tokens"
    );
    assert_budget(
        "[large] semanticTokens/full (after change)",
        changed_semantic_ms,
        500.0,
    );
}

fn run_multi_module_edit_case(module_count: usize, iterations: usize) -> f64 {
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    initialize(&mut server);
    let dir = format!("perf-multi-{module_count}");
    for index in 0..module_count {
        let uri = format!("tsp://workspace/{dir}/mod{index}.tsp");
        let source = format!("export function value{index}(): Int {{ return {index} }}\n");
        let responses = server.handle_message(json!({
            "jsonrpc": "2.0",
            "id": 5000 + index,
            "method": "tsp/setVirtualFile",
            "params": { "uri": uri, "source": source },
        }));
        assert!(
            responses.iter().any(|response| response["result"] == true),
            "failed to register virtual module {index}"
        );
    }

    let mut source = String::new();
    for index in 0..module_count {
        source.push_str(&format!(
            "import {{ value{index} }} from \"./mod{index}.tsp\"\n"
        ));
    }
    let sum = (0..module_count)
        .map(|index| format!("value{index}()"))
        .collect::<Vec<_>>()
        .join(" + ");
    source.push_str(&format!(
        "export function main(): Int {{\n  return {sum}\n}}\n\nexport const marker: Int = 1\n"
    ));
    let main_uri = format!("tsp://workspace/{dir}/main.tsp");
    let diagnostics = open(&mut server, &main_uri, &source);
    assert!(
        diagnostics.is_empty(),
        "multi-module fixture diagnostics (count={module_count}): {diagnostics:?}"
    );

    let marker_offset = source.find("export const marker: Int = 1").expect("marker")
        + "export const marker: Int = ".len();
    let start = position_at(&source, marker_offset);
    let end = position_at(&source, marker_offset + 1);
    let mut total_ms = 0.0;
    for iteration in 0..iterations {
        let replacement = if iteration % 2 == 0 { "2" } else { "1" };
        let (messages, elapsed) = timed(&format!("[multi-{module_count}] didChange"), || {
            server.handle_message(json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didChange",
                "params": {
                    "textDocument": { "uri": main_uri, "version": 2 + iteration as i64 },
                    "contentChanges": [{
                        "range": { "start": start, "end": end },
                        "text": replacement,
                    }],
                },
            }))
        });
        assert!(
            messages.iter().any(|message| {
                message.get("method") == Some(&json!("textDocument/publishDiagnostics"))
            }),
            "didChange must publish diagnostics"
        );
        total_ms += elapsed;
    }
    total_ms / iterations as f64
}

#[test]
fn multi_module_single_file_edit_scaling() {
    let _guard = PERF_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    warmup_stdlib();

    let small_ms = run_multi_module_edit_case(4, 4);
    let large_ms = run_multi_module_edit_case(24, 4);
    println!(
        "[perf] multi-module single-file didChange avg: 4 modules={small_ms:.2} ms, \
         24 modules={large_ms:.2} ms"
    );
    assert_budget("[multi-module 4] didChange avg", small_ms, 2_000.0);
    assert_budget("[multi-module 24] didChange avg", large_ms, 2_000.0);
}

#[test]
fn completion_with_500_disk_modules_uses_lightweight_index() {
    let _guard = PERF_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    warmup_stdlib();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("tsp-lsp-perf-index-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create perf workspace");
    for index in 0..500 {
        std::fs::write(
            dir.join(format!("module{index}.tsp")),
            format!("export function fnValue{index}(): Int {{ return {index} }}\n"),
        )
        .expect("write perf module");
    }
    let main_path = dir.join("main.tsp");
    let source = "fn";
    std::fs::write(&main_path, source).expect("write main");
    let root_uri = path_to_uri(&dir.to_string_lossy(), false);
    let main_uri = path_to_uri(&main_path.to_string_lossy(), false);
    let mut server = LspServer::with_stdlib_dir(Some(repo_stdlib()));
    request(
        &mut server,
        1,
        "initialize",
        json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {},
        }),
    );
    open(&mut server, &main_uri, source);
    let position = LineIndex::new(source)
        .position(source, source.len() as u32)
        .to_json();
    let (labels, elapsed) = timed("[500-module] completion \"fn\"", || {
        completion_labels(&mut server, &main_uri, position)
    });
    assert!(
        labels.iter().any(|label| label == "fnValue0"),
        "lightweight export index missed disk symbols: {labels:?}"
    );
    assert_budget("[500-module] completion \"fn\"", elapsed, 250.0);
    let _ = std::fs::remove_dir_all(&dir);
}
