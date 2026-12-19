//! JavaScript backend coverage for compile-time macros and for the
//! compile-time-only standard library modules `std/ast` and `std/types`.

use std::path::{Path, PathBuf};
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
        "tsp-backend-js-macro-{}-{unique}-{sequence}.mjs",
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

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(stdout.replace("\r\n", "\n"), expected);
}

/// Writes a temporary project directory and returns its path.
fn write_project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tsp-backend-js-macro-{name}-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    std::fs::create_dir_all(&root).expect("should create the temporary project");
    for (relative, content) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("should create the project directory");
        }
        std::fs::write(&path, content).expect("should write the project file");
    }
    root
}

/// The single file source that exercises every compile-time macro feature the
/// JavaScript backend has to support.
const SINGLE_FILE_SOURCE: &str = r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import { type Statement } from "std/ast"
import { Console } from "std/process"

export macro Report(target: FunctionDeclaration): void {
  const context = useMacroContext()
  const identifier = Identifier.create("annotated")
  for (let i: Int = 0; i < 3; i++) {
    if (i >= 0) {
      context.report(Diagnostic.create("macro ran " + identifier.getName(), DiagnosticSeverity.Info))
    }
  }
  const injected: Statement = quote { Console.log("injected") }
  target.getBody().statements.push(injected)
}

export macro Remove(target: FunctionDeclaration) {
  return []
}

export async macro AsyncReport(target: FunctionDeclaration) {
  const context = useMacroContext()
  context.report(Diagnostic.create("async macro ran", DiagnosticSeverity.Info))
}

@Report
export function annotated(): void {
  Console.log("annotated body")
}

@Remove
export function removed(): void {
  Console.log("never printed")
}

@AsyncReport
export function asyncAnnotated(): void {
  Console.log("async body")
}

annotated()
asyncAnnotated()
"#;

#[test]
fn erases_compile_time_standard_library_imports() {
    let javascript =
        emit_module(SINGLE_FILE_SOURCE, Path::new("macro.tsp")).expect("emission should succeed");

    for erased in [
        "std/ast",
        "std/types",
        "useMacroContext",
        "DiagnosticSeverity",
        "Identifier",
        "macro ",
        "Report",
        "AsyncReport",
    ] {
        assert!(
            !javascript.contains(erased),
            "{erased} should have been erased:\n{javascript}"
        );
    }
    assert!(
        javascript.contains(r#"Console.log("annotated body");"#),
        "the macro target was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.log("injected");"#),
        "the in-place mutation was dropped:\n{javascript}"
    );
    assert!(
        !javascript.contains("never printed"),
        "the removed target survived:\n{javascript}"
    );
}

#[test]
fn erases_every_shape_of_compile_time_standard_library_import() {
    let source = r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import * as ast from "std/ast"
import type { Awaitable, Disposable } from "std/types"
import { type Optional } from "std/types"

export const value: Int = 1
"#;
    let javascript = emit_module(source, Path::new("compile-time-imports.tsp"))
        .expect("emission should succeed");

    for erased in [
        "std/ast",
        "std/types",
        "useMacroContext",
        "DiagnosticSeverity",
        "ast",
        "Awaitable",
        "Disposable",
        "Optional",
    ] {
        assert!(
            !javascript.contains(erased),
            "{erased} should have been erased:\n{javascript}"
        );
    }
    assert!(
        javascript.contains("export const value = 1n;"),
        "the runtime statement was dropped:\n{javascript}"
    );
}

#[test]
fn erases_operator_protocol_imports_that_only_name_interfaces() {
    let source = r#"import { Addition, type Equatable } from "std/operator"

const value: Int = 1
"#;
    let javascript =
        emit_module(source, Path::new("operator-protocols.tsp")).expect("emission should succeed");

    assert!(
        !javascript.contains("Addition"),
        "the protocol interface import was not erased:\n{javascript}"
    );
    assert!(
        !javascript.contains("Equatable"),
        "the protocol type import was not erased:\n{javascript}"
    );
}

#[test]
fn runs_a_macro_expanded_single_file_module() {
    let javascript =
        emit_module(SINGLE_FILE_SOURCE, Path::new("macro.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "annotated body\ninjected\nasync body\n");
}

#[test]
fn runs_a_project_that_imports_a_macro_from_another_module() {
    let macros = r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import { type Statement } from "std/ast"

export macro Report(target: FunctionDeclaration): void {
  const context = useMacroContext()
  const identifier = Identifier.create("cross-module")
  context.report(Diagnostic.create("macro ran " + identifier.getName(), DiagnosticSeverity.Info))
  const injected: Statement = quote { Console.log("injected by the macro module") }
  target.getBody().statements.push(injected)
}
"#;
    let main = r#"import { Report } from "./macros"
import { Console } from "std/process"

@Report
export function annotated(): void {
  Console.log("cross module body")
}

annotated()
"#;
    let root = write_project(
        "cross-module",
        &[("macros.tsp", macros), ("main.tsp", main)],
    );

    let javascript = emit_project(&root, "main.tsp").expect("project emission should succeed");
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        !javascript.contains("std/ast"),
        "the compile-time import was not erased:\n{javascript}"
    );
    assert!(
        !javascript.contains("Report"),
        "the macro binding was not erased:\n{javascript}"
    );
    assert!(
        !javascript.contains("useMacroContext"),
        "the compile-time binding was not erased:\n{javascript}"
    );
    assert_node_stdout(
        &javascript,
        "cross module body\ninjected by the macro module\n",
    );
}

#[test]
fn keeps_only_the_runtime_bindings_of_a_mixed_module() {
    let mixed = r#"import { useMacroContext, type FunctionDeclaration } from "std/ast"

export macro Report(target: FunctionDeclaration): void {
  const context = useMacroContext()
}

export function helper(): String {
  return "helper"
}
"#;
    let main = r#"import { Report, helper } from "./mixed"
import { Console } from "std/process"

@Report
export function annotated(): void {
  Console.log(helper())
}

annotated()
"#;
    let root = write_project("mixed-module", &[("mixed.tsp", mixed), ("main.tsp", main)]);

    let javascript = emit_project(&root, "main.tsp").expect("project emission should succeed");
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        !javascript.contains("Report"),
        "the macro binding was not erased:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"const helper = __tsp_module_0["helper"];"#),
        "the runtime binding was dropped:\n{javascript}"
    );
    assert_node_stdout(&javascript, "helper\n");
}

#[test]
fn runs_spread_statement_interpolations_after_asi_line_breaks() {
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
    let javascript = emit_module(source, Path::new("asi-spread-statements.tsp"))
        .expect("emission should succeed");
    let mut expected = String::new();
    for _ in 0..3 {
        for index in 0..10 {
            expected.push_str(&format!("{index}\n"));
        }
    }
    assert_node_stdout(&javascript, &expected);
}
