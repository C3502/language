use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_backend_js::emit_module;

fn run_node(javascript: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-backend-js-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let output = Command::new("node").arg(&file).output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping node integration assertion: `node` was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn runs_generated_module_with_node() {
    let source = r#"import { Console } from "std/process"

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("hello.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn runs_hello_world_when_globals_are_shadowed() {
    let source = r#"import { Console } from "std/process"

const Object: Number = 1
const String: Number = 2
const process: Number = 3

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("shadowed.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn runs_when_the_stdout_alias_is_shadowed() {
    let source = r#"import { Console } from "std/process"

const __tsp_stdout: Number = 1

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("alias.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn runs_when_undefined_is_shadowed() {
    let source = r#"import { Console } from "std/process"

const undefined: Number = 1

Console.log(undefined === undefined)
"#;
    let javascript = emit_module(source, std::path::Path::new("undefined.tsp"))
        .expect("emission should succeed");

    assert_node_stdout(&javascript, "true\n");
}

#[test]
fn runs_statements_that_begin_with_asi_hazards() {
    let source = r#"import { Console } from "std/process"

Console.log("ok");
(1 + 2)
"#;
    let javascript =
        emit_module(source, std::path::Path::new("asi.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "ok\n");
}
