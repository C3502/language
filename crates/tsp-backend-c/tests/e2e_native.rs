//! End-to-end native backend tests.
//!
//! Every program is lowered to Core IR, emitted as C11, compiled with the
//! system `clang` under `-Wall -Wextra -Werror -fsanitize=address,undefined`,
//! and executed as a real native binary.

mod common;
use common::{compile_model_to_c, compile_model_to_runtime_c};

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_c::{compile_c_to_binary, compile_model_to_binary, NativeOptions};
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
        interrupt: None,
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
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    if let Err(error) = compile_c_to_binary(&output.code, &binary, &native_options()) {
        panic!("native compilation failed for {label}: {error}");
    }
    (dir, binary)
}

fn compile_direct_source(source: &str, label: &str, options: NativeOptions) -> (TempDir, PathBuf) {
    let dir = TempDir::new(label);
    let model = SemanticModel::analyze_file("main.tsp", source);
    if model.has_errors() {
        let diagnostics = model.diagnostics();
        panic!(
            "semantic errors:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_model_to_binary(&model, &binary, &options)
        .unwrap_or_else(|error| panic!("native compilation failed for {label}: {error}"));
    (dir, binary)
}

fn run_source(source: &str, label: &str) -> RunOutput {
    let (_dir, binary) = compile_source(source, label);
    let output = Command::new(&binary)
        .output()
        .expect("execute compiled native binary");
    capture(output)
}

fn run_project(files: &[(&str, &str)], entry: &str, label: &str) -> RunOutput {
    let dir = TempDir::new(label);
    for (relative_path, source) in files {
        let path = dir.path.join(relative_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create module directory");
        }
        fs::write(&path, source).expect("write module source");
    }
    let model =
        SemanticModel::analyze_disk_file(&dir.path.join(entry)).expect("analyze native project");
    if model.has_errors() {
        panic!(
            "semantic errors:\n{}",
            render_all(&model.diagnostics(), model.sources())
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
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&output.code, &binary, &native_options())
        .unwrap_or_else(|error| panic!("native compilation failed for {label}: {error}"));
    capture(
        Command::new(&binary)
            .output()
            .expect("execute compiled native binary"),
    )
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
fn standalone_hello_world_is_tiny_and_self_contained() {
    let source = r#"
import { Console } from "std/process"

Console.info("hello from @local/examples")
"#;
    let (_dir, binary) = compile_direct_source(
        source,
        "standalone-hello",
        NativeOptions {
            opt_level: 3,
            sanitize: false,
            interrupt: None,
        },
    );
    let output = capture(
        Command::new(&binary)
            .output()
            .expect("execute standalone Hello World"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "hello from @local/examples\n");
    assert_eq!(output.stderr, "");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let size = fs::metadata(&binary)
            .expect("read standalone binary size")
            .len();
        assert!(size < 150 * 1024, "standalone Hello World was {size} bytes");
    }
}

#[test]
fn standalone_numeric_recursion_and_loops_match_native_semantics() {
    let source = r#"
import { Console } from "std/process"

function fib(n: Int): Int {
  if (n < 2) {
    return n
  }
  return fib(n - 1) + fib(n - 2)
}

function remainder(left: Int, right: Int): Int {
  return left % right
}

function main(): void {
  let sum: Int = 0
  let index: Int = 0
  while (index < 10) {
    sum = sum + index
    index = index + 1
  }
  let oddSum: Int = 0
  for (let cursor: Int = 0; cursor < 10; cursor++) {
    if ((cursor % 2) == 0) {
      continue
    }
    oddSum = oddSum + cursor
  }
  const minimum: Int = -9223372036854775807 - 1
  const remainderValue: Int = remainder(minimum, -1)
  Console.info(fib(30).toString())
  Console.info(sum.toString())
  Console.info(oddSum.toString())
  Console.info((fib(30) + sum).toString())
  Console.info(remainderValue.toString())
}

main()
"#;
    let (_dir, binary) = compile_direct_source(
        source,
        "standalone-numeric",
        NativeOptions {
            opt_level: 3,
            sanitize: false,
            interrupt: None,
        },
    );
    let output = capture(
        Command::new(binary)
            .output()
            .expect("execute standalone numeric program"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "832040\n45\n25\n832085\n0\n");
    assert_eq!(output.stderr, "");
}

#[test]
fn standalone_integer_traps_match_the_runtime_contract() {
    fn assert_trap(source: &str, label: &str, message: &str) {
        let (_dir, binary) = compile_direct_source(
            source,
            label,
            NativeOptions {
                opt_level: 3,
                sanitize: false,
                interrupt: None,
            },
        );
        let output = capture(
            Command::new(binary)
                .output()
                .expect("execute standalone trap program"),
        );
        assert_eq!(output.code, Some(1), "unexpected exit status for {label}");
        assert_eq!(output.stdout, "");
        assert_eq!(output.stderr, format!("Trap: {message}\n"));
    }

    assert_trap(
        r#"
function add(left: Int, right: Int): Int {
  return left + right
}
add(9223372036854775807, 1)
"#,
        "standalone-overflow",
        "integer overflow in addition",
    );
    assert_trap(
        r#"
function divide(left: Int, right: Int): Int {
  return left / right
}
divide(1, 0)
"#,
        "standalone-division",
        "division by zero",
    );
    assert_trap(
        r#"
function divide(left: Int, right: Int): Int {
  return left / right
}
const minimum: Int = -9223372036854775807 - 1
divide(minimum, -1)
"#,
        "standalone-division-overflow",
        "integer overflow in division",
    );
    assert_trap(
        r#"
function shift(left: Int, right: Int): Int {
  return left << right
}
shift(1, 64)
"#,
        "standalone-shift",
        "shift count out of range",
    );
    assert_trap(
        r#"
function negate(value: Int): Int {
  return -value
}
const minimum: Int = -9223372036854775807 - 1
negate(minimum)
"#,
        "standalone-negation",
        "integer overflow in negation",
    );
}

#[test]
fn standalone_pod_class_uses_native_structs_and_methods() {
    let source = r#"
import { Console } from "std/process"

class Vec2 {
  public x: Float
  public y: Float

  constructor(x: Float, y: Float) {
    this.x = x
    this.y = y
  }

  dot(other: Vec2): Float {
    return this.x * other.x + this.y * other.y
  }
}

const a = Vec2(1.0, 2.0)
const b = Vec2(3.0, 4.0)
Console.info(a.dot(b).toString())
"#;
    let (_dir, binary) = compile_direct_source(
        source,
        "standalone-pod-class",
        NativeOptions {
            opt_level: 3,
            sanitize: false,
            interrupt: None,
        },
    );
    let output = capture(
        Command::new(&binary)
            .output()
            .expect("execute standalone POD class program"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "11\n");
    assert_eq!(output.stderr, "");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let size = fs::metadata(&binary)
            .expect("read standalone POD class binary size")
            .len();
        assert!(
            size < 150 * 1024,
            "standalone POD class binary was {size} bytes"
        );
    }
}

#[test]
fn standalone_monomorphic_int_array_supports_growth_and_bounds_traps() {
    let source = r#"
import { Array } from "std/collections"
import { Console } from "std/process"

function main(): void {
  let values: Array<Int> = []
  let i: Int = 0
  while (i < 10) {
    values.push(i * i)
    i = i + 1
  }
  let sum: Int = 0
  for (let j: Int = 0; j < values.length; j++) {
    sum = sum + values[j]
  }
  values[0] = 100
  Console.info(sum.toString())
  Console.info(values.length.toString())
  Console.info(values[0].toString())
  values.pop()
  Console.info(values.length.toString())
}

main()
"#;
    let options = NativeOptions {
        opt_level: 3,
        sanitize: false,
        interrupt: None,
    };
    let (_dir, binary) = compile_direct_source(source, "standalone-int-array", options);
    let output = capture(
        Command::new(&binary)
            .output()
            .expect("execute standalone Array<Int> program"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "285\n10\n100\n9\n");
    assert_eq!(output.stderr, "");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let size = fs::metadata(&binary)
            .expect("read standalone Array<Int> binary size")
            .len();
        assert!(
            size < 150 * 1024,
            "standalone Array<Int> binary was {size} bytes"
        );
    }

    fn assert_bounds_trap(source: &str, label: &str) {
        let (_dir, binary) = compile_direct_source(
            source,
            label,
            NativeOptions {
                opt_level: 3,
                sanitize: false,
                interrupt: None,
            },
        );
        let output = capture(
            Command::new(binary)
                .output()
                .expect("execute standalone array bounds trap"),
        );
        assert_eq!(output.code, Some(1));
        assert_eq!(output.stdout, "");
        assert_eq!(output.stderr, "Trap: array index out of bounds\n");
    }

    assert_bounds_trap(
        r#"
import { Array } from "std/collections"

function main(): void {
  const values: Array<Int> = [1, 2]
  const index: Int = values.length
  values[index]
}

main()
"#,
        "standalone-array-high-bounds",
    );
    assert_bounds_trap(
        r#"
import { Array } from "std/collections"

function main(): void {
  const values: Array<Int> = [1, 2]
  values[-1]
}

main()
"#,
        "standalone-array-negative-bounds",
    );
}

#[test]
fn runtime_map_program_uses_native_fast_path_for_recursive_scalar_work() {
    let source = r#"
import { Map } from "std/collections"
import { Console } from "std/process"

function fib(n: Int): Int {
  if (n < 2) {
    return n
  }
  return fib(n - 1) + fib(n - 2)
}

function main(): void {
  const values: Map<Int, Int> = new Map<Int, Int>()
  values.set(30, fib(30))
  const result: Int = values.get(30) ?? -1
  Console.info(result.toString())
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "semantic errors:\n{}",
        render_all(&model.diagnostics(), model.sources())
    );
    let emitted = compile_model_to_runtime_c(&model);
    assert!(!emitted.diagnostics.has_errors());
    let fast_start = emitted
        .code
        .rfind("static int64_t tsp_fast_fn_")
        .expect("scalar function should emit a native fast implementation");
    let fast_end = fast_start
        + emitted.code[fast_start..]
            .find("\n}\n")
            .expect("fast function should have a complete body")
        + 3;
    let fast_body = &emitted.code[fast_start..fast_end];
    assert!(fast_body.contains("tsp_fast_fn_"));
    assert!(fast_body.contains("tsp_fast_iadd("));
    assert!(!fast_body.contains("TspValue"));
    assert!(!fast_body.contains("TspRootFrame"));
    assert!(emitted.code.contains("TspValue tsp_fn_"));

    let (_dir, binary) = compile_direct_source(
        source,
        "runtime-map-fast-fib",
        NativeOptions {
            opt_level: 3,
            sanitize: false,
            interrupt: None,
        },
    );
    let output = capture(
        Command::new(&binary)
            .output()
            .expect("execute runtime Map + fast fib program"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "832040\n");
    assert_eq!(output.stderr, "");
}

#[test]
fn runtime_programs_use_inline_primitive_operators() {
    let source = r#"
import { Addition } from "std/operator"
import { Array } from "std/collections"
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
  const values: Array<Int> = [1, 2, 3]
  const sum = Vec2(values[0] + values[1], values[2]) + Vec2(4, 5)
  Console.info((sum.x + sum.y).toString())
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "semantic errors:\n{}",
        render_all(&model.diagnostics(), model.sources())
    );
    let emitted = compile_model_to_runtime_c(&model);
    assert!(!emitted.diagnostics.has_errors());
    assert!(emitted.code.contains("tsp_iadd_inline"));
    assert!(emitted.code.contains("tsp_index_get"));

    let dir = TempDir::new("runtime-inline");
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_model_to_binary(
        &model,
        &binary,
        &NativeOptions {
            opt_level: 3,
            sanitize: false,
            interrupt: None,
        },
    )
    .expect("compile runtime-backed operator program");
    let output = capture(
        Command::new(binary)
            .output()
            .expect("execute runtime-backed operator program"),
    );
    assert_success(&output);
    assert_eq!(output.stdout, "15\n");
    assert_eq!(output.stderr, "");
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
        "3\n-3\n9\n16\n-4\n0.25\n3.75\nNaN\nInfinity\n-Infinity\n0\n"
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
  describe(): String {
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
    assert!(c_source.contains("int main("));

    let emit_stdout = Command::new(&cli)
        .arg("build")
        .arg(&source_path)
        .args(["--target", "native", "--emit-c"])
        .output()
        .expect("run tsp build --emit-c to stdout");
    let emit_stdout = capture(emit_stdout);
    assert_success(&emit_stdout);
    assert!(emit_stdout.stdout.contains("int main("));

    let from_c_binary = dir
        .path
        .join(format!("from-c{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&c_source, &from_c_binary, &native_options())
        .expect("compile emitted C with sanitizers");
    let run_from_c = capture(
        Command::new(&from_c_binary)
            .output()
            .expect("run emitted C binary"),
    );
    assert_success(&run_from_c);
    assert_eq!(run_from_c.stdout, "3\n");

    let built_binary = dir
        .path
        .join(format!("hello-bin{}", std::env::consts::EXE_SUFFIX));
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

#[test]
fn shadow_stack_gc_collects_mutual_reference_cycles() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"
import type { Optional } from "std/types"

class Peer {
  public id: Int
  public peer: Optional<Peer>

  constructor(id: Int) {
    this.id = id
    this.peer = undefined
  }
}

function requirePeer(value: Optional<Peer>): Peer {
  const fallback = new Peer(-1)
  return value ?? fallback
}

function main(): void {
  const kept: Array<Peer> = []
  for (let i = 0; i < 2000; i = i + 1) {
    const a = new Peer(i)
    const b = new Peer(i + 100000)
    a.peer = b
    b.peer = a
    if (i % 100 == 0) {
      kept.push(a)
    }
  }

  // Allocate a second wave of garbage cycles so collections run while the
  // surviving pairs remain reachable.
  for (let j = 0; j < 2000; j = j + 1) {
    const x = new Peer(j)
    const y = new Peer(j + 200000)
    x.peer = y
    y.peer = x
  }

  Console.info(kept.length.toString())
  let ok = true
  for (let k = 0; k < kept.length; k = k + 1) {
    const node = kept[k]
    const partner = requirePeer(node.peer)
    const back = requirePeer(partner.peer)
    if (node.id != partner.id - 100000 || back.id != node.id) {
      ok = false
    }
  }
  Console.info(ok.toString())

  const first = kept[0]
  const last = kept[19]
  Console.info(first.id.toString())
  Console.info(requirePeer(first.peer).id.toString())
  Console.info(last.id.toString())
  Console.info(requirePeer(last.peer).id.toString())
}

main()
"#;
    let output = run_source(source, "gc-cycles");
    assert_success(&output);
    assert_eq!(output.stdout, "20\ntrue\n0\n100000\n1900\n101900\n");
}

#[test]
fn native_std_bridge_collections_errors_math_json_and_parsing() {
    let source = r#"
import { Console, Process } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Array } from "std/collections"
import { Json, JsonValue } from "std/encoding"
import { getPi, absolute, floor, ceiling, round, squareRoot, minimum, maximum, clamp } from "std/math"

async function main(): Promise<void, Error> {
  const arr: Array<Int> = [5, 10, 15, 20, 10]
  Console.info(arr.firstIndexOf(10).toString())
  Console.info(arr.firstIndexOf(99).toString())
  let total = 0
  for (const value of arr) {
    total = total + value
  }
  Console.info(total.toString())

  const err = new Error("boom", new Error("root"))
  Console.info(err.name + "|" + err.message)
  const causeText: String = err.cause == undefined ? "none" : "has"
  Console.info(causeText)
  err.name = "Custom"
  err.message = "changed"
  Console.info(err.toString())
  const stackUnset: String = err.stack == undefined ? "unset" : "set"
  Console.info(stackUnset)
  err.cause = new Error("replacement")
  const causeSet: String = err.cause == undefined ? "unset" : "set"
  Console.info(causeSet)

  const plain = new Error("msg")
  Console.info(plain.toString())
  const empty = new Error()
  empty.name = ""
  Console.info("[" + empty.toString() + "]")
  empty.name = "OnlyName"
  empty.message = ""
  Console.info("[" + empty.toString() + "]")

  Console.info(getPi().toString())
  Console.info(absolute(-7).toString())
  Console.info(floor(2.9).toString())
  Console.info(ceiling(2.1).toString())
  Console.info(round(2.5).toString())
  Console.info(squareRoot(9.0).toString())
  const i1: Int = 4
  const i2: Int = 2
  const i3: Int = 9
  Console.info(minimum(i1, i2, i3).toString())
  Console.info(maximum(i1, i2, i3).toString())
  Console.info(clamp(12, 0, 10).toString())

  const json = JsonValue.Array([JsonValue.Number(1.5), JsonValue.String("x"), JsonValue.Boolean(true), JsonValue.Null()])
  const text: String = await Json.stringify(json)
  Console.info(text)

  const parsed: Int = await Int.parse("42")
  Console.info(parsed.toString())
  try {
    const bad: Int = await Int.parse("nope")
    Console.info(bad.toString())
  } catch (e) {
    Console.info(e.message)
  }
  const f: Float = await Float.parse("2.5")
  Console.info(f.toString())
  try {
    const badF: Float = await Float.parse("oops")
    Console.info(badF.toString())
  } catch (e) {
    Console.info("float-failed:" + e.message)
  }

  const proc = Process.getCurrentProcess()
  const args = proc.getArguments()
  Console.info((args.length >= 1).toString())
}

await main()
"#;
    let output = run_source(source, "native-std");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "1\n-1\n60\nError|boom\nhas\nCustom: changed\nset\nset\nError: msg\n[]\n[OnlyName]\n3.141592653589793\n7\n2\n3\n3\n3\n2\n9\n10\n[1.5,\"x\",true,null]\n42\ninvalid Int text\n2.5\nfloat-failed:invalid Float text\ntrue\n"
    );
}

#[test]
fn process_arguments_and_exit_code() {
    let source = r#"
import { Console, Process } from "std/process"

function main(): void {
  const proc = Process.getCurrentProcess()
  const args = proc.getArguments()
  Console.info((args.length >= 1).toString())
  Console.info((args[0].length > 0).toString())
  proc.exit(7)
  Console.info("unreachable")
}

main()
"#;
    let output = run_source(source, "process-exit");
    assert_eq!(output.code, Some(7));
    assert_eq!(output.stdout, "true\ntrue\n");
}

#[test]
fn console_levels_split_stdout_and_stderr() {
    let source = r#"
import { Console } from "std/process"

function main(): void {
  Console.info("out")
  Console.warn("warn-line")
  Console.error("err-line")
}

main()
"#;
    let output = run_source(source, "console-levels");
    assert_success(&output);
    assert_eq!(output.stdout, "out\n");
    assert!(
        output.stderr.contains("warn-line"),
        "expected warning on stderr, got:\n{}",
        output.stderr
    );
    assert!(
        output.stderr.contains("err-line"),
        "expected error on stderr, got:\n{}",
        output.stderr
    );
}

#[test]
fn promise_all_rejection_and_async_return_propagation() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function failNow(): Promise<Int, Error> {
  const value = await Promise.reject<Int, Error>(Error("inner"))
  return value
}

async function main(): Promise<void, Error> {
  const a: Promise<Int, Error> = Promise.reject(Error("nope"))
  const b: Promise<Int, Error> = Promise.resolve(1)
  try {
    const values = await Promise.all<Promise<Int, Error>, void>([b, a])
    Console.info(values.join(","))
  } catch (e) {
    Console.info("all-rejected:" + e.message)
  }

  try {
    const direct = await failNow()
    Console.info(direct.toString())
  } catch (e) {
    Console.info("direct-rejected:" + e.message)
  }

  const inc: Promise.Handler<Int, Int> = (v: Int): Int => v + 1
  const chained = Promise.resolve(2).then(inc)
  Console.info((await chained).toString())
}

await main()
"#;
    let output = run_source(source, "promise-all-reject");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "all-rejected:nope\ndirect-rejected:inner\n3\n"
    );
}

#[test]
fn macro_functions_are_not_emitted_to_c11() {
    let source = r#"
import { Console } from "std/process"

macro greet(name: String): String {
  return name
}

function answer(): Int {
  return 42
}

function main(): void {
  Console.info(answer().toString())
}

main()
"#;

    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(!model.has_errors(), "{:?}", model.diagnostics());
    let output = compile_model_to_c(&model);
    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);
    assert!(!output.code.contains("macro_greet"), "{}", output.code);
    assert!(output.code.contains("answer"), "{}", output.code);

    let dir = TempDir::new("macro-skip");
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&output.code, &binary, &native_options()).expect("compile C11");
    let run = Command::new(&binary).output().expect("run native binary");
    let run = capture(run);
    assert_success(&run);
    assert_eq!(run.stdout.trim(), "42");
}

#[test]
fn native_utf16_string_semantics_and_growable_construction() {
    let source = r#"
import { Console } from "std/process"

function main(): void {
  const text: String = "aé"
  const slice: String = text.slice(1, 2)
  Console.info(slice)
  Console.info((slice == "é").toString())
  Console.info(slice.length.toString())

  const s: String = "a😀"
  Console.info(s.length.toString())
  Console.info(s.charAt(1).length.toString())
  Console.info((s.charCodeAt(1) ?? -1).toString())
  Console.info((s.codePointAt(1) ?? -1).toString())
  Console.info(s.substring(2, 1))

  for (const ch of "a😀b") {
    Console.info("[" + ch + "]:" + ch.length.toString())
  }

  const pair = String.fromCharCode(0xD83D, 0xDE00)
  Console.info(pair.length.toString())
  Console.info((pair === "😀").toString())
  Console.info(pair)

  const big: String = String.fromCodePoint(0x10000)
  const small: String = String.fromCodePoint(0xE000)
  Console.info((big < small).toString())
  Console.info((small < big).toString())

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
    let output = run_source(source, "native-utf16");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "é\ntrue\n1\n3\n1\n55357\n128512\n\u{FFFD}\n[a]:1\n[😀]:2\n[b]:1\n2\ntrue\n😀\ntrue\nfalse\n400\n"
    );
}

#[test]
fn async_locals_survive_gc_while_suspended() {
    let source = r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"

class Box {
  public id: Int
  public text: String

  constructor(id: Int, text: String) {
    this.id = id
    this.text = text
  }
}

async function survivor(): Promise<String> {
  const text: String = "kept-" + "abc"
  const numbers: Int[] = [1, 2, 3, 4, 5]
  const box = new Box(7, "payload")
  await Timer.sleep(40)
  return text + ":" + numbers.join(",") + ":" + box.id.toString() + ":" + box.text
}

async function churn(): Promise<Int> {
  let total = 0
  for (let round: Int = 0; round < 8; round = round + 1) {
    for (let i: Int = 0; i < 400; i = i + 1) {
      const item = new Box(i, "temp-" + i.toString())
      total = total + item.id
    }
    await Promise.resolve(0)
  }
  return total
}

async function main(): Promise<void> {
  const kept = survivor()
  const total = await churn()
  Console.info("total:" + total.toString())
  Console.info(await kept)
}

await main()
"#;
    let output = run_source(source, "async-gc-roots");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "total:638400\nkept-abc:1,2,3,4,5:7:payload\n"
    );
}

#[test]
fn top_level_await_runs_concurrent_tasks_and_orders_modules() {
    let output = run_project(
        &[
            (
                "dep.tsp",
                r#"
import { Console } from "std/process"
import { Timer } from "std/async"

Console.info("dep:start")
await Timer.sleep(30)
export const label: String = "dep-ready"
Console.info("dep:done")
"#,
            ),
            (
                "main.tsp",
                r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { label } from "./dep"

Console.info("main:" + label)

async function first(): Promise<String> {
  await Timer.sleep(40)
  Console.info("first")
  return "A"
}

async function second(): Promise<String> {
  await Timer.sleep(10)
  Console.info("second")
  return "B"
}

const p1 = first()
const p2 = second()
const values = await Promise.all<Promise<String>, void>([p1, p2])
Console.info("top:" + values.join(","))
"#,
            ),
        ],
        "main.tsp",
        "top-level-await-modules",
    );
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "dep:start\ndep:done\nmain:dep-ready\nsecond\nfirst\ntop:A,B\n"
    );
}

#[test]
fn native_async_generator_and_json_parse_contract() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Generator } from "std/collections"
import { Json, JsonValue } from "std/encoding"

async function* gen(): Generator<Int> {
  Console.info("start")
  await Promise.resolve(0)
  Console.info("after-await")
  yield 10
  await Promise.resolve(0)
  yield 20
  Console.info("end")
}

async function main(): Promise<void, Error> {
  const items: Int[] = []
  for await (const x of gen()) {
    Console.info("got:" + x.toString())
    items.push(x)
  }
  Console.info(items.join(","))

  const parsed: JsonValue = await Json.parse("{\"a\":[1,true,null,\"x\\u00e9\\ud83d\\ude00\"]}")
  Console.info(await Json.stringify(parsed))
  Console.info(await Json.stringify(parsed, 2))

  try {
    const bad: JsonValue = await Json.parse("{")
    Console.info("unexpected")
  } catch (e) {
    Console.info("parse-rejected")
  }
  try {
    const badText: String = await Json.stringify(JsonValue.Number(Float.getNaN()))
    Console.info("unexpected:" + badText)
  } catch (e) {
    Console.info("nan-rejected")
  }
}

await main()
"#;
    let output = run_source(source, "native-async-json");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "start\nafter-await\ngot:10\ngot:20\nend\n10,20\n{\"a\":[1,true,null,\"xé😀\"]}\n{\n  \"a\": [\n    1,\n    true,\n    null,\n    \"xé😀\"\n  ]\n}\nparse-rejected\nnan-rejected\n"
    );
}

#[test]
fn native_deep_json_round_trips_without_stack_overflow() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Json, JsonValue } from "std/encoding"

async function main(): Promise<void, Error> {
  let arrays: String = "0"
  let objects: String = "0"
  let i = 0
  while (i < 512) {
    arrays = "[" + arrays + "]"
    objects = "{\"a\":" + objects + "}"
    i = i + 1
  }

  const parsedArrays: JsonValue = await Json.parse(arrays)
  const parsedObjects: JsonValue = await Json.parse(objects)
  const roundArrays: String = await Json.stringify(parsedArrays)
  const roundObjects: String = await Json.stringify(parsedObjects)
  Console.info((roundArrays == arrays).toString())
  Console.info((roundObjects == objects).toString())
  Console.info(roundArrays.length.toString())
  Console.info(roundObjects.length.toString())
}

await main()
"#;
    let output = run_source(source, "native-deep-json");
    assert_success(&output);
    assert_eq!(output.stdout, "true\ntrue\n1025\n3073\n");
}

#[test]
fn native_json_depth_boundary_is_safe_under_shadow_gc() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Json, JsonValue } from "std/encoding"

async function main(): Promise<void, Error> {
  let valid: String = "{\"a\":1}"
  let i = 0
  while (i < 1023) {
    valid = "[" + valid + "]"
    i = i + 1
  }
  const parsed: JsonValue = await Json.parse(valid)
  const round: String = await Json.stringify(parsed)
  Console.info((round == valid).toString())

  let tooDeep: String = "{\"a\":1}"
  i = 0
  while (i < 1024) {
    tooDeep = "[" + tooDeep + "]"
    i = i + 1
  }
  try {
    const rejected: JsonValue = await Json.parse(tooDeep)
    Console.info("unexpected")
  } catch (e) {
    Console.info("too-deep-rejected")
  }
}

await main()
"#;
    let output = run_source(source, "native-json-depth-boundary");
    assert_success(&output);
    assert_eq!(output.stdout, "true\ntoo-deep-rejected\n");
}

#[test]
fn native_regexp_match_metadata_uses_utf16_indices() {
    let source = r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const text: String = "😀a"
  const plain = await RegExp.parse("a")
  const hit = plain.exec(text)
  Console.info(hit?.index?.toString() ?? "missing")
  Console.info(hit?.input?.length?.toString() ?? "missing")

  const sticky = await RegExp.parse("a", "y")
  sticky.lastIndex = 2
  const stickyHit = sticky.exec(text)
  Console.info((stickyHit?.index?.toString() ?? "missing") + ":" + sticky.lastIndex.toString())
}

await main()
"#;
    let output = run_source(source, "native-regexp-metadata");
    assert_success(&output);
    assert_eq!(output.stdout, "2\n3\n2:3\n");
}

#[test]
fn native_round7_regexp_match_search_split_and_source() {
    let source = r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const text: String = "aba"
  const csv: String = "a,b,c"
  const global = await RegExp.parse("a", "g")
  const matches = text.match(global)
  Console.info((matches != undefined).toString())
  Console.info(global.lastIndex.toString())

  const sticky = await RegExp.parse("a", "y")
  sticky.lastIndex = 2
  Console.info((text.match(sticky) != undefined).toString())
  Console.info(sticky.lastIndex.toString())

  const searched = await RegExp.parse("b", "g")
  searched.lastIndex = 99
  const abc: String = "abc"
  Console.info(abc.search(searched).toString())
  Console.info(searched.lastIndex.toString())

  const split = await RegExp.parse("(,)", "g")
  split.lastIndex = 7
  const pieces = csv.split(split)
  Console.info(pieces.join("|"))
  Console.info(split.lastIndex.toString())
  const empty: String = ""
  Console.info(empty.split(await RegExp.parse(""), 10).length.toString())
  const letters: String = "abc"
  Console.info(letters.split(await RegExp.parse("")).join("|"))

  const source = await RegExp.parse("/\n")
  Console.info(source.source)
  Console.info(source.toString())
}

await main()
"#;
    let output = run_source(source, "native-round7-regexp");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "true\n0\ntrue\n3\n1\n99\na|,|b|,|c\n7\n0\na|b|c\n\\/\\n\n/\\/\\n/\n"
    );
}

#[test]
fn native_round7_promise_any_and_wide_random() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { random } from "std/math"

async function main(): Promise<void, Error> {
  const first: Promise<Int, Error> = Promise.reject(Error("first"))
  const second: Promise<Int, Error> = Promise.reject(Error("second"))
  try {
    const value: Int = await Promise.any([first, second])
    Console.info("unexpected:" + value.toString())
  } catch (e) {
    Console.info(e.name)
    Console.info(e.message)
    Console.info(e.errors.length.toString())
    Console.info(e.errors[0].message + "," + e.errors[1].message)
  }
  try {
    const emptyAny: Int = await Promise.any([])
    Console.info("unexpected:" + emptyAny.toString())
  } catch (e) {
    Console.info(e.name + ":" + e.errors.length.toString())
  }

  let low = false
  let high = false
  for (let i = 0; i < 256; i = i + 1) {
    const value = random(0, 18014398509481983)
    if (value < 9007199254740992) { low = true }
    if (value >= 9007199254740992) { high = true }
  }
  Console.info((low && high).toString())
  Console.info(random(-7, -7).toString())
  Console.info((random(Int.getMinValue(), Int.getMaxValue()).toString().length > 0).toString())
  Console.info((random(-9, -3) >= -9 && random(-9, -3) <= -3).toString())
}

await main()
"#;
    let output = run_source(source, "native-round7-promise-random");
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "AggregateError\nAll promises were rejected\n2\nfirst,second\nAggregateError:0\ntrue\n-7\ntrue\ntrue\n"
    );
}

#[test]
fn deep_linked_list_survives_gc_without_stack_overflow() {
    let source = r#"
import { Console } from "std/process"
import type { Optional } from "std/types"

class Node {
  public value: Int
  public next: Optional<Node>

  constructor(value: Int) {
    this.value = value
    this.next = undefined
  }
}

function requireNode(value: Optional<Node>): Node {
  return value ?? new Node(-1)
}

function main(): void {
  let head: Optional<Node> = undefined
  for (let i = 0; i < 50000; i = i + 1) {
    const node = new Node(i)
    node.next = head
    head = node
  }

  // Allocate enough garbage nodes to cross the adaptive GC threshold while
  // the 50,000-node chain stays rooted.
  for (let j = 0; j < 150000; j = j + 1) {
    const garbage = new Node(-1 - j)
  }

  let count = 0
  let sum = 0
  let cursor: Optional<Node> = head
  while (cursor !== undefined) {
    const node = requireNode(cursor)
    count = count + 1
    sum = sum + node.value
    cursor = node.next
  }
  Console.info(count.toString())
  Console.info(sum.toString())
}

main()
"#;
    let output = run_source(source, "gc-deep-list");
    assert_success(&output);
    assert_eq!(output.stdout, "50000\n1249975000\n");
}

#[test]
fn large_backing_array_counts_toward_gc_threshold() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

class Tiny {
  public id: Int

  constructor(id: Int) {
    this.id = id
  }
}

function main(): void {
  const big: Array<Int> = []
  for (let i = 0; i < 40000; i = i + 1) {
    big.push(i)
  }

  // The backing storage of `big` is well above the 256 KiB byte threshold.
  // These small object allocations trigger a collection that must keep the
  // still-reachable backing array intact.
  let kept = 0
  for (let j = 0; j < 64; j = j + 1) {
    const tiny = new Tiny(j)
    if (tiny.id >= 0) {
      kept = kept + 1
    }
  }

  let sum = 0
  for (let k = 0; k < big.length; k = k + 1) {
    sum = sum + big[k]
  }
  Console.info(big.length.toString())
  Console.info(sum.toString())
  Console.info(kept.toString())
}

main()
"#;
    let output = run_source(source, "gc-large-array");
    assert_success(&output);
    assert_eq!(output.stdout, "40000\n799980000\n64\n");
}

#[test]
fn map_and_set_backing_growth_counts_toward_gc_threshold() {
    let source = r#"
import { Console } from "std/process"
import { Map, Set } from "std/collections"

class Tiny {
  public id: Int

  constructor(id: Int) {
    this.id = id
  }
}

function main(): void {
  const map: Map<Int, Int> = new Map<Int, Int>()
  const set: Set<Int> = new Set<Int>()
  for (let i = 0; i < 50000; i = i + 1) {
    map.set(i, i)
    set.add(i)
  }
  let kept = 0
  for (let j = 0; j < 64; j = j + 1) {
    const tiny = new Tiny(j)
    if (tiny.id >= 0) {
      kept = kept + 1
    }
  }
  Console.info(map.size.toString())
  Console.info(set.size.toString())
  Console.info((map.get(49999) ?? -1).toString())
  Console.info(set.has(49999).toString())
  Console.info(kept.toString())
}

main()
"#;
    let output = run_source(source, "gc-map-set-growth");
    assert_success(&output);
    assert_eq!(output.stdout, "50000\n50000\n49999\ntrue\n64\n");
}

#[test]
fn long_to_string_and_simultaneous_cstr_formatting() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const items: Array<Int> = []
  for (let i = 0; i < 250; i = i + 1) {
    items.push(i)
  }
  Console.info(`items=${items}`)
  Console.info(items.join(",").length.toString())
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    if model.has_errors() {
        panic!(
            "semantic errors:\n{}",
            render_all(&model.diagnostics(), model.sources())
        );
    }
    let output = compile_model_to_runtime_c(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        panic!(
            "backend diagnostics:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }

    // Wrap the generated entry point so a C probe can hold six
    // `tsp_value_to_cstr` results simultaneously. The old four-slot static
    // ring overwrote earlier pointers once a fifth value was formatted.
    let mut combined = format!(
        "#define main tsp_generated_main\n{}\n#undef main\n",
        output.code
    );
    combined.push_str(
        r#"
#include <stdio.h>
#include <string.h>

static void tsp_cstr_probe(void) {
  TspValue values[6] = {tsp_undefined(), tsp_undefined(), tsp_undefined(),
                        tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspValue items[280];
  for (uint32_t i = 0; i < 280u; i++) {
    items[i] = tsp_int((int64_t)i);
  }
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, values, 6);
  values[0] = tsp_str_from_literal("first", 5u);
  values[1] = tsp_str_from_literal("second", 6u);
  values[2] = tsp_int(-7);
  values[3] = tsp_bool(true);
  values[4] = tsp_array_new(280u, items);
  values[5] = tsp_str_from_literal("last", 4u);
  const char *c0 = tsp_value_to_cstr(values[0]);
  const char *c1 = tsp_value_to_cstr(values[1]);
  const char *c2 = tsp_value_to_cstr(values[2]);
  const char *c3 = tsp_value_to_cstr(values[3]);
  const char *c4 = tsp_value_to_cstr(values[4]);
  const char *c5 = tsp_value_to_cstr(values[5]);
  fprintf(stdout, "cstr:%s|%s|%s|%s|%zu|%s\n", c0, c1, c2, c3, strlen(c4),
          c5);
  fflush(stdout);
  tsp_gc_pop_roots(&frame);
}

int main(void) {
  tsp_gc_init();
  int code = tsp_generated_main(0, NULL);
  tsp_cstr_probe();
  return code;
}
"#,
    );

    let dir = TempDir::new("long-to-string");
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&combined, &binary, &native_options())
        .expect("compile long-to-string probe");
    let run = capture(
        Command::new(&binary)
            .output()
            .expect("execute long-to-string probe"),
    );
    assert_success(&run);

    let rendered: String = (0..250)
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    assert!(
        rendered.len() > 512,
        "rendered array must exceed the old 512-byte buffer"
    );
    let expected = format!(
        "items=[{rendered}]\n{}\ncstr:first|second|-7|true|1290|last\n",
        889
    );
    assert_eq!(run.stdout, expected);
}

#[test]
fn handled_rejected_promises_do_not_fail_unhandled_check() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

const recover: Promise.Handler<Error, Int> = (error: Error): Int => {
  return error.message.length
}

async function main(): Promise<void> {
  for (let i = 0; i < 1500; i = i + 1) {
    const rejected: Promise<Int, Error> = Promise.reject(Error("handled"))
    const recovered: Promise<Int> = rejected.catch(recover)
    const value = await recovered
    if (value <= 0) {
      Console.info("bad")
    }
  }
  Console.info("handled-rejections-ok")
}

await main()
"#;
    let output = run_source(source, "handled-promises");
    assert_success(&output);
    assert_eq!(output.stdout, "handled-rejections-ok\n");
    assert!(
        !output.stderr.contains("Uncaught"),
        "handled rejections must not be reported:\n{}",
        output.stderr
    );
}

#[test]
fn native_transient_buffers_do_not_drift_under_repetition() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Json, JsonValue, TextEncoding } from "std/encoding"
import { Date, Month } from "std/time"

async function main(): Promise<void, Error> {
  let i = 0
  while (i < 100) {
    const parsed: JsonValue = await Json.parse("{\"a\":[1,true,null]}")
    const text: String = await Json.stringify(parsed)
    const date: Date = await Date.create(2024, Month.January, 1)
    const encoded = TextEncoding.encode(text)
    const decoded: String = await TextEncoding.decode(encoded)
    const error = new Error(decoded)
    Console.info((date.getYear() + error.message.length).toString())
    i = i + 1
  }
  Console.info("bounded")
}

await main()
"#;
    let output = run_source(source, "native-transient-buffers");
    assert_success(&output);
    assert!(output.stdout.ends_with("bounded\n"));
    assert_eq!(output.stdout.lines().count(), 101);
}

#[test]
fn native_hashable_callback_errors_preserve_collection_state() {
    let source = r#"
function main(): void {}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    if model.has_errors() {
        panic!(
            "semantic errors:\n{}",
            render_all(&model.diagnostics(), model.sources())
        );
    }
    let output = compile_model_to_runtime_c(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        panic!(
            "backend diagnostics:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }

    // Exercise the collection runtime directly with a synthetic Hashable
    // object whose callbacks raise through the pending-error slot.  This
    // avoids relying on a source-language throw expression (which TSP does
    // not currently expose) while testing the exact native failure path.
    let mut combined = format!(
        "#define main tsp_generated_main\n{}\n#undef main\n",
        output.code
    );
    combined.push_str(
        r#"
#include <stdio.h>

extern TspValue tsp_call_collection_method(TspValue, const char *, uint32_t,
                                           TspValue *);

static int throw_hash_mode = 0;
static int throw_equals_mode = 0;

static TspValue test_hash(TspValue self, TspClosure *closure, uint32_t argc,
                          TspValue *args) {
  (void)self;
  (void)closure;
  (void)argc;
  (void)args;
  if (throw_hash_mode) {
    tsp_raise(tsp_std_error_new("Error", "hashCode failed"));
    return tsp_undefined();
  }
  return tsp_int(7);
}

static TspValue test_equals(TspValue self, TspClosure *closure, uint32_t argc,
                            TspValue *args) {
  (void)self;
  (void)closure;
  (void)argc;
  (void)args;
  if (throw_equals_mode) {
    tsp_raise(tsp_std_error_new("Error", "equals failed"));
    return tsp_undefined();
  }
  return tsp_bool(true);
}

static const TspMethodEntry test_methods[] = {
    {"hashCode", test_hash, 0u, 0u},
    {"equals", test_equals, 1u, 1u},
};

static const TspClassMeta test_meta = {
    .name = "ThrowingHashable",
    .type_id = 0x7fff1001u,
    .parent_type_id = 0u,
    .interfaces = NULL,
    .interface_count = 0u,
    .methods = test_methods,
    .method_count = 2u,
    .static_methods = NULL,
    .static_method_count = 0u,
    .static_fields = NULL,
    .static_field_count = 0u,
    .static_values = NULL,
    .fields = NULL,
    .field_count = 0u,
};

static int check_pending_error(void) {
  if (!tsp_error_pending()) return 0;
  TspResult result = tsp_try_take();
  return result.rejected ? 1 : 0;
}

static int check_size(TspValue collection, int64_t expected) {
  TspValue size = tsp_member_get(collection, "size");
  return size.tag == TSP_VAL_INT && size.as.i == expected;
}

static int check_hash_failures(TspValue key) {
  TspValue map = tsp_map_new(0u, NULL);
  TspValue set = tsp_set_new(0u, NULL);
  TspValue args[2] = {key, tsp_int(1)};
  const char *map_methods[] = {"set", "get", "has", "delete"};
  const char *set_methods[] = {"add", "has", "delete"};

  for (size_t i = 0; i < sizeof(map_methods) / sizeof(map_methods[0]); i++) {
    (void)tsp_call_collection_method(
        map, map_methods[i], strcmp(map_methods[i], "set") == 0 ? 2u : 1u,
        args);
    if (!check_pending_error() || !check_size(map, 0)) return 0;
  }
  for (size_t i = 0; i < sizeof(set_methods) / sizeof(set_methods[0]); i++) {
    (void)tsp_call_collection_method(
        set, set_methods[i], strcmp(set_methods[i], "add") == 0 ? 1u : 1u,
        args);
    if (!check_pending_error() || !check_size(set, 0)) return 0;
  }
  return 1;
}

static int check_equals_failures(TspValue key1, TspValue key2) {
  TspValue map = tsp_map_new(0u, NULL);
  TspValue set = tsp_set_new(0u, NULL);
  TspValue set_args[1] = {key1};
  TspValue map_args[2] = {key1, tsp_int(1)};
  (void)tsp_call_collection_method(map, "set", 2u, map_args);
  (void)tsp_call_collection_method(set, "add", 1u, set_args);
  if (tsp_error_pending() || !check_size(map, 1) || !check_size(set, 1))
    return 0;

  map_args[0] = key2;
  const char *map_methods[] = {"set", "get", "has", "delete"};
  for (size_t i = 0; i < sizeof(map_methods) / sizeof(map_methods[0]); i++) {
    (void)tsp_call_collection_method(
        map, map_methods[i], strcmp(map_methods[i], "set") == 0 ? 2u : 1u,
        map_args);
    if (!check_pending_error() || !check_size(map, 1)) return 0;
  }

  set_args[0] = key2;
  const char *set_methods[] = {"add", "has", "delete"};
  for (size_t i = 0; i < sizeof(set_methods) / sizeof(set_methods[0]); i++) {
    (void)tsp_call_collection_method(set, set_methods[i], 1u, set_args);
    if (!check_pending_error() || !check_size(set, 1)) return 0;
  }
  return 1;
}

int main(void) {
  int code = tsp_generated_main(0, NULL);
  if (code != 0) return code;
  tsp_register_class_meta(&test_meta);
  TspValue key1 = tsp_obj_new(&test_meta);
  TspValue key2 = tsp_obj_new(&test_meta);
  TspValue roots[2] = {key1, key2};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);

  throw_hash_mode = 1;
  if (!check_hash_failures(key1)) return 10;
  throw_hash_mode = 0;
  throw_equals_mode = 1;
  if (!check_equals_failures(key1, key2)) return 11;

  tsp_gc_pop_roots(&frame);
  puts("hashable-errors-ok");
  return 0;
}
"#,
    );

    let dir = TempDir::new("hashable-errors");
    let binary = dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&combined, &binary, &native_options())
        .expect("compile Hashable callback probe");
    let run = capture(
        Command::new(&binary)
            .output()
            .expect("execute Hashable callback probe"),
    );
    assert_success(&run);
    assert_eq!(run.stdout, "hashable-errors-ok\n");
}

#[test]
fn class_static_initializers_follow_interleaved_module_order() {
    let output = run_source(
        r#"
import { Console } from "std/process"
import { Timer } from "std/async"

Console.info("module-before")
const base: Int = 5
class C {
  static first: Int = base * 2
  static {
    await Timer.sleep(1)
    Console.info("block")
    this.first = 9
  }
  static second: Int = C.first + 1
}
const after: Int = C.second + 1
Console.info(C.first.toString())
Console.info(C.second.toString())
Console.info(after.toString())
"#,
        "class-static-interleaved",
    );
    assert_success(&output);
    assert_eq!(output.stdout, "module-before\nblock\n9\n10\n11\n");
}

#[test]
fn class_static_initializer_waits_for_imported_module_globals() {
    let output = run_project(
        &[
            (
                "dep.tsp",
                r#"
import { Console } from "std/process"
Console.info("dep")
export const x: Int = 7
"#,
            ),
            (
                "main.tsp",
                r#"
import { Console } from "std/process"
import { Timer } from "std/async"
import { x } from "./dep"
Console.info("main-before")
class C {
  static value: Int = x + 1
  static {
    await Timer.sleep(1)
    Console.info("block")
    this.value += 10
  }
  static after: Int = C.value + 1
}
Console.info(C.value.toString())
Console.info(C.after.toString())
"#,
            ),
        ],
        "main.tsp",
        "class-static-imported-global",
    );
    assert_success(&output);
    assert_eq!(output.stdout, "dep\nmain-before\nblock\n18\n19\n");
}

#[test]
fn module_global_initializers_survive_later_assignments() {
    let output = run_source(
        r#"
import { Console } from "std/process"

let low: Int = 0
for (let i: Int = 0; i < 2; i = i + 1) {
  low = low + 1
}
Console.info(low.toString())

let branch: Int = 42
if (false) {
  branch = 99
}
Console.info(branch.toString())

let x: Int = 10
const before = x
x = 20
Console.info(before.toString() + ":" + x.toString())

let once: Int = 0
function tick(): Int {
  once = once + 1
  return once
}
let first: Int = tick()
first = first + 20
let second: Int = tick()
Console.info(first.toString() + ":" + second.toString() + ":" + once.toString())
"#,
        "module-global-initializers",
    );
    assert_success(&output);
    assert_eq!(output.stdout, "2\n42\n10:20\n21:2:2\n");
}

#[test]
fn super_accessor_assignment_uses_lexical_base_receiver() {
    let output = run_source(
        r#"
import { Console } from "std/process"

class A {
  data: Int = 1
  get value(): Int { return this.data }
  set value(x: Int) { this.data = x }
  method(): String { return "A:" + this.data.toString() }
  static sdata: Int = 1
  static get svalue(): Int { return this.sdata }
  static set svalue(x: Int) { this.sdata = x }
  static smethod(): String { return "sA:" + this.sdata.toString() }
}

class B extends A {
  data: Int = 10
  get value(): Int { return 99 }
  set value(x: Int) { this.data = -1 }
  bump(): Int { super.value += 2; return super.value }
  setDirect(v: Int): void { super.value = v }
  fieldWrite(): String {
    super.data = 7
    return this.data.toString()
  }
  method(): String { return super.method() + "/B" }
  static sdata: Int = 10
  static get svalue(): Int { return 99 }
  static set svalue(x: Int) { this.sdata = -1 }
  static sbump(): Int { super.svalue += 2; return super.svalue }
  static ssetDirect(v: Int): void { super.svalue = v }
  static smethod(): String { return super.smethod() + "/sB" }
}

class C extends B {
  data: Int = 100
  method(): String { return super.method() + "/C:" + this.data.toString() }
  static smethod(): String {
    return super.smethod() + "/sC:" + this.sdata.toString()
  }
}

const b = new B()
Console.info(b.bump().toString())
Console.info(b.data.toString())
b.setDirect(10)
Console.info(b.data.toString())
Console.info(b.fieldWrite())
Console.info(b.method())
Console.info(B.sbump().toString())
Console.info(A.sdata.toString() + ":" + B.sdata.toString())
B.ssetDirect(20)
Console.info(A.sdata.toString() + ":" + B.sdata.toString())
Console.info(new C().method())
Console.info(C.smethod())

class D extends A {
  static fieldSuper(): String {
    super.sdata = 7
    return super.sdata.toString() + ":" +
      A.sdata.toString() + ":" + this.sdata.toString()
  }
}
Console.info(D.fieldSuper())
"#,
        "super-accessor-dispatch",
    );
    assert_success(&output);
    assert_eq!(
        output.stdout,
        "12\n12\n10\n7\nA:7/B\n12\n1:12\n1:20\nA:100/B/C:100\nsA:20/sB/sC:20\n7:1:7\n"
    );
}

#[test]
fn construct_signature_variables_support_ordinary_and_new_calls() {
    let output = run_source(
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
        "construct-signature-call",
    );
    assert_success(&output);
    assert_eq!(output.stdout, "11\n12\n13\n");
}
