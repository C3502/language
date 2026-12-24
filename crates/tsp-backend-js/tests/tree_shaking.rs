use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_js::{emit_module, emit_project};

fn run_node(javascript: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-backend-js-tree-shaking-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let output = Command::new("node").arg(&file).output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("node was not found, but TSP_REQUIRE_NODE is set");
            }
            eprintln!("skipping node integration assertion: node was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn emit(source: &str) -> String {
    emit_module(source, Path::new("tree-shaking.tsp")).unwrap_or_else(|diagnostics| {
        panic!("emission failed for source:\n{source}\ndiagnostics: {diagnostics:#?}")
    })
}

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(stdout, expected.replace("\r\n", "\n"));
}

fn emit_project_fixture(files: &[(&str, &str)], entry: &str) -> String {
    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "tsp-backend-js-tree-shaking-project-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    std::fs::create_dir_all(&dir).expect("should create fixture directory");
    for (name, source) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("should create fixture subdirectory");
        }
        std::fs::write(path, source).expect("should write fixture module");
    }
    let javascript = emit_project(&dir, entry).unwrap_or_else(|diagnostics| {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("project emission failed: {diagnostics:#?}");
    });
    let _ = std::fs::remove_dir_all(&dir);
    javascript
}

#[test]
fn single_file_removes_dead_declarations_but_keeps_exports_and_side_effects() {
    let source = r#"import { Console } from "std/process"

function deadInternal(): Int { return 1 }
class DeadClass {
  marker(): String { return "dead-class-marker" }
}
const deadConstant: Int = 42

function pick(value: Int): Int { return 10 }
function pick(value: String): String { return "dead-overload" }

class Live {
  constructor(public value: Int) {}
  kept(): Int { return this.value }
  private deadPrivate(): Int { return 99 }
  deadMethod(): Int { return 100 }
}

export function entry(): Int {
  return pick(1)
}

Console.info("side-effect")
Console.info(new Live(3).kept())
Console.info(entry())
"#;
    let javascript = emit(source);

    for dead in [
        "deadInternal",
        "DeadClass",
        "dead-class-marker",
        "deadConstant",
        "dead-overload",
        "deadPrivate",
        "deadMethod",
    ] {
        assert!(
            !javascript.contains(dead),
            "dead declaration `{dead}` survived tree shaking:\n{javascript}"
        );
    }
    assert!(
        javascript.contains("export function entry()"),
        "entry export was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.info("side-effect");"#),
        "top-level side effect was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains("function pick(value) {"),
        "matching overload was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains("kept() {"),
        "used class method was dropped:\n{javascript}"
    );
    assert_node_stdout(&javascript, "side-effect\n3\n10\n");
}

#[test]
fn single_file_keeps_trap_prone_expressions() {
    let source = r#"import { Console } from "std/process"

const items = [7, 8, 9]
const first = items[0]
let value: unknown = 5
const casted = value as Int
const deadPure = 123

export const result = first + casted
Console.info(result)
"#;
    let javascript = emit(source);

    assert!(
        javascript.contains("__tsp_index_get(items, 0n)"),
        "index read that may trap was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains("casted"),
        "type cast that may trap was dropped:\n{javascript}"
    );
    assert!(
        !javascript.contains("deadPure"),
        "dead pure constant survived:\n{javascript}"
    );
    assert_node_stdout(&javascript, "12\n");
}

#[test]
fn project_removes_pure_dead_modules_without_emitting_closures() {
    let javascript = emit_project_fixture(
        &[
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { deadHelper } from "./dead"

Console.info("main")
"#,
            ),
            (
                "dead.tsp",
                r#"import "./dead-inner"

export function deadHelper(): Int { return 1 }
export const deadMarker = "dead-module-marker"
"#,
            ),
            (
                "dead-inner.tsp",
                r#"export const deadInnerMarker = "dead-inner-marker"
"#,
            ),
        ],
        "main.tsp",
    );

    assert_eq!(
        javascript.matches(" = await (async () => {").count(),
        1,
        "only the entry module should be emitted:\n{javascript}"
    );
    for dead in [
        "__tsp_module_1",
        "__tsp_module_2",
        "deadHelper",
        "dead-module-marker",
        "dead-inner-marker",
    ] {
        assert!(
            !javascript.contains(dead),
            "dead module artifact `{dead}` survived:\n{javascript}"
        );
    }
    assert_node_stdout(&javascript, "main\n");
}

#[test]
fn project_keeps_only_used_exports_from_partially_imported_module() {
    let javascript = emit_project_fixture(
        &[
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { used, unused } from "./lib"

Console.info(used())
"#,
            ),
            (
                "lib.tsp",
                r#"export function used(): Int { return 3 }
export function unused(): Int { return 4 }
export const deadConstant = 5
"#,
            ),
        ],
        "main.tsp",
    );

    assert_eq!(
        javascript.matches(" = await (async () => {").count(),
        2,
        "both the entry and its dependency should be emitted:\n{javascript}"
    );
    assert!(
        javascript.contains("function used()"),
        "used export was dropped:\n{javascript}"
    );
    for dead in ["unused", "deadConstant"] {
        assert!(
            !javascript.contains(dead),
            "unused export `{dead}` survived:\n{javascript}"
        );
    }
    assert_node_stdout(&javascript, "3\n");
}

#[test]
fn project_keeps_side_effect_import_but_prunes_unused_exports() {
    let javascript = emit_project_fixture(
        &[
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import "./init"

Console.info("main")
"#,
            ),
            (
                "init.tsp",
                r#"import { Console } from "std/process"

export function unusedExport(): Int { return 99 }

Console.info("init")
"#,
            ),
        ],
        "main.tsp",
    );

    assert_eq!(
        javascript.matches(" = await (async () => {").count(),
        2,
        "the side-effect module and the entry should be emitted:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.info("init");"#),
        "side-effect module initialization was dropped:\n{javascript}"
    );
    assert!(
        !javascript.contains("unusedExport"),
        "unused export from side-effect module survived:\n{javascript}"
    );
    assert_node_stdout(&javascript, "init\nmain\n");
}
