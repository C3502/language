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
  const injected: Statement = quote { Console.info("injected") }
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
  Console.info("annotated body")
}

@Remove
export function removed(): void {
  Console.info("never printed")
}

@AsyncReport
export function asyncAnnotated(): void {
  Console.info("async body")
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
        javascript.contains(r#"Console.info("annotated body");"#),
        "the macro target was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.info("injected");"#),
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
  const injected: Statement = quote { Console.info("injected by the macro module") }
  target.getBody().statements.push(injected)
}
"#;
    let main = r#"import { Report } from "./macros"
import { Console } from "std/process"

@Report
export function annotated(): void {
  Console.info("cross module body")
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
  Console.info(helper())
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
      Console.info(${StringLiteral.create(String(i))})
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
  Console.info("original")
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

/// A single-file project whose sync and async macros exercise the whole
/// standard library at compile time and emit runtime code that also calls
/// the standard library.
const FULL_STDLIB_MACRO_SOURCE: &str = r##"import { FunctionDeclaration, StringLiteral, type Statement } from "std/ast"
import { Error } from "std"
import { Console, Process } from "std/process"
import { Array, Iterator, Map, Set } from "std/collections"
import { absolute, floor, getPi, squareRoot } from "std/math"
import { Date, Month } from "std/time"
import { Base64, Json, JsonValue, TextEncoding } from "std/encoding"
import { Promise, Timer } from "std/async"

function helper(value: Int): Int {
  return value * 3 + 1
}

class Formatter {
  constructor(public prefix: String) {}

  format(value: Int): String {
    return this.prefix + value.toString()
  }
}

function makeClosure(tag: String): (Int) => String {
  return (value: Int): String => tag + value.toString()
}

macro SyncExpand(target: FunctionDeclaration): void {
  Console.info((1.233).toFixed(2))
  const numbers: Array<Int> = [3, 1, 2]
  numbers.sort()
  const table: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]])
  const unique: Set<Int> = new Set<Int>([1, 2, 2, 3])
  const iterated: Array<Int> = Iterator.from(numbers.iterator()).toArray()
  const closure = makeClosure("closure:")
  const formatter = new Formatter("class:")
  const processOk = Process.getCurrentProcess().getCurrentWorkingDirectory().length > 0
  const summary: String =
    getPi().toFixed(2) + "|" + squareRoot(16.0).toFixed(1) + "|" + floor(2.9).toFixed(1) + "|" + absolute(-4).toString()
    + "|" + iterated.join(",") + "|" + (table.get("b") ?? 0).toString() + "|" + unique.size.toString()
    + "|" + formatter.format(helper(4)) + "|" + closure(7) + "|" + processOk.toString()
  const injected: Statement = quote {
    {
      Console.info(${StringLiteral.create(summary)})
      const runtimeNumbers: Array<Int> = [3, 1, 2]
      runtimeNumbers.sort()
      const runtimeTable: Map<String, Int> = new Map<String, Int>([["k", 9]])
      const runtimeUnique: Set<Int> = new Set<Int>([4, 4, 5])
      const runtimeFormatter = new Formatter("rt:")
      Console.info("runtime-sync:" + runtimeNumbers.join(",") + ":" + (runtimeTable.get("k") ?? 0).toString() + ":" + runtimeUnique.size.toString())
      Console.info("runtime-math:" + getPi().toFixed(2) + ":" + squareRoot(9.0).toFixed(1) + ":" + absolute(-2).toString())
      Console.info("runtime-helper:" + helper(5).toString() + ":" + runtimeFormatter.format(7) + ":" + makeClosure("cl:")(8))
    }
  }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}

async macro AsyncExpand(target: FunctionDeclaration): Promise<void, Error> {
  const created = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, 0)
  const parsed = await Json.parse("[\"tsp\",2]")
  const parsedSummary: String = match (parsed) {
    JsonValue.Array(items) => match (items[0]) {
      JsonValue.String(text) => text,
      _ => "?",
    },
    _ => "?",
  }
  let invalidMessage = ""
  try {
    await Json.parse("{")
  } catch (error) {
    invalidMessage = error.message
  }
  const encoded = Base64.encode(TextEncoding.encode("hello"))
  const decoded = await TextEncoding.decode(await Base64.decode(encoded))
  const all = await Promise.all([Promise.resolve(1), Promise.resolve(2)])
  await Timer.sleep(0)
  const summary = created.toIsoString() + "|" + parsedSummary + "|" + decoded + "|" + all.join(",") + "|" + invalidMessage
  const injected: Statement = quote {
    {
      const resolved = await Promise.all([Promise.resolve(10), Promise.resolve(20)])
      await Timer.sleep(0)
      Console.info(${StringLiteral.create(summary)})
      Console.info("runtime-async:" + resolved.join(",") + ":" + Base64.encode(TextEncoding.encode("ok")))
      const parsedRuntime = await Json.parse("[\"rt\",1]")
      const runtimeName: String = match (parsedRuntime) {
        JsonValue.Array(items) => match (items[0]) {
          JsonValue.String(text) => text,
          _ => "?",
        },
        _ => "?",
      }
      Console.info("runtime-json:" + runtimeName + ":" + (await Date.create(2024, Month.January, 2, 3, 4, 5, 6, 0)).toIsoString())
    }
  }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}

@SyncExpand
function syncTarget(): void {
}

@AsyncExpand
async function asyncTarget(): Promise<void, Error> {
}

syncTarget()
await asyncTarget()
"##;

const FULL_STDLIB_MACRO_OUTPUT: &str = "\
3.14|4.0|2.0|4|1,2,3|2|3|class:13|closure:7|true\n\
runtime-sync:1,2,3:9:2\n\
runtime-math:3.14:3.0:2\n\
runtime-helper:16:rt:7:cl:8\n\
2024-02-29T12:34:56.789Z|tsp|hello|1,2|invalid JSON\n\
runtime-async:10,20:b2s=\n\
runtime-json:rt:2024-01-02T03:04:05.006Z\n";

#[test]
fn runs_full_stdlib_and_async_macros() {
    let javascript = emit_module(
        FULL_STDLIB_MACRO_SOURCE,
        Path::new("full-stdlib-macros.tsp"),
    )
    .expect("emission should succeed");

    for expected in [
        "runtime-sync:",
        "runtime-math:",
        "runtime-helper:",
        "runtime-async:",
        "runtime-json:",
    ] {
        assert!(
            javascript.contains(expected),
            "the macro-generated runtime code should contain {expected}:\n{javascript}"
        );
    }
    assert_node_stdout(&javascript, FULL_STDLIB_MACRO_OUTPUT);
}

#[test]
fn runs_macros_that_call_cross_module_functions() {
    let helpers = r##"export function crossModuleHelper(value: Int): Int {
  return value * 2 + 3
}

export function crossModuleLabel(text: String): String {
  return "[" + text + "]"
}
"##;
    let macros = r##"import { FunctionDeclaration, StringLiteral, type Statement } from "std/ast"
import { Console } from "std/process"
import { crossModuleHelper, crossModuleLabel } from "./helpers"

export macro CrossModuleInject(target: FunctionDeclaration): void {
  const computed = crossModuleLabel("v=" + crossModuleHelper(4).toString())
  Console.info("macro:" + computed)
  const injected: Statement = quote { Console.info(${StringLiteral.create(computed)}) }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}
"##;
    let main = r##"import { Console } from "std/process"
import { CrossModuleInject } from "./macros"

@CrossModuleInject
export function run(): void {
}

run()
Console.info("runtime-ok")
"##;
    let root = write_project(
        "cross-module-functions",
        &[
            ("helpers.tsp", helpers),
            ("macros.tsp", macros),
            ("main.tsp", main),
        ],
    );

    let javascript = emit_project(&root, "main.tsp").expect("project emission should succeed");
    let _ = std::fs::remove_dir_all(&root);

    for pruned in ["crossModuleHelper", "crossModuleLabel", "CrossModuleInject"] {
        assert!(
            !javascript.contains(pruned),
            "{pruned} should have been tree-shaken from the generated JavaScript:\n{javascript}"
        );
    }
    assert_node_stdout(&javascript, "[v=11]\nruntime-ok\n");
}

#[test]
fn tree_shakes_imports_and_helpers_used_only_by_macros() {
    let source = r##"import { FunctionDeclaration, StringLiteral, type Statement } from "std/ast"
import { Error } from "std"
import { Console } from "std/process"
import { Array, Iterator, Map, Set } from "std/collections"
import { getPi, squareRoot } from "std/math"
import { Date, Month } from "std/time"
import { Base64, Json, TextEncoding } from "std/encoding"
import { Promise, Timer } from "std/async"

function macroOnlyHelper(value: Int): Int {
  return value + 100
}

class MacroOnlyClass {
  constructor(public tag: String) {}

  render(): String {
    return this.tag
  }
}

async macro Inject(target: FunctionDeclaration): Promise<void, Error> {
  const numbers: Array<Int> = [3, 1, 2]
  numbers.sort()
  const table: Map<String, Int> = new Map<String, Int>([["a", 1]])
  const unique: Set<Int> = new Set<Int>([1, 2, 2])
  const iterated: Array<Int> = Iterator.from(numbers.iterator()).toArray()
  const created = await Date.create(2024, Month.January, 1, 0, 0, 0, 0, 0)
  const parsed = await Json.parse("\"x\"")
  const encoded = Base64.encode(TextEncoding.encode("hi"))
  const decoded = await TextEncoding.decode(await Base64.decode(encoded))
  const all = await Promise.all([Promise.resolve(1), Promise.resolve(2)])
  await Timer.sleep(0)
  const computed = getPi().toFixed(2) + "|" + squareRoot(16.0).toFixed(1) + "|" + iterated.join(",") + "|" + unique.size.toString() + "|" + (table.get("a") ?? 0).toString() + "|" + macroOnlyHelper(5).toString() + "|" + new MacroOnlyClass("c").render() + "|" + created.getTimestamp().toString() + "|" + decoded + "|" + all.join(",")
  const injected: Statement = quote {
    Console.info(${StringLiteral.create(computed)})
  }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}

@Inject
function run(): void {
}

run()
"##;

    let javascript = emit_module(source, Path::new("macro-only-tree-shaking.tsp"))
        .expect("emission should succeed");

    for pruned in [
        "macroOnlyHelper",
        "MacroOnlyClass",
        "getPi",
        "squareRoot",
        "TextEncoding",
        "Base64",
        "Json",
        "Date",
        "Month",
        "Timer",
        "Promise",
        "Iterator",
        "std/math",
        "std/time",
        "std/collections",
        "std/encoding",
        "std/async",
    ] {
        assert!(
            !javascript.contains(pruned),
            "{pruned} is only used by compile-time macros and should be tree-shaken:\n{javascript}"
        );
    }
    assert!(
        javascript.contains("Console.info("),
        "the runtime statement should be kept:\n{javascript}"
    );
    assert_node_stdout(
        &javascript,
        "3.14|4.0|1,2,3|2|1|105|c|1704067200000|hi|1,2\n",
    );
}
