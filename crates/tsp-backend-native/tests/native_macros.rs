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
  body.statements.push(quote { Console.info("injected"); })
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
  Console.info("kept")
}

@Removed
export function dropped(): void {
  Console.info("dropped")
}

@AsyncTraced
export function keptAsync(): void {
  Console.info("kept async")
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
  body.statements.push(quote { Console.info("injected by macro module"); })
}
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { CrossModule } from "./macros"

@CrossModule
export function run(): void {
  Console.info("cross module ok")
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
    let mut expected = String::new();
    for _ in 0..3 {
        for index in 0..10 {
            expected.push_str(&format!("{index}\n"));
        }
    }
    assert_native_stdout(source, &expected);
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
fn compiles_full_stdlib_and_async_macros_into_a_runnable_native_binary() {
    assert_native_stdout(FULL_STDLIB_MACRO_SOURCE, FULL_STDLIB_MACRO_OUTPUT);
}

#[test]
fn compiles_macros_calling_cross_module_functions_into_a_runnable_native_binary() {
    assert_native_project_stdout(
        &[
            (
                "helpers.tsp",
                r#"export function crossModuleHelper(value: Int): Int {
  return value * 2 + 3
}

export function crossModuleLabel(text: String): String {
  return "[" + text + "]"
}
"#,
            ),
            (
                "macros.tsp",
                r#"import { FunctionDeclaration, StringLiteral, type Statement } from "std/ast"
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
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { CrossModuleInject } from "./macros"

@CrossModuleInject
export function run(): void {
}

run()
Console.info("runtime-ok")
"#,
            ),
        ],
        "main.tsp",
        "[v=11]\nruntime-ok\n",
    );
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

    let ir = emit_module(source, Path::new("in-memory-tree-shake-macro.tsp"))
        .expect("native emission should succeed");

    for pruned in ["macroOnlyHelper", "MacroOnlyClass"] {
        assert!(
            !ir.contains(pruned),
            "{pruned} is only used by compile-time macros and should be tree-shaken:\n{ir}"
        );
    }
    assert!(
        ir.contains("tsp_fn_run"),
        "the runtime entry should be kept:\n{ir}"
    );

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
    assert_eq!(
        normalize_stdout(&output.stdout),
        "3.14|4.0|1,2,3|2|1|105|c|1704067200000|hi|1,2\n"
    );
}
