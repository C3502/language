//! Native backend coverage for the default mid-end tree shaking pass.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tsp_backend_native::{emit_module, emit_project};

fn run_native(llvm_ir: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let stem = std::env::temp_dir().join(format!(
        "tsp-backend-native-tree-shaking-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    let ir_path = stem.with_extension("ll");
    let binary_path = if cfg!(windows) {
        stem.with_extension("exe")
    } else {
        stem.with_extension("bin")
    };

    std::fs::write(&ir_path, llvm_ir).expect("should write the generated LLVM IR");
    let compiler = std::env::var_os("TSP_CLANG").unwrap_or_else(|| OsString::from("clang"));
    let mut command = Command::new(&compiler);
    command
        .arg("-Wno-override-module")
        .arg("-O2")
        .arg(&ir_path)
        .arg("-o")
        .arg(&binary_path);
    #[cfg(all(unix, not(target_os = "macos")))]
    command.arg("-lm");

    let link = command.output();
    let _ = std::fs::remove_file(&ir_path);

    let link = match link {
        Ok(link) => link,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NATIVE_CLANG").is_some() {
                panic!("TSP_REQUIRE_NATIVE_CLANG is set but `clang` was not found: {error}");
            }
            eprintln!("skipping native integration assertion: `clang` was not found");
            let _ = std::fs::remove_file(&binary_path);
            return None;
        }
        Err(error) => panic!("failed to run clang: {error}"),
    };
    if !link.status.success() {
        let _ = std::fs::remove_file(&binary_path);
        panic!(
            "clang failed with {}\nstderr:\n{}\nLLVM IR:\n{}",
            link.status,
            String::from_utf8_lossy(&link.stderr),
            llvm_ir
        );
    }

    let mut child = Command::new(&binary_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the linked binary should be executable");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait().expect("failed to poll child process") {
            Some(_) => break,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&binary_path);
                panic!("native test binary timed out after 5s");
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let output = child.wait_with_output();
    let _ = std::fs::remove_file(&binary_path);

    Some(output.expect("failed to collect native binary output"))
}

fn normalize_stdout(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if cfg!(windows) {
        text.replace("\r\n", "\n")
    } else {
        text.into_owned()
    }
}

fn assert_output(output: &std::process::Output, expected: &str) {
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(normalize_stdout(&output.stdout), expected);
}

fn emit_single(source: &str) -> String {
    emit_module(source, Path::new("in-memory-tree-shaking-test.tsp"))
        .expect("single-file tree shaking should emit LLVM IR")
}

fn emit_project_ir(files: &[(&str, &str)], entry: &str) -> String {
    static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tsp-native-tree-shaking-project-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    std::fs::create_dir_all(&root).expect("should create temp project dir");
    for &(rel_path, content) in files {
        let full = root.join(rel_path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("should create parent dir");
        }
        std::fs::write(&full, content).expect("should write project file");
    }

    let ir = emit_project(&root, entry).expect("project tree shaking should emit LLVM IR");
    let _ = std::fs::remove_dir_all(&root);
    ir
}

fn main_function_body(ir: &str) -> &str {
    let start = ir
        .find("define i64 @tsp_main()")
        .expect("missing @tsp_main definition");
    let rest = &ir[start..];
    let end = rest
        .find("\n}\n")
        .map(|index| index + 3)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn single_file_prunes_dead_declarations_and_keeps_side_effects() {
    let source = r#"import { Console } from "std/process"

export function deadExported(): number { return 1 }
function deadInternal(): number { return 2 }

class DeadClass {
  method(): number { return 3 }
}

const deadConstant = "dead-constant-marker"

const items = [1, 2, 3]
const first = items[0]

Console.info("hello")
"#;
    let ir = emit_single(source);

    assert!(
        !ir.contains("tsp_fn_deadExported"),
        "unused exported function must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("tsp_fn_deadInternal"),
        "unused internal function must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("tsp_vtable_DeadClass") && !ir.contains("tsp_fn_DeadClass$method"),
        "dead class must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("dead-constant-marker"),
        "pure unused constant must be pruned:\n{ir}"
    );
    assert!(
        ir.contains("call void @tsp_console_info("),
        "side-effectful Console.info must be retained:\n{ir}"
    );
    assert!(
        main_function_body(&ir).contains("call i64 @tsp_array_index("),
        "trap-prone unused index read must be retained in @tsp_main:\n{ir}"
    );

    if let Some(output) = run_native(&ir) {
        assert_output(&output, "hello\n");
    }
}

#[test]
fn single_file_prunes_unmatched_overloads_and_dead_class_methods() {
    let source = r#"import { Console } from "std/process"

function pick(value: Int): Int { return 1 }
function pick(value: String): String {
  Console.info("unmatched-overload")
  return "x"
}

class Value {
  private deadPrivate(): void { Console.info("dead-private-method") }
  static deadStatic(): void { Console.info("dead-static-method") }
  live(): Int { return 7 }
}

const value = new Value()
Console.info(pick(1), value.live())
"#;
    let ir = emit_single(source);

    let pick_definitions = ir.matches("define internal i64 @\"tsp_fn_pick\"").count();
    assert_eq!(
        pick_definitions, 1,
        "only the matched overload may be emitted:\n{ir}"
    );
    assert!(
        !ir.contains("unmatched-overload"),
        "unmatched overload body must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("tsp_fn_Value$deadPrivate") && !ir.contains("dead-private-method"),
        "dead private class method must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("tsp_fn_Value$static$deadStatic") && !ir.contains("dead-static-method"),
        "dead static class method must be pruned:\n{ir}"
    );
    assert!(
        ir.contains("tsp_fn_Value$live"),
        "used class method must be retained:\n{ir}"
    );

    if let Some(output) = run_native(&ir) {
        assert_output(&output, "1 7\n");
    }
}

#[test]
fn single_file_retains_unused_trap_prone_statement_at_runtime() {
    let source = r#"import { Console } from "std/process"

const items = [1, 2, 3]
const outOfBounds = items[10]
Console.info("unreachable")
"#;
    let ir = emit_single(source);

    assert!(
        main_function_body(&ir).contains("call i64 @tsp_array_index("),
        "trap-prone statement must be retained in @tsp_main:\n{ir}"
    );

    let Some(output) = run_native(&ir) else {
        return;
    };
    let stdout = normalize_stdout(&output.stdout);
    assert!(
        !output.status.success(),
        "retained out-of-bounds read should trap\nstdout:\n{stdout}"
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout.contains("Trap"),
        "expected trap diagnostic on stdout, got:\n{stdout}"
    );
}

#[test]
fn multi_file_prunes_pure_dead_modules_and_unused_exports() {
    let ir = emit_project_ir(
        &[
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { usedExportMarker, unusedExportMarker } from "./lib"
import { deadModuleMarker } from "./dead"
Console.info("main", usedExportMarker())
"#,
            ),
            (
                "lib.tsp",
                r#"export function usedExportMarker(): string { return "used-value-marker" }
export function unusedExportMarker(): string { return "unused-export-marker" }
"#,
            ),
            (
                "dead.tsp",
                r#"export function deadModuleMarker(): string { return "dead-module-marker" }
"#,
            ),
        ],
        "main.tsp",
    );

    assert!(
        ir.contains("usedExportMarker") && ir.contains("used-value-marker"),
        "used export must be retained:\n{ir}"
    );
    assert!(
        !ir.contains("unusedExportMarker") && !ir.contains("unused-export-marker"),
        "unused export from a partially imported module must be pruned:\n{ir}"
    );
    assert!(
        !ir.contains("deadModuleMarker") && !ir.contains("dead-module-marker"),
        "pure dead module must not reach LLVM IR:\n{ir}"
    );

    if let Some(output) = run_native(&ir) {
        assert_output(&output, "main used-value-marker\n");
    }
}

#[test]
fn multi_file_keeps_side_effect_imports_and_their_initialization() {
    let ir = emit_project_ir(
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
export function unusedInitMarker(): string { return "unused-init-marker" }
Console.info("init-side-effect")
"#,
            ),
        ],
        "main.tsp",
    );

    assert!(
        ir.contains("init-side-effect"),
        "side-effect import initialization must be retained:\n{ir}"
    );
    assert!(
        !ir.contains("unusedInitMarker") && !ir.contains("unused-init-marker"),
        "unused exports of a side-effect module must still be pruned:\n{ir}"
    );

    if let Some(output) = run_native(&ir) {
        assert_output(&output, "init-side-effect\nmain\n");
    }
}
