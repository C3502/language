use serde_json::{json, Value};
use std::io::{BufReader, Read};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tsp_lsp::protocol::{read_message, write_message};

const URI: &str = "file:///stdio-test.tsp";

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
                    "text": "function greet(name: String, times?: Number): void {}\ngreet("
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
