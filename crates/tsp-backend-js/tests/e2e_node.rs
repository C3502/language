//! End-to-end tests for the JavaScript backend.
//!
//! Every test compiles real TSP source through semantic analysis, Core IR
//! lowering, and JavaScript emission, then runs the generated ES module with
//! the real `node` binary and checks its observable behavior.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use tsp_sema::{MemoryFs, SemanticModel};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// Result of executing a generated ES module with Node.js.
struct NodeRun {
    success: bool,
    stdout: String,
    stderr: String,
}

impl NodeRun {
    fn stdout_lines(&self) -> Vec<&str> {
        self.stdout.lines().collect()
    }
}

/// Returns a unique temporary path with `extension` under the OS temp dir.
fn unique_temp_path(stem: &str, extension: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "tsp-js-e2e-{}-{id}-{stem}.{extension}",
        std::process::id()
    ))
}

fn assert_model_clean(model: &SemanticModel) {
    assert!(
        !model.has_errors(),
        "unexpected semantic errors: {:#?}",
        model.diagnostics()
    );
}

/// Compiles one TSP source file into an ES module.
fn compile_source(source: &str) -> String {
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert_model_clean(&model);
    let output = tsp_backend_js::compile_model(&model);
    assert!(
        !output.diagnostics.has_errors(),
        "unexpected lowering errors: {:#?}",
        output.diagnostics
    );
    output.code
}

/// Compiles a TSP source string and runs the emitted module with Node.js.
fn run_source(source: &str) -> NodeRun {
    run_js(&compile_source(source))
}

fn run_js(code: &str) -> NodeRun {
    let path = unique_temp_path("program", "mjs");
    fs::write(&path, code).expect("failed to write generated module");
    let output = Command::new("node")
        .arg(&path)
        .output()
        .expect("failed to execute node; is Node.js installed?");
    let _ = fs::remove_file(&path);
    NodeRun {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Compiles a multi-module in-memory project and runs it with Node.js.
fn run_memory_project(entry: &str, files: &[(&str, &str)]) -> NodeRun {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    let model = SemanticModel::analyze_project(entry, &fs);
    assert_model_clean(&model);
    let output = tsp_backend_js::compile_model(&model);
    assert!(
        !output.diagnostics.has_errors(),
        "unexpected lowering errors: {:#?}",
        output.diagnostics
    );
    run_js(&output.code)
}

/// Returns the workspace root so CLI tests can invoke `cargo run`.
fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("workspace root")
}

/// Runs the `tsp` CLI through `cargo run` from the workspace root.
fn run_cli(args: &[&str]) -> Output {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    Command::new(cargo)
        .current_dir(workspace_root())
        .args(["run", "-q", "-p", "tsp-cli", "--"])
        .args(args)
        .output()
        .expect("failed to execute cargo run for tsp-cli")
}

// ----------------------------------------------------------------------
// 1. Integer and float arithmetic
// ----------------------------------------------------------------------

#[test]
fn int_arithmetic_truncates_toward_zero_and_float_uses_ieee754() {
    let run = run_source(
        r#"
import { Console } from "std/process";

function half(): Int { return 7 / 2; }
function negativeHalf(): Int { return -7 / 2; }
function remainder(): Int { return 7 % 2; }
function shifted(): Int { return 1 << 3; }
function masked(): Int { return 255 & 15; }
function sum(): Float { return 1.5 + 2.25; }
function quotient(): Float { return 1.0 / 4.0; }
function infinity(): Float { return 1.0 / 0.0; }
function nanValue(): Float { return 0.0 / 0.0; }

Console.info(half().toString());
Console.info(negativeHalf().toString());
Console.info(remainder().toString());
Console.info(shifted().toString());
Console.info(masked().toString());
Console.info(sum().toString() + "|" + sum().toFixed(2));
Console.info(quotient().toString());
Console.info(infinity().toString());
Console.info(nanValue().toString());
Console.info(Int.getMaxValue().toString());
Console.info(Int.getMinValue().toString());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "3",
            "-3",
            "1",
            "8",
            "15",
            "3.75|3.75",
            "0.25",
            "Infinity",
            "NaN",
            "9223372036854775807",
            "-9223372036854775808",
        ]
    );
}

// ----------------------------------------------------------------------
// Macro declarations are compile-time only
// ----------------------------------------------------------------------

#[test]
fn macro_functions_are_not_emitted_to_javascript() {
    let source = r#"
import { Console } from "std/process";

macro greet(name: String): String {
  return name;
}

function answer(): Int {
  return 42;
}

Console.info(answer().toString());
"#;

    let model = SemanticModel::analyze_file("main.tsp", source);
    assert_model_clean(&model);
    let program = tsp_ir::lower_program(&model);
    assert!(
        program
            .functions
            .iter()
            .any(|function| function.name == "greet" && function.is_macro),
        "macro function should be marked as macro"
    );
    let output = tsp_backend_js::emit_program(&program);
    assert!(
        !output.diagnostics.has_errors(),
        "unexpected lowering errors: {:#?}",
        output.diagnostics
    );
    assert!(!output.code.contains("macro_greet"), "{}", output.code);
    assert!(!output.code.contains("function greet"), "{}", output.code);
    assert!(output.code.contains("function answer"), "{}", output.code);

    let run = run_js(&output.code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["42"]);
}

// ----------------------------------------------------------------------
// 2. Static overloads
// ----------------------------------------------------------------------

#[test]
fn overloaded_functions_dispatch_by_static_argument_type() {
    let run = run_source(
        r#"
import { Console } from "std/process";

function format(value: Int): String {
  return "int:" + value.toString();
}

function format(value: String): String {
  return "str:" + value;
}

function run(): String {
  return format(7) + "|" + format("x");
}

Console.info(run());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout, "int:7|str:x\n");
}

// ----------------------------------------------------------------------

#[test]
fn operator_protocol_addition_calls_user_defined_add() {
    let run = run_source(
        r#"
import { Console } from "std/process";
import type { Addition } from "std/operator";

class Vec2 implements Addition<Vec2, Vec2> {
  x: Int = 0;
  y: Int = 0;

  constructor(x: Int, y: Int) {
    this.x = x;
    this.y = y;
  }

  add(operand: Vec2): Vec2 {
    return Vec2(this.x + operand.x, this.y + operand.y);
  }
}

function sum(): Vec2 {
  const a = Vec2(1, 2);
  const b = Vec2(3, 4);
  return a + b;
}

function main(): void {
  const c = sum();
  Console.info((c.x * 10 + c.y).toString());
}

main();
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout, "46\n");
}

// ----------------------------------------------------------------------
// 4. Classes, inheritance, interface defaults, stable method binding
// ----------------------------------------------------------------------

#[test]
fn class_inheritance_default_methods_and_stable_method_binding() {
    let run = run_source(
        r#"
import { Console } from "std/process";

interface Greeter {
  greeting(): String { return "hello"; }
  label(): String;
}

class Animal {
  name: String;

  constructor(name: String) {
    this.name = name;
  }

  speak(): String {
    return "woof";
  }
}

class Dog extends Animal implements Greeter {
  constructor(name: String) {
    super(name);
  }

  label(): String {
    return this.name;
  }
}

class Counter {
  value: Int = 0;

  constructor(value: Int) {
    this.value = value;
  }

  inc(): Int {
    this.value = this.value + 1;
    return this.value;
  }
}

function stableBinding(): Boolean {
  const counter = Counter(10);
  return counter.inc === counter.inc;
}

const dog = new Dog("Rex");
Console.info(dog.greeting() + " " + dog.label() + " " + dog.speak());
Console.info("stable=" + stableBinding().toString());
Console.info("inc=" + Counter(41).inc().toString());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["hello Rex woof", "stable=true", "inc=42"]
    );
}

// ----------------------------------------------------------------------
// 5. Tagged enums and match
// ----------------------------------------------------------------------

#[test]
fn tagged_enums_and_match_support_payloads_guards_and_or_patterns() {
    let run = run_source(
        r#"
import { Console } from "std/process";

enum Option { Some(Int), None() }

function unwrap(option: Option): Int {
  return match (option) {
    Option.Some(value) => value + 1,
    Option.None() => -1
  };
}

function small(value: Int): Int {
  return match (value) {
    (1 || 2) => 10,
    _ => 20
  };
}

function guarded(value: Int): Int {
  return match (value) {
    n if (n > 10) => n + 1,
    _ => 0
  };
}

Console.info(unwrap(Option.Some(42)).toString() + "," + unwrap(Option.None()).toString());
Console.info(small(1).toString() + "," + small(2).toString() + "," + small(3).toString());
Console.info(guarded(11).toString() + "," + guarded(5).toString());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["43,-1", "10,10,20", "12,0"]);
}

// ----------------------------------------------------------------------
// 6. `using` disposal
// ----------------------------------------------------------------------

#[test]
fn using_disposes_in_lifo_order_on_normal_exit_and_early_return() {
    let run = run_source(
        r#"
import { Console } from "std/process";

let log: String = "";

class Resource {
  name: String;

  constructor(name: String) {
    this.name = name;
  }

  dispose(): void {
    log = log + this.name;
  }
}

function scoped(): String {
  using first = new Resource("a");
  using second = new Resource("b");
  return "done";
}

function early(): String {
  using first = new Resource("x");
  using second = new Resource("y");
  return "early";
}

function report(): void {
  Console.info(scoped() + ":" + log);
  Console.info(early() + ":" + log);
}

report();
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["done:ba", "early:bayx"]);
}

// ----------------------------------------------------------------------
// 7. Closures and captures
// ----------------------------------------------------------------------

#[test]
fn trailing_closure_and_arrow_capture_outer_bindings() {
    let run = run_source(
        r#"
import { Console } from "std/process";

interface Thunk {
  (): Int;
}

function apply(value: Int, thunk: Thunk): Int {
  return value + thunk();
}

function trailing(): Int {
  const x = 5;
  return apply(10) { x + 1 };
}

function arrow(): Int {
  const x = 7;
  const thunk: Thunk = () => x + 1;
  return thunk();
}

function mutate(): Int {
  let total = 0;
  const bump: Thunk = (): Int => {
    total += 2;
    return total;
  };
  bump();
  return bump();
}

Console.info(trailing().toString() + "," + arrow().toString() + "," + mutate().toString());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout, "16,8,4\n");
}

// ----------------------------------------------------------------------
// 8. Async / await and promises
// ----------------------------------------------------------------------

#[test]
fn async_await_promise_resolution_rejection_and_finally() {
    let run = run_source(
        r#"
import { Promise } from "std/async";
import { Console } from "std/process";
import { Error } from "std";

async function produce(): Promise<Int, never> {
  return 21;
}

async function double(): Promise<Int, never> {
  const value = await produce();
  return value * 2;
}

async function fail(): Promise<Int, Error> {
  return await Promise.reject(new Error("boom"));
}

async function run(): Promise<void, never> {
  const value = await double();
  Console.info("double=" + value.toString());
  const promise = Promise.resolve(5);
  const five = await promise;
  Console.info("five=" + five.toString());
  let log = "";
  try {
    await fail();
    Console.info("not-reached");
  } catch ((e: Error)) {
    log = log + "caught";
  } finally {
    log = log + ":finally";
  }
  Console.info(log);
}

await run();
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["double=42", "five=5", "caught:finally"]
    );
}

// ----------------------------------------------------------------------
// 9. Traps cannot be swallowed by user catch blocks
// ----------------------------------------------------------------------

fn probe_trap(body: &str) -> NodeRun {
    let source = format!(
        r#"
import {{ Console }} from "std/process";
import {{ Promise }} from "std/async";

{body}

async function main(): Promise<void, never> {{
  await Promise.resolve();
  Console.info("before");
  try {{
    const value = probe();
    Console.info("caught" + value.toString());
  }} catch (e) {{
    Console.info("caught");
  }}
  Console.info("after");
}}

await main();
"#
    );
    run_source(&source)
}

#[test]
fn integer_overflow_and_division_by_zero_traps_escape_user_catch() {
    let overflow = probe_trap("function probe(): Int { return 9223372036854775807 + 1; }");
    assert!(!overflow.success, "overflow trap must terminate node");
    assert!(
        overflow.stderr.contains("integer overflow"),
        "{}",
        overflow.stderr
    );
    assert_eq!(overflow.stdout, "before\n");
    assert!(!overflow.stdout.contains("caught"));
    assert!(!overflow.stdout.contains("after"));

    let division = probe_trap("function probe(): Int { const zero = 0; return 1 / zero; }");
    assert!(
        !division.success,
        "division-by-zero trap must terminate node"
    );
    assert!(
        division.stderr.contains("division by zero"),
        "{}",
        division.stderr
    );
    assert_eq!(division.stdout, "before\n");
    assert!(!division.stdout.contains("caught"));

    let min_div_minus_one = probe_trap(
        "function probe(): Int { const minimum = -9223372036854775807 - 1; return minimum / -1; }",
    );
    assert!(
        !min_div_minus_one.success,
        "MIN / -1 trap must terminate node"
    );
    assert!(
        min_div_minus_one.stderr.contains("integer overflow"),
        "{}",
        min_div_minus_one.stderr
    );
    assert_eq!(min_div_minus_one.stdout, "before\n");
}

// ----------------------------------------------------------------------
// 10. Arrays, bounds checks, and for..of
// ----------------------------------------------------------------------

#[test]
fn array_bounds_trap_and_for_of_iteration() {
    let run = run_source(
        r#"
import { Console } from "std/process";
import type { Array } from "std/collections";

function sum(): Int {
  const xs: Array<Int> = [1, 2, 3];
  let total = 0;
  for (const x of xs) {
    total += x;
  }
  return total;
}

function count(): Int {
  const xs: Array<Int> = [1, 2, 3, 4];
  return xs.length;
}

function iterate(): String {
  const xs: Array<Int> = [5, 6];
  let out = "";
  for (const x of xs) {
    out = out + x.toString();
  }
  return out;
}

function lookup(index: Int): Int {
  const xs: Array<Int> = [10, 20];
  return xs[index];
}

function main(): void {
  Console.info("sum=" + sum().toString());
  Console.info("len=" + count().toString());
  Console.info("iter=" + iterate());
  Console.info("first=" + lookup(0).toString());
  Console.info("oob=" + lookup(2).toString());
}

main();
"#,
    );

    assert!(!run.success, "out-of-bounds index must trap");
    assert_eq!(
        run.stdout_lines(),
        vec!["sum=6", "len=4", "iter=56", "first=10"]
    );
    assert!(run.stderr.contains("index out of bounds"), "{}", run.stderr);
}

// ----------------------------------------------------------------------
// 11. Console formatting
// ----------------------------------------------------------------------

#[test]
fn console_output_never_leaks_bigint_suffixes() {
    let run = run_source(
        r#"
import { Console } from "std/process";

const big: Int = 9007199254740993;
Console.info("n=" + big.toString());
Console.info("small=" + (40 + 2).toString());
Console.warn("warn=" + Int.getMinValue().toString());
Console.error("error=" + (6 * 7).toString());
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["n=9007199254740993", "small=42"]);
    assert!(!run.stdout.contains("n\n"));
    assert!(
        run.stderr.contains("warn=-9223372036854775808"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("error=42"), "{}", run.stderr);
}

// ----------------------------------------------------------------------
// 12. Multi-module projects
// ----------------------------------------------------------------------

#[test]
fn multi_module_project_bundles_imports_and_exports() {
    let run = run_memory_project(
        "/project/main.tsp",
        &[
            (
                "/project/main.tsp",
                r#"
import { Console } from "std/process";
import { double, base } from "./util";

Console.info((double(base) + 1).toString());
"#,
            ),
            (
                "/project/util.tsp",
                r#"
import { Console } from "std/process";

Console.info("util-ready");

export const base: Int = 10;

export function double(value: Int): Int {
  return value * 2;
}
"#,
            ),
        ],
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["util-ready", "21"]);
}

// ----------------------------------------------------------------------
// 13. CLI build and run
// ----------------------------------------------------------------------

#[test]
fn tsp_cli_builds_and_runs_programs_and_reports_errors() {
    let dir = unique_temp_path("cli", "dir");
    fs::create_dir_all(&dir).expect("failed to create temp dir");
    let source_path = dir.join("program.tsp");
    let output_path = dir.join("program.mjs");
    fs::write(
        &source_path,
        r#"
import { Console } from "std/process";

function answer(): Int {
  return 40 + 2;
}

Console.info("answer=" + answer().toString());
"#,
    )
    .expect("failed to write TSP source");

    let source = source_path.to_string_lossy().into_owned();
    let output = output_path.to_string_lossy().into_owned();

    let build = run_cli(&["build", &source, "-o", &output]);
    assert!(
        build.status.success(),
        "tsp build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let code = fs::read_to_string(&output_path).expect("tsp build did not write output");
    assert!(code.contains("__tsp_init_module_"), "{code}");
    assert!(code.contains("answer="), "{code}");

    let node = Command::new("node")
        .arg(&output_path)
        .output()
        .expect("failed to run node on built output");
    assert!(
        node.status.success(),
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&node.stdout), "answer=42\n");

    let stdout_build = run_cli(&["build", &source]);
    assert!(stdout_build.status.success());
    assert!(
        String::from_utf8_lossy(&stdout_build.stdout).contains("function answer()"),
        "tsp build without -o should print the module to stdout"
    );

    let run = run_cli(&["run", &source]);
    assert!(
        run.status.success(),
        "tsp run failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "answer=42\n");

    let bad_path = dir.join("broken.tsp");
    fs::write(&bad_path, "function broken(: Int { return 1; }\n").expect("failed to write bad TSP");
    let bad_source = bad_path.to_string_lossy().into_owned();
    let bad_build = run_cli(&["build", &bad_source]);
    assert!(!bad_build.status.success(), "invalid TSP must fail");
    assert!(
        String::from_utf8_lossy(&bad_build.stderr).contains("error"),
        "{}",
        String::from_utf8_lossy(&bad_build.stderr)
    );

    let bad_target = run_cli(&["build", &source, "--target", "wasm"]);
    assert!(!bad_target.status.success(), "unsupported target must fail");
    assert!(
        String::from_utf8_lossy(&bad_target.stderr).contains("unsupported"),
        "{}",
        String::from_utf8_lossy(&bad_target.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn async_generator_function_and_method_emit_async_syntax_and_run() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Generator } from "std/collections"

async function* ticks(): Generator<Int> {
  Console.info("start")
  await Promise.resolve(0)
  Console.info("after-await")
  yield 10
  await Promise.resolve(0)
  yield 20
  Console.info("end")
}

class Counter {
  constructor(private base: Int) {}

  async *range(count: Int): Generator<Int> {
    let i = 0
    while (i < count) {
      await Promise.resolve(0)
      yield this.base + i
      i = i + 1
    }
  }
}

async function main(): Promise<void> {
  const items: Int[] = []
  for await (const x of ticks()) {
    Console.info("got:" + x.toString())
    items.push(x)
  }
  Console.info(items.join(","))
  for await (const x of Counter(5).range(2)) {
    Console.info("range:" + x.toString())
  }
}

main()
"#;

    let code = compile_source(source);
    assert!(
        code.contains("async function* "),
        "generated module must keep `async` on async generators:\n{code}"
    );

    let run = run_js(&code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "start",
            "after-await",
            "got:10",
            "got:20",
            "end",
            "10,20",
            "range:5",
            "range:6"
        ]
    );
}

#[test]
fn utf16_string_semantics_run_under_node() {
    let source = r#"
import { Console } from "std/process"

function main(): void {
  const s: String = "a😀"
  Console.info(s.length.toString())
  Console.info(s.slice(1, 2).length.toString())
  Console.info(s.charAt(1).length.toString())
  Console.info(((s.charCodeAt(1) ?? -1) == 0xD83D).toString())
  Console.info((s.codePointAt(1) ?? -1).toString())

  for (const ch of "a😀b") {
    Console.info("[" + ch + "]:" + ch.length.toString())
  }

  const pair = String.fromCharCode(0xD83D, 0xDE00)
  Console.info((pair.length == 2).toString())
  Console.info((pair === "😀").toString())
  Console.info(pair)

  let long = ""
  let i = 0
  while (i < 200) {
    long = long + String.fromCodePoint(0x10000)
    i = i + 1
  }
  Console.info(long.length.toString())
}

main()
"#;

    let run = run_source(source);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "3", "1", "1", "true", "128512", "[a]:1", "[😀]:2", "[b]:1", "true", "true", "😀",
            "400"
        ]
    );
}

#[test]
fn json_value_parse_stringify_and_rejection_run_under_node() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"
import { Map } from "std/collections"

function describe(value: JsonValue): String {
  return match (value) {
    JsonValue.Null() => "null",
    JsonValue.Boolean(b) => "bool:" + b.toString(),
    JsonValue.Number(n) => "num:" + n.toString(),
    JsonValue.String(s) => "str:" + s,
    JsonValue.Array(items) => "arr:" + items.length.toString(),
    JsonValue.Object(entries) => "obj:" + entries.size.toString()
  }
}

async function main(): Promise<void, Error> {
  const entries = new Map<String, JsonValue>()
  entries.set("count", JsonValue.Number(2.5))
  entries.set("items", JsonValue.Array([JsonValue.Boolean(true), JsonValue.Null()]))
  const root = JsonValue.Object(entries)

  const compact: String = Json.stringify(root)
  Console.info(compact)
  Console.info(Json.stringify(root, 2))

  const parsed: JsonValue = Json.parse(compact)
  Console.info(describe(parsed))
  const reparsed: String = Json.stringify(parsed)
  Console.info(reparsed == compact ? "same" : "different")

  try {
    const bad: JsonValue = Json.parse("nope")
    Console.info("unexpected:" + describe(bad))
  } catch (e) {
    Console.info("rejected:" + e.name + ":" + e.message.startsWith("Json.parse failed:").toString())
  }
}

await main()
"#;

    let run = run_source(source);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout,
        "{\"count\":2.5,\"items\":[true,null]}\n{\n  \"count\": 2.5,\n  \"items\": [\n    true,\n    null\n  ]\n}\nobj:2\nsame\nrejected:Error:true\n"
    );
}

// ----------------------------------------------------------------------
// Class static initialization, escaping, promises, and timers
// ----------------------------------------------------------------------

#[test]
fn class_static_fields_initialize_after_module_globals() {
    let run = run_source(
        r#"
import { Console } from "std/process"

const x: Int = 7

class C {
  public static y: Int = x
  public static a: Int = 1
  public static readonly b: Int = C.a + 1
  private static hidden: Int = 10
  protected static guarded: Int = 20
  static {
    C.a = C.a + C.hidden + C.guarded
  }
}

Console.info("y=" + C.y.toString())
Console.info("a=" + C.a.toString())
Console.info("b=" + C.b.toString())
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["y=7", "a=31", "b=2"]);
}

#[test]
fn class_static_fields_and_blocks_keep_source_order() {
    let run = run_source(
        r#"
import { Console } from "std/process"

class C {
  public static value: Int = 1
  static {
    this.value = this.value + 1
  }
  public static other: Int = this.value + 1
}

Console.info(C.value.toString())
Console.info(C.other.toString())
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["2", "3"]);
}

#[test]
fn module_initializers_follow_source_interleaving() {
    let run = run_source(
        r#"
import { Console } from "std/process"

const a: Int = 2
class C {
  static y: Int = a + 1
}
const b: Int = C.y + 1
Console.info(b.toString())

function log(text: String): void {
  Console.info(text)
  return
}

log("1")
class A {
  static { log("A") }
}
log("2")
class B {
  static { log("B") }
}
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["4", "1", "A", "2", "B"]);
}

#[test]
fn class_static_field_can_read_an_imported_constant() {
    let run = run_memory_project(
        "/project/main.tsp",
        &[
            (
                "/project/dep.tsp",
                r#"
export const importedBase: Int = 41
"#,
            ),
            (
                "/project/main.tsp",
                r#"
import { Console } from "std/process"
import { importedBase } from "./dep"

class Imported {
  public static value: Int = importedBase + 1
}

Console.info(Imported.value.toString())
"#,
            ),
        ],
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["42"]);
}

#[test]
fn nul_escape_never_emits_a_legacy_octal_sequence() {
    let run = run_source(
        r#"
import { Console } from "std/process"

function describe(text: String): String {
  return text.length.toString() + ":" + (text.charCodeAt(0) ?? -1).toString() + (text.length > 1 ? "," + (text.charCodeAt(1) ?? -1).toString() : "")
}

Console.info(describe("\u{0}"))
Console.info(describe("\u0000"))
Console.info(describe("\u00000"))
Console.info(describe("\u00001"))
Console.info(describe("\u00009"))
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["1:0", "1:0", "2:0,48", "2:0,49", "2:0,57"]
    );
}

#[test]
fn tsp_promise_combinators_do_not_mutate_the_host_promise() {
    let code = compile_source(
        r#"
import { Console } from "std/process"
import { Promise, SettleMode } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  const values: Int[] = await Promise.all([Promise.resolve(1), 2])
  Console.info("all=" + values.join(","))
  const first: Int = await Promise.race([Promise.resolve(7), Promise.resolve(9)])
  Console.info("race=" + first.toString())
  const anyValue: Int = await Promise.any([Promise.reject(new Error("nope")), Promise.resolve(5)])
  Console.info("any=" + anyValue.toString())
  const pending = Promise.withResolvers<Int>()
  pending.resolve(11)
  const resolved: Int = await pending.promise
  Console.info("resolvers=" + resolved.toString())
  const settled = await Promise.all([Promise.resolve(1), Promise.resolve(2)], SettleMode.AllSettled)
  Console.info("settled=" + settled.length.toString())
}

await main()
"#,
    );
    let module_path = unique_temp_path("promise-program", "mjs");
    let driver_path = unique_temp_path("promise-driver", "mjs");
    let module_name = module_path
        .file_name()
        .expect("module file name")
        .to_string_lossy()
        .into_owned();
    fs::write(&module_path, code).expect("write generated promise module");
    fs::write(
        &driver_path,
        format!(
            "const originalAll = globalThis.Promise.all;\n\
             const originalAny = globalThis.Promise.any;\n\
             const originalWithResolvers = globalThis.Promise.withResolvers;\n\
             await import(\"./{module_name}\");\n\
             console.log(\"identity=\" + String(originalAll === globalThis.Promise.all && originalAny === globalThis.Promise.any && originalWithResolvers === globalThis.Promise.withResolvers));\n"
        ),
    )
    .expect("write promise driver module");
    let output = Command::new("node")
        .arg(&driver_path)
        .output()
        .expect("execute node promise driver");
    let _ = fs::remove_file(&module_path);
    let _ = fs::remove_file(&driver_path);

    let run = NodeRun {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "all=1,2",
            "race=7",
            "any=5",
            "resolvers=11",
            "settled=2",
            "identity=true"
        ]
    );
}

#[test]
fn tsp_promise_combinators_consume_custom_tsp_iterables() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Promise, SettleMode } from "std/async"
import { Iterable, Iterator, IteratorResult } from "std/collections"
import { Error } from "std"

class ManualIterator implements Iterator<Int, undefined> {
  index: Int = 0

  next(): IteratorResult<Int, undefined> {
    if (this.index < 2) {
      this.index = this.index + 1
      return IteratorResult.Yield(this.index)
    }
    return IteratorResult.Done(undefined)
  }

  iterator(): Iterator<Int, undefined> {
    return this
  }
}

class Manual implements Iterable<Int, undefined> {
  iterator(): Iterator<Int, undefined> {
    return new ManualIterator()
  }
}

class Empty implements Iterable<Int> {
  iterator(): Iterator<Int> {
    const values: Int[] = []
    return values.iterator()
  }
}

async function main(): Promise<void, Error> {
  const all = await Promise.all(new Manual())
  Console.info("all=" + all.join(","))
  const settled = await Promise.all(new Manual(), SettleMode.AllSettled)
  Console.info("settled=" + settled.length.toString())
  const race = await Promise.race(new Manual())
  Console.info("race=" + race.toString())
  const any = await Promise.any(new Manual())
  Console.info("any=" + any.toString())
  const emptyAll = await Promise.all(Empty())
  Console.info("empty-all=" + emptyAll.length.toString())
  const emptySettled = await Promise.all(Empty(), SettleMode.AllSettled)
  Console.info("empty-settled=" + emptySettled.length.toString())
  try {
    await Promise.any(Empty())
    Console.info("empty=unexpected")
  } catch {
    Console.info("empty=rejected")
  }
}

await main()
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "all=1,2",
            "settled=2",
            "race=1",
            "any=1",
            "empty-all=0",
            "empty-settled=0",
            "empty=rejected"
        ]
    );
}

#[test]
fn timer_reset_reuses_delay_and_stays_disposed() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  let fired = 0
  const reused = Timer.timeout(20, (): void => {
    fired = fired + 1
    return
  })
  reused.reset()
  await Timer.sleep(25)
  Console.info("reuse=" + fired.toString())

  const explicit = Timer.timeout(20, (): void => {
    fired = fired + 1
    return
  })
  explicit.reset(5)
  await Timer.sleep(10)
  Console.info("explicit=" + fired.toString())

  const disposed = Timer.timeout(5, (): void => {
    fired = fired + 1
    return
  })
  disposed.dispose()
  disposed.reset()
  await Timer.sleep(10)
  Console.info("disposed=" + fired.toString())
}

await main()
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["reuse=1", "explicit=2", "disposed=2"]
    );
}

#[test]
fn regexp_match_metadata_and_modern_flags_are_exposed() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const plain = /a/
  const hit = plain.exec("😀a")
  Console.info(hit?.index?.toString() ?? "none")
  Console.info(hit?.input ?? "none")
  Console.info(hit?.get(0) ?? "none")

  const named = /(?<word>[a-z]+)/
  const namedHit = named.exec("abc")
  Console.info(namedHit?.groups?.get("word") ?? "none")

  const indexed = /(a)/d
  const indexedHit = indexed.exec("a")
  const range: RegExp.MatchRange = indexedHit?.indices?.get(0) ?? [0, 0]
  Console.info(indexed.hasIndices.toString())
  Console.info(range[0].toString())

  try {
    const unicodeSets = RegExp.parse("[a]", "v")
    Console.info("v=" + unicodeSets.unicodeSets.toString())
  } catch {
    Console.info("v=unsupported")
  }
}

await main()
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["2", "😀a", "a", "abc", "true", "0", "v=true"]
    );
}

#[test]
fn timer_interval_settles_pending_next_when_aborted() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Timer, AbortController, Promise } from "std/async"
import { IteratorResult } from "std/collections"
import { Error } from "std"

function isDone(result: IteratorResult<Int, void>): Boolean {
  return match (result) {
    IteratorResult.Done(_) => true,
    IteratorResult.Yield(_) => false
  }
}

async function main(): Promise<void, Error> {
  const active = new AbortController()
  const iterator = Timer.interval(10000, active.signal).iterator()
  const pending = iterator.next()
  const watchdog = Timer.timeout(500, () => Console.info("watchdog"))
  active.abort()
  const result = await pending
  watchdog.dispose()
  Console.info("pending=" + isDone(result).toString())

  const early = new AbortController()
  early.abort()
  const earlyResult = await Timer.interval(10000, early.signal).iterator().next()
  Console.info("early=" + isDone(earlyResult).toString())
}

await main()
"#,
    );

    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["pending=true", "early=true"]);
}

#[test]
fn timer_sleep_removes_abort_listeners_after_completion_and_abort() {
    let mut code = compile_source(
        r#"
import { Timer, AbortController, Promise, AbortSignal } from "std/async"
import { Error } from "std"

function wait(signal: AbortSignal): Promise<void, Error> {
  return Timer.sleep(1, signal)
}

const placeholder = new AbortController()
"#,
    );
    code.push_str(
        r#"
const listenerController = __tsp_abort_controller_constructor();
for (let i = 0; i < 32; i++) {
  await __tsp_std.Timer.sleep(0, listenerController.signal);
}
console.log("listeners=" + listenerController.signal._listeners.size);
const abortController = __tsp_abort_controller_constructor();
const aborted = __tsp_std.Timer.sleep(10000, abortController.signal).catch(() => "aborted");
abortController.abort();
console.log("abortListeners=" + abortController.signal._listeners.size);
console.log("abort=" + (await aborted));
"#,
    );

    let run = run_js(&code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["listeners=0", "abortListeners=0", "abort=aborted"]
    );
}

#[test]
fn int_count_rejects_non_integer_and_non_finite_values() {
    let mut code = compile_source("const marker: Int = 1\n");
    code.push_str(
        r#"
const invalid = [1.5, NaN, Infinity, -Infinity, "1.5", "1", true, 9007199254740992];
for (const value of invalid) {
  try {
    __tsp_int_count(value, "value");
    console.log("accepted:" + String(value));
  } catch {
    console.log("rejected:" + String(value));
  }
}
console.log("valid=" + __tsp_int_count(3n, "value") + "," + __tsp_int_count(4, "value"));
"#,
    );

    let run = run_js(&code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "rejected:1.5",
            "rejected:NaN",
            "rejected:Infinity",
            "rejected:-Infinity",
            "rejected:1.5",
            "rejected:1",
            "rejected:true",
            "rejected:9007199254740992",
            "valid=3,4"
        ]
    );
}

#[test]
fn super_member_reads_writes_and_compound_assignments_run() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class A {
  x: Int = 0
  constructor(value: Int) { this.x = value }
}
class B extends A {
  constructor() { super(2); super.x = 4; super.x += 2 }
  value(): Int { return super.x }
}
const b = B()
Console.info(b.value().toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["6"]);
}

#[test]
fn async_static_block_emits_valid_javascript() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Timer, Promise } from "std/async"
class A {
  static {
    await Timer.sleep(1)
    Console.info("static")
  }
}
Console.info("done")
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["static", "done"]);
}

#[test]
fn inherited_fields_are_not_reset_after_super_constructor() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class A {
  x: Int = 0
  constructor(value: Int) { this.x = value }
}
class B extends A {
  constructor() { super(10) }
}
Console.info(B().x.toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["10"]);
}

#[test]
fn top_level_using_preserves_initializer_order() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class R { dispose(): void { Console.info("disposed") } }
Console.info("first")
using r = new R()
const x: Int = 42
Console.info(x.toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["first", "42", "disposed"]);
}

#[test]
fn regexp_last_index_keeps_exact_int64_and_resets_out_of_range() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Int, RegExp } from "std"
const re = /a/g
re.lastIndex = Int.getMaxValue()
Console.info(re.lastIndex.toString())
Console.info(re.test("a").toString())
Console.info(re.lastIndex.toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec!["9223372036854775807", "false", "0"]
    );
}

#[test]
fn regexp_match_all_clones_cursor_and_keeps_done_state() {
    let mut code = compile_source(
        r#"
import { Int, RegExp } from "std"
function parse(pattern: String, flags: String): RegExp {
  try {
    return RegExp.parse(pattern, flags)
  } catch (e) {
    return /a/g
  }
}
const re = parse("a", "g")
re.lastIndex = 1
const empty = parse("", "g")
const huge = parse("a", "g")
huge.lastIndex = Int.getMaxValue()
"#,
    );
    code.push_str(
        r#"
function describe(step) {
  return step.tag === 0 ? "yield:" + step.payload[0][0] : "done";
}

RegExp.prototype.matchAll = function(source) {
  return __tsp_regexp_member(this, "matchAll")(source);
};
const all = re.matchAll("abaa");
console.log(describe(all.next()));
console.log("saved=" + String(__tsp_regexp_member(re, "lastIndex")));
console.log(describe(all.next()));
console.log(describe(all.next()));

const emptyAll = empty.matchAll("😀");
let emptyCount = 0;
while (emptyAll.next().tag === 0) emptyCount++;
console.log("empty=" + emptyCount);
console.log("empty-saved=" + String(__tsp_regexp_member(empty, "lastIndex")));

const none = huge.matchAll("aaa");
console.log(describe(none.next()));
console.log("huge-saved=" + String(__tsp_regexp_member(huge, "lastIndex")));
"#,
    );
    let run = run_js(&code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        vec![
            "yield:a",
            "saved=1",
            "yield:a",
            "done",
            "empty=3",
            "empty-saved=0",
            "done",
            "huge-saved=9223372036854775807"
        ]
    );
}

#[test]
fn oversized_timer_is_chunked_and_cancellable() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Timer, Promise } from "std/async"
import { Error } from "std"
async function main(): Promise<void, Error> {
  let fired = false
  const timer = Timer.timeout(2147483648, (): void => { fired = true; return })
  await Timer.sleep(30)
  Console.info(fired.toString())
  Console.info(timer.active.toString())
  Timer.cancel(timer)
  Console.info(timer.active.toString())
}
await main()
"#,
    );
    assert!(run.success, "node failed: {}\n{}", run.stderr, run.stdout);
    assert_eq!(run.stdout_lines(), vec!["false", "true", "false"]);
    assert!(
        !run.stderr.contains("TimeoutOverflowWarning"),
        "{}",
        run.stderr
    );
}

#[test]
fn date_parse_rejects_timeclip_overflow() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Date } from "std/time"
import { Error } from "std"
try {
  Date.parse("+275760-09-14T00:00:00Z")
  Console.info("unexpected")
} catch {
  Console.info("rejected")
}
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["rejected"]);
}

#[test]
fn math_sum_precise_matches_exact_native_rules() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { sumPrecise } from "std/math"
const a: Float[] = [1e20, 1.0, -1e20]
const b: Float[] = [1e308, 1e308, -1e308]
const c: Float[] = [-0.0, -0.0]
Console.info(sumPrecise(a).toString())
Console.info(sumPrecise(b).toString())
Console.info((1.0 / sumPrecise(c)).toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["1", "1e+308", "-Infinity"]);
}

#[test]
fn math_sum_precise_encodes_subnormal_and_special_values() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Float } from "std"
import { sumPrecise } from "std/math"

const tiny = Float.getMinValue()
const largestSubnormal: Float = 2.225073858507201e-308
const smallestNormal: Float = 2.2250738585072014e-308
const empty: Float[] = []
Console.info(sumPrecise([tiny]).toString())
Console.info(sumPrecise([tiny, tiny]).toString())
Console.info(sumPrecise([1e20, tiny, -1e20]).toString())
Console.info(sumPrecise([largestSubnormal]).toString())
Console.info(sumPrecise([largestSubnormal, tiny]).toString())
Console.info(sumPrecise([smallestNormal]).toString())
Console.info(sumPrecise([smallestNormal, -tiny]).toString())
Console.info(sumPrecise([-tiny]).toString())
Console.info(sumPrecise([Float.getNaN(), tiny]).toString())
Console.info(sumPrecise([Float.getPositiveInfinity(), tiny]).toString())
Console.info(sumPrecise([Float.getNegativeInfinity(), tiny]).toString())
Console.info(sumPrecise([Float.getPositiveInfinity(), Float.getNegativeInfinity()]).toString())
Console.info((1.0 / sumPrecise([-0.0])).toString())
Console.info((1.0 / sumPrecise(empty)).toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(
        run.stdout_lines(),
        [
            "5e-324",
            "1e-323",
            "5e-324",
            "2.225073858507201e-308",
            "2.2250738585072014e-308",
            "2.2250738585072014e-308",
            "2.225073858507201e-308",
            "-5e-324",
            "NaN",
            "Infinity",
            "-Infinity",
            "NaN",
            "-Infinity",
            "-Infinity",
        ]
    );
}

#[test]
fn default_imports_named_reexports_and_entry_exports_bind_values() {
    let mut fs = MemoryFs::new();
    fs.add(
        "/project/dep.tsp",
        r#"
export const x: Int = 7
export default 21
"#,
    );
    fs.add(
        "/project/reexport.tsp",
        r#"
export { x as alias } from "./dep"
"#,
    );
    fs.add(
        "/project/main.tsp",
        r#"
import { Console } from "std/process"
import value from "./dep"
import { alias } from "./reexport"
export default value
export { alias }
Console.info((value + alias).toString())
"#,
    );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_model_clean(&model);
    let output = tsp_backend_js::compile_model(&model);
    assert!(
        !output.diagnostics.has_errors(),
        "{:#?}",
        output.diagnostics
    );
    assert!(output.code.contains("export {"), "{}", output.code);
    assert!(output.code.contains("as alias"), "{}", output.code);
    let run = run_js(&output.code);
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["28"]);
}

#[test]
fn static_super_member_access_uses_constructor_prototype_chain() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class A {
  static x: Int = 1
}

class B extends A {
  static read(): Int { return super.x }
  static write(): Int { super.x = 4; return super.x }
}
Console.info(B.read().toString())
Console.info(B.write().toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["1", "4"]);
}

#[test]
fn construct_signature_variables_support_ordinary_and_new_calls() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class C {
  value: Int = 0
  constructor(value: Int) { this.value = value + 10 }
}
interface Ctor { new (value: Int): C }
function take(ctor: Ctor): Int { return ctor(3).value }
const alias: Ctor = C
Console.info(alias(1).value.toString())
Console.info(new alias(2).value.toString())
Console.info(take(C).toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["11", "12", "13"]);
}

#[test]
fn optional_call_and_index_short_circuit_async_arguments() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Promise } from "std/async"
class Receiver { method(value: Int): Int { return value } }
async function side(): Promise<Int, never> { Console.info("side"); return 0 }
async function main(): Promise<void, never> {
  const receiver: Receiver | null = null
  const values: String | null = null
  const methodResult = receiver?.method(await side())
  const indexResult = values?.[await side()]
  Console.info("done")
}
await main()
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["done"]);
}

#[test]
fn runtime_globals_are_not_shadowed_by_user_class_names() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class WeakMap { value(): String { return "safe" } }
Console.info(WeakMap().value())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["safe"]);
}

#[test]
fn optional_constructor_arity_is_used_for_derived_construction() {
    let run = run_source(
        r#"
import { Console } from "std/process"
class Base {
  value: Int = 7
  constructor(x?: Int) {}
}
class Derived extends Base {}
Console.info(Derived().value.toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["7"]);
}

#[test]
fn static_fields_declare_optional_chain_temporaries() {
    let run = run_source(
        r#"
import { Console } from "std/process"
import { Array } from "std/collections"
class MaybeValues {
  static value: Int = maybe?.[0] ?? 0
  static value2: Int = maybeObj?.method() ?? 0
  method(): Int { return 1 }
}
const maybe: Array<Int> | undefined = undefined
const maybeObj: MaybeValues | undefined = undefined
Console.info(MaybeValues.value.toString())
Console.info(MaybeValues.value2.toString())
"#,
    );
    assert!(run.success, "node failed: {}", run.stderr);
    assert_eq!(run.stdout_lines(), vec!["0", "0"]);
}
