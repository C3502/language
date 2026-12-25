//! End-to-end native backend tests.
//!
//! Every program is lowered to Core IR, emitted as C11, compiled with the
//! system `clang` under `-Wall -Wextra -Werror -fsanitize=address,undefined`,
//! and executed as a real native binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_c::{compile_c_to_binary, compile_model_to_c, NativeOptions};
use tsp_diagnostics::render_all;
use tsp_sema::SemanticModel;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "tsp-e2e-{label}-{}-{timestamp}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary directory");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn native_options() -> NativeOptions {
    NativeOptions {
        opt_level: 0,
        sanitize: true,
        use_boehm_gc: Some(false),
    }
}

#[derive(Debug)]
struct RunOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn capture(output: Output) -> RunOutput {
    RunOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn compile_source(source: &str, label: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new(label);
    let model = SemanticModel::analyze_file("main.tsp", source);
    if model.has_errors() {
        let diagnostics = model.diagnostics();
        panic!(
            "semantic errors:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let output = compile_model_to_c(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        panic!(
            "backend diagnostics:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let binary = dir.path.join("program");
    if let Err(error) = compile_c_to_binary(&output.code, &binary, &native_options()) {
        panic!("native compilation failed for {label}: {error}");
    }
    (dir, binary)
}

fn run_source(source: &str, label: &str) -> RunOutput {
    let (_dir, binary) = compile_source(source, label);
    let output = Command::new(&binary)
        .output()
        .expect("execute compiled native binary");
    capture(output)
}

fn assert_success(output: &RunOutput) {
    assert_eq!(
        output.code,
        Some(0),
        "program failed\nstdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
}

#[test]
fn int_float_arithmetic_and_bitwise() {
    let source = r#"
import { Console } from "std/process"

function main(): void {
  const a = 7 / 2
  const b = -7 / 2
  const c = (5 & 3) | 8
  const d = 1 << 4
  const e = -8 >> 1
  const f: Float = 1.0 / 4.0
  const g: Float = 2.5 + 1.25
  const negZero: Float = -0.0
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
  Console.info(d.toString())
  Console.info(e.toString())
  Console.info(f.toString())
  Console.info(g.toString())
  Console.info(Float.getNaN().toString())
  Console.info(Float.getPositiveInfinity().toString())
  Console.info(Float.getNegativeInfinity().toString())
  Console.info(negZero.toString())
}

main()
"#;
    let output = run_source(source, "arithmetic");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "3\n-3\n9\n16\n-4\n0.25\n3.75\nNaN\nInfinity\n-Infinity\n-0\n"
    );
}

#[test]
fn int_traps_on_division_by_zero_and_overflow() {
    let division = r#"
function divide(a: Int, b: Int): Int {
  return a / b
}

function main(): void {
  divide(1, 0)
}

main()
"#;
    let output = run_source(division, "division-trap");
    assert_ne!(output.code, Some(0));
    assert!(
        output.stderr.contains("Trap:"),
        "expected a trap, got stderr:\n{}",
        output.stderr
    );

    let overflow = r#"
function add(a: Int, b: Int): Int {
  return a + b
}

function main(): void {
  add(Int.getMaxValue(), 1)
}

main()
"#;
    let output = run_source(overflow, "overflow-trap");
    assert_ne!(output.code, Some(0));
    assert!(
        output.stderr.contains("Trap:"),
        "expected a trap, got stderr:\n{}",
        output.stderr
    );
}

#[test]
fn static_function_overloads_dispatch_by_argument_type() {
    let source = r#"
import { Console } from "std/process"

function format(value: Int): String {
  return `int:${value.toString()}`
}

function format(value: String): String {
  return `str:${value}`
}

function main(): void {
  Console.info(format(42))
  Console.info(format("hello"))
}

main()
"#;
    let output = run_source(source, "overloads");
    assert_success(&output);
    assert_eq!(output.stdout, "int:42\nstr:hello\n");
}

#[test]
fn operator_protocol_addition() {
    let source = r#"
import { Addition } from "std/operator"
import { Console } from "std/process"

class Vec2 implements Addition<Vec2, Vec2> {
  public x: Int
  public y: Int

  constructor(x: Int, y: Int) {
    this.x = x
    this.y = y
  }

  add(other: Vec2): Vec2 {
    return Vec2(this.x + other.x, this.y + other.y)
  }
}

function main(): void {
  const sum = Vec2(1, 2) + Vec2(3, 4)
  Console.info(sum.x.toString())
  Console.info(sum.y.toString())
  Console.info((sum.x + sum.y).toString())
}

main()
"#;
    let output = run_source(source, "operator");
    assert_success(&output);
    assert_eq!(output.stdout, "4\n6\n10\n");
}

#[test]
fn inheritance_default_methods_and_stable_binding() {
    let source = r#"
import { Console } from "std/process"

interface Named {
  name(): String
  default describe(): String {
    return "named:" + this.name()
  }
}

class Base implements Named {
  public label: String
  public count: Int

  constructor(label: String) {
    this.label = label
    this.count = 0
  }

  name(): String {
    return this.label
  }

  inc(): Int {
    this.count = this.count + 1
    return this.count
  }
}

class Child extends Base {
  constructor(label: String) {
    super(label)
  }

  inc(): Int {
    this.count = this.count + 10
    return this.count
  }
}

function main(): void {
  const a = new Base("base")
  const b = new Child("child")
  const f = a.inc
  const g = a.inc
  Console.info((f === g).toString())
  Console.info((f === b.inc).toString())
  Console.info(a.describe())
  Console.info(f().toString())
  Console.info(b.inc().toString())
  Console.info((a instanceof Base).toString())
  Console.info((b instanceof Base).toString())
  Console.info((b instanceof Child).toString())
  Console.info((a instanceof Child).toString())
}

main()
"#;
    let output = run_source(source, "inheritance");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "true\nfalse\nnamed:base\n1\n10\ntrue\ntrue\ntrue\nfalse\n"
    );
}

#[test]
fn tagged_enums_and_match_guards() {
    let source = r#"
import { Console } from "std/process"

enum Option<T> {
  Some(value: T),
  None()
}

function unwrapOr(input: Option<Int>, fallback: Int): Int {
  return match (input) {
    Option.Some(value) if (value > 10) => value,
    Option.Some(value) => fallback,
    Option.None() => fallback
  }
}

function classify(n: Int): String {
  return match (n) {
    (1 || 2) => "small",
    (3 || 4) => "mid",
    _ => "other"
  }
}

function main(): void {
  Console.info(unwrapOr(Option.Some(42), 0).toString())
  Console.info(unwrapOr(Option.Some(5), 7).toString())
  Console.info(unwrapOr(Option.None(), 9).toString())
  Console.info(classify(2))
  Console.info(classify(4))
  Console.info(classify(8))
}

main()
"#;
    let output = run_source(source, "enums");
    assert_success(&output);
    assert_eq!(output.stdout, "42\n7\n9\nsmall\nmid\nother\n");
}

#[test]
fn using_disposes_lifo_on_normal_and_early_return() {
    let source = r#"
import { Console } from "std/process"
import { type Disposable } from "std/types"

class Guard implements Disposable<void> {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  dispose(): void {
    Console.info("dispose " + this.label)
  }
}

function normal(): void {
  using a = new Guard("a")
  using b = new Guard("b")
}

function early(): void {
  using c = new Guard("c")
  using d = new Guard("d")
  return
}

function main(): void {
  normal()
  early()
}

main()
"#;
    let output = run_source(source, "using");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "dispose b\ndispose a\ndispose d\ndispose c\n"
    );
}

#[test]
fn closures_capture_mutable_and_immutable_locals() {
    let source = r#"
import { Console } from "std/process"

interface Thunk {
  (): Int
}

function makeCounter(offset: Int): Thunk {
  let counter = 0
  const bump: Thunk = (): Int => {
    counter = counter + 1
    return counter + offset
  }
  return bump
}

function apply(value: Int, block: Thunk): Int {
  return block() + value
}

function runThunk(block: Thunk): Int {
  return block()
}

function main(): void {
  const t = makeCounter(10)
  Console.info(t().toString())
  Console.info(t().toString())
  Console.info(apply(5) { t() }.toString())

  let mutable = 5
  const result = runThunk {
    mutable = mutable + 1
    mutable
  }
  Console.info(result.toString())
  Console.info(mutable.toString())
}

main()
"#;
    let output = run_source(source, "closures");
    assert_success(&output);
    assert_eq!(output.stdout, "11\n12\n18\n6\n6\n");
}

#[test]
fn arrays_support_dynamic_index_and_trap_out_of_bounds() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const arr: Array<Int> = [10, 20, 30]
  arr.push(40)
  Console.info(arr.length.toString())
  let index: Int = 1
  Console.info(arr[index].toString())
  index = 3
  Console.info(arr[index].toString())
}

main()
"#;
    let output = run_source(source, "array");
    assert_success(&output);
    assert_eq!(output.stdout, "4\n20\n40\n");

    let out_of_bounds = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const arr: Array<Int> = [10, 20, 30]
  let index: Int = 5
  Console.info(arr[index].toString())
}

main()
"#;
    let output = run_source(out_of_bounds, "array-trap");
    assert_ne!(output.code, Some(0));
    assert!(
        output.stderr.contains("Trap:"),
        "expected an out-of-bounds trap, got stderr:\n{}",
        output.stderr
    );
}

fn cli_binary() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(path) if Path::new(&path).is_absolute() => PathBuf::from(path),
        Some(path) => workspace_root.join(path),
        None => workspace_root.join("target"),
    };
    let name = if cfg!(windows) { "tsp.exe" } else { "tsp" };
    let candidate = target_dir.join("debug").join(name);
    if candidate.exists() {
        return candidate;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(["build", "-q", "-p", "tsp-cli", "--bin", "tsp"])
        .current_dir(workspace_root)
        .status()
        .expect("build tsp-cli");
    assert!(status.success(), "failed to build tsp-cli");
    assert!(candidate.exists(), "tsp binary was not produced");
    candidate
}

#[test]
fn cli_build_and_run_native_end_to_end() {
    let dir = TempDir::new("cli");
    let source_path = dir.path.join("hello.tsp");
    fs::write(
        &source_path,
        r#"
import { Console } from "std/process"

function main(): void {
  Console.info((7 / 2).toString())
}

main()
"#,
    )
    .expect("write source file");

    let cli = cli_binary();

    let emitted_c = dir.path.join("hello.c");
    let build_emit = Command::new(&cli)
        .arg("build")
        .arg(&source_path)
        .args(["--target", "native", "--emit-c", "-o"])
        .arg(&emitted_c)
        .output()
        .expect("run tsp build --emit-c");
    let build_emit = capture(build_emit);
    assert_success(&build_emit);
    let c_source = fs::read_to_string(&emitted_c).expect("read emitted C");
    assert!(c_source.contains("int main(void)"));

    let emit_stdout = Command::new(&cli)
        .arg("build")
        .arg(&source_path)
        .args(["--target", "native", "--emit-c"])
        .output()
        .expect("run tsp build --emit-c to stdout");
    let emit_stdout = capture(emit_stdout);
    assert_success(&emit_stdout);
    assert!(emit_stdout.stdout.contains("int main(void)"));

    let from_c_binary = dir.path.join("from-c");
    compile_c_to_binary(&c_source, &from_c_binary, &native_options())
        .expect("compile emitted C with sanitizers");
    let run_from_c = capture(
        Command::new(&from_c_binary)
            .output()
            .expect("run emitted C binary"),
    );
    assert_success(&run_from_c);
    assert_eq!(run_from_c.stdout, "3\n");

    let built_binary = dir.path.join("hello-bin");
    let build_binary = Command::new(&cli)
        .arg("build")
        .arg(&source_path)
        .args(["--target", "native", "-o"])
        .arg(&built_binary)
        .output()
        .expect("run tsp build --target native");
    let build_binary = capture(build_binary);
    assert_success(&build_binary);
    assert!(built_binary.exists(), "native binary was not produced");
    let run_built = capture(
        Command::new(&built_binary)
            .output()
            .expect("run built native binary"),
    );
    assert_success(&run_built);
    assert_eq!(run_built.stdout, "3\n");

    let run_native = Command::new(&cli)
        .arg("run")
        .arg(&source_path)
        .args(["--target", "native"])
        .output()
        .expect("run tsp run --target native");
    let run_native = capture(run_native);
    assert_success(&run_native);
    assert_eq!(run_native.stdout, "3\n");
}
