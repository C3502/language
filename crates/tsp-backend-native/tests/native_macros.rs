//! Native backend coverage for compile-time macros and for the
//! compile-time-only standard library modules (`std/ast`, `std/types`).
//!
//! The specification (1.13.4 / 1.13.5) states that macros execute at compile
//! time only, that importing a macro must not trigger a runtime module
//! initialisation, and that `std/ast` / `std/types` are pure compile-time
//! modules. These tests pin that behaviour down for the native backend.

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
        "tsp-backend-native-macros-{}-{unique}-{sequence}",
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

fn assert_native_stdout(source: &str, expected: &str) {
    let assembly = emit_module(source, Path::new("in-memory-macro-test.tsp")).unwrap();
    let Some(output) = run_native(&assembly) else {
        return;
    };

    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(normalize_stdout(&output.stdout), expected);
}

fn assert_native_project_stdout(files: &[(&str, &str)], entry: &str, expected: &str) {
    static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let seq = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tsp-native-macro-project-{}-{unique}-{seq}",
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

    let ir = emit_project(&root, entry).unwrap();
    let _ = std::fs::remove_dir_all(&root);

    let Some(output) = run_native(&ir) else {
        return;
    };
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(normalize_stdout(&output.stdout), expected);
}

/// `std/ast` and `std/types` are compile-time-only modules: importing them
/// must be erased instead of producing a `backend-unsupported` diagnostic,
/// and the macros they support must run at compile time only.
#[test]
fn compiles_std_ast_macros_into_a_runnable_native_binary() {
    let source = r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import type { Optional } from "std/types"
import { Console } from "std/process"

export macro Traced(target: FunctionDeclaration): void {
  const ctx = useMacroContext()
  ctx.report(Diagnostic.create("macro ran", DiagnosticSeverity.Info, "tsp-native-macro"))
  for (let i: Int = 0; i < 3; i++) {
    const id = Identifier.create("traced")
  }
  const body = target.getBody()
  body.statements.push(quote { Console.log("injected"); })
}

export macro Removed(target: FunctionDeclaration): FunctionDeclaration[] {
  return []
}

export async macro AsyncTraced(target: FunctionDeclaration): Promise<void> {
  const ctx = useMacroContext()
  ctx.report(Diagnostic.create("async macro ran", DiagnosticSeverity.Info, "tsp-native-async"))
}

@Traced
export function kept(): void {
  Console.log("kept")
}

@Removed
export function dropped(): void {
  Console.log("dropped")
}

@AsyncTraced
export function keptAsync(): void {
  Console.log("kept async")
}

kept()
keptAsync()
"#;

    assert_native_stdout(
        source,
        "kept
injected
kept async
",
    );
}

/// Importing a macro from another module must not turn that module into a
/// runtime initialisation dependency, and the macro must still expand.
#[test]
fn compiles_cross_module_macro_imports_into_a_runnable_native_binary() {
    assert_native_project_stdout(
        &[
            (
                "macros.tsp",
                r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

export macro CrossModule(target: FunctionDeclaration): void {
  const ctx = useMacroContext()
  ctx.report(Diagnostic.create("cross module macro", DiagnosticSeverity.Info, "tsp-native-cross"))
  for (let i: Int = 0; i < 3; i++) {
    const id = Identifier.create("cross")
  }
  const body = target.getBody()
  body.statements.push(quote { Console.log("injected by macro module"); })
}
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { CrossModule } from "./macros"

@CrossModule
export function run(): void {
  Console.log("cross module ok")
}

run()
"#,
            ),
        ],
        "main.tsp",
        "cross module ok\ninjected by macro module\n",
    );
}

#[test]
fn compiles_spread_statement_interpolations_after_asi_line_breaks() {
    let source = r#"import type { ExpressionStatement, FunctionDeclaration } from "std/ast"
import { Identifier, StringLiteral } from "std/ast"
import { Console } from "std/process"

export macro GenerateStatements(target: FunctionDeclaration) {
  const id = Identifier.create("value")
  const statements: ExpressionStatement[] = []
  for (let i: Int = 0; i < 10; i++) {
    const statement: ExpressionStatement = quote {
      Console.log(${StringLiteral.create(String(i))})
    }
    statements.push(statement)
  }
  return quote {
    export function generated() {
      const ${id} = '11'
      ${...statements}
      if (true) {
        ${...statements}
      }
      for (let i = 0; i < 1; i++) {
        ${...statements}
      }
    }
  }
}

@GenerateStatements
export function original() {
  Console.log("original")
}

generated()
"#;
    let mut expected = String::new();
    for _ in 0..3 {
        for index in 0..10 {
            expected.push_str(&format!("{index}\n"));
        }
    }
    assert_native_stdout(source, &expected);
}
