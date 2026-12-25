//! Differential tests comparing the JavaScript and C11 native backends.
//!
//! Every case lowers the same TSP program through `tsp-backend-js` and
//! `tsp-backend-c`.  The JavaScript output runs on Node.js while the emitted C11
//! is compiled by `clang` with `-Wall -Wextra -Werror` and ASan/UBSan enabled,
//! then both programs are executed and compared byte-for-byte on stdout and
//! exit-code success/failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_c::{compile_c_to_binary, compile_model_to_c, NativeOptions};
use tsp_diagnostics::render_all;
use tsp_sema::{
    ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget, SemanticModel,
};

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
        let safe_label: String = label
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let path = std::env::temp_dir().join(format!(
            "tsp-parity-{safe_label}-{}-{timestamp}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary parity directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProgramOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn capture(output: Output) -> ProgramOutput {
    ProgramOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn native_options() -> NativeOptions {
    NativeOptions {
        opt_level: 0,
        sanitize: true,
        use_boehm_gc: Some(false),
    }
}

fn render_model_errors(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

/// Compiles and runs `model` through both backends, then asserts that stdout
/// and exit codes match exactly.
fn run_js_native_parity(model: &SemanticModel, label: &str) -> ProgramOutput {
    if !tsp_ir::has_user_macros(model) {
        assert!(
            !model.has_errors(),
            "semantic errors for {label}:\n{}",
            render_model_errors(model)
        );
    }

    let dir = TempDir::new(label);

    let js = tsp_backend_js::compile_model(model);
    if js.diagnostics.has_errors() {
        let diagnostics = js.diagnostics.clone().into_vec();
        panic!(
            "JavaScript backend errors for {label}:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let js_path = dir.path().join("program.mjs");
    fs::write(&js_path, &js.code).expect("write JavaScript output");
    let js_output = capture(
        Command::new("node")
            .arg(&js_path)
            .output()
            .expect("execute node for JavaScript output"),
    );

    let native = compile_model_to_c(model);
    if native.diagnostics.has_errors() {
        let diagnostics = native.diagnostics.clone().into_vec();
        panic!(
            "native backend errors for {label}:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let native_path = dir
        .path()
        .join(format!("program-native{}", std::env::consts::EXE_SUFFIX));
    compile_c_to_binary(&native.code, &native_path, &native_options()).unwrap_or_else(|error| {
        panic!(
            "native compilation failed for {label}: {error}\n--- generated C ---\n{}",
            native.code
        )
    });
    let native_output = capture(
        Command::new(&native_path)
            .output()
            .expect("execute compiled native binary"),
    );

    assert_eq!(
        native_output.stdout, js_output.stdout,
        "stdout mismatch for {label}\nJavaScript stderr:\n{}\nNative stderr:\n{}",
        js_output.stderr, native_output.stderr
    );
    assert_eq!(
        native_output.code, js_output.code,
        "exit code mismatch for {label}\nJavaScript stdout:\n{}\nJavaScript stderr:\n{}\nNative stdout:\n{}\nNative stderr:\n{}",
        js_output.stdout, js_output.stderr, native_output.stdout, native_output.stderr
    );
    assert_eq!(
        native_output.code.is_some_and(|code| code == 0),
        js_output.code.is_some_and(|code| code == 0),
        "success/failure mismatch for {label}: JavaScript={:?}, native={:?}",
        js_output.code,
        native_output.code
    );
    native_output
}

/// Asserts that `source` produces byte-identical stdout and the same exit code
/// on Node.js and on the sanitized native binary.
fn assert_js_native_parity(source: &str) {
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, "parity");
    assert_eq!(
        output.code,
        Some(0),
        "program failed\nstdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
}

/// Asserts JS/native parity and a successful run, returning the shared stdout.
fn parity_stdout(source: &str, label: &str) -> String {
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, label);
    assert_eq!(
        output.code,
        Some(0),
        "program failed for {label}\nstdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
    output.stdout
}

/// Like [`assert_js_native_parity`], but also requires both runtimes to fail.
fn assert_js_native_parity_failure(source: &str, label: &str) -> ProgramOutput {
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, label);
    assert_ne!(
        output.code,
        Some(0),
        "expected a non-zero exit code for {label}\nstdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
    output
}

/// Writes a multi-file project into a temporary directory, analyzes its entry
/// module from disk, and asserts JS/native parity.
fn assert_project_parity(files: &[(&str, &str)], entry: &str) {
    let dir = TempDir::new("project");
    for (relative_path, source) in files {
        let path = dir.path().join(relative_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create module directory");
        }
        fs::write(&path, source).expect("write module source");
    }
    let entry_path = dir.path().join(entry);
    let model = SemanticModel::analyze_disk_file(&entry_path)
        .unwrap_or_else(|error| panic!("semantic analysis failed for {entry}: {error:?}"));
    let output = run_js_native_parity(&model, "project");
    assert_eq!(
        output.code,
        Some(0),
        "project failed\nstdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
}

#[test]
fn int_float_arithmetic_bitwise_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"

function main(): void {
  const a = 7 / 2
  const b = -7 / 2
  const c = (5 & 3) | 8
  const d = 1 << 4
  const e = -8 >> 1
  const f = 7 ^ 3
  const g = ~5
  const h = -1 >>> 1
  const i = 7 % 3
  const j = -7 % 3
  const fl: Float = 1.0 / 4.0
  const fg: Float = 2.5 + 1.25
  const fh: Float = 5.0 * 1.5
  const fi: Float = 7.5 / 2.5
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
  Console.info(d.toString())
  Console.info(e.toString())
  Console.info(f.toString())
  Console.info(g.toString())
  Console.info(h.toString())
  Console.info(i.toString())
  Console.info(j.toString())
  Console.info(fl.toString())
  Console.info(fg.toString())
  Console.info(fh.toString())
  Console.info(fi.toString())
  Console.info(Float.getNaN().toString())
  Console.info(Float.getPositiveInfinity().toString())
  Console.info(Float.getNegativeInfinity().toString())
}

main()
"#,
    );
}

#[test]
fn int_traps_penetrate_async_try_catch_parity() {
    let division = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function divide(a: Int, b: Int): Promise<Int, Error> {
  try {
    return a / b
  } catch (e) {
    Console.info("caught division")
    return 0
  }
}

function main(): void {
  Console.info("start")
  divide(1, 0)
}

main()
"#;
    let output = assert_js_native_parity_failure(division, "division-trap");
    assert_eq!(output.stdout, "start\n");

    let overflow = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function add(a: Int, b: Int): Promise<Int, Error> {
  try {
    return a + b
  } catch (e) {
    Console.info("caught overflow")
    return 0
  }
}

function main(): void {
  Console.info("start")
  add(Int.getMaxValue(), 1)
}

main()
"#;
    let output = assert_js_native_parity_failure(overflow, "overflow-trap");
    assert_eq!(output.stdout, "start\n");
}

#[test]
fn static_function_overloads_parity() {
    assert_js_native_parity(
        r#"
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
"#,
    );
}

#[test]
fn operator_protocol_addition_parity() {
    assert_js_native_parity(
        r#"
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
"#,
    );
}

#[test]
fn inheritance_default_interface_and_bound_method_parity() {
    assert_js_native_parity(
        r#"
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
  public tag: String

  constructor(label: String) {
    super(label)
    this.tag = "child:" + label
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
  Console.info(b.tag)
  Console.info(b.label)
  Console.info((a instanceof Base).toString())
  Console.info((b instanceof Base).toString())
  Console.info((b instanceof Child).toString())
  Console.info((a instanceof Child).toString())
}

main()
"#,
    );
}

#[test]
fn base_and_derived_field_initializer_order_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"

class Base {
  public base: Int = 1
  public order: String = "base-field"

  constructor() {
    this.order = this.order + ",base-ctor"
  }
}

class Derived extends Base {
  public derived: Int = this.base + 10
  public tag: String = "derived-field"

  constructor() {
    super()
    this.order = this.order + ",derived-ctor"
  }
}

class ImplicitDerived extends Base {
  public extra: Int = 7
}

function main(): void {
  const d = new Derived()
  Console.info(d.base.toString())
  Console.info(d.derived.toString())
  Console.info(d.order)
  Console.info(d.tag)
  const i = new ImplicitDerived()
  Console.info(i.base.toString())
  Console.info(i.extra.toString())
  Console.info(i.order)
}

main()
"#,
    );
}

#[test]
fn tagged_enum_match_guards_or_patterns_and_block_tail_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"

enum Option<T> {
  Some(value: T),
  None()
}

function classify(input: Option<Int>): String {
  return match (input) {
    Option.Some(value) if (value > 10) => {
      const doubled = value * 2
      "big:" + doubled.toString()
    },
    Option.Some(value) => "small:" + value.toString(),
    Option.None() => "none"
  }
}

function bucket(n: Int): String {
  return match (n) {
    (1 || 2) => "small",
    (3 || 4) => "mid",
    _ => "other"
  }
}

function main(): void {
  Console.info(classify(Option.Some(12)))
  Console.info(classify(Option.Some(5)))
  Console.info(classify(Option.None()))
  Console.info(bucket(2))
  Console.info(bucket(4))
  Console.info(bucket(8))
}

main()
"#,
    );
}

#[test]
fn using_lifo_disposal_parity() {
    assert_js_native_parity(
        r#"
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
"#,
    );
}

#[test]
fn trailing_closures_and_capture_parity() {
    assert_js_native_parity(
        r#"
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
"#,
    );
}

#[test]
fn array_methods_iteration_and_bounds_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const arr: Array<Int> = [10, 20, 30]
  Console.info(arr.length.toString())
  Console.info(arr[1].toString())
  Console.info((arr.at(-1) ?? 0).toString())
  Console.info((arr.at(9) ?? 77).toString())
  arr.push(40)
  Console.info(arr.length.toString())
  Console.info(arr.join("-"))
  const sliced = arr.slice(1, 3)
  Console.info(sliced.join(","))
  Console.info(arr.includes(30).toString())
  Console.info(arr.includes(99).toString())
  const dbl: Array.Mapper<Int, Int, Array<Int>> = (v: Int, i: Int, a: Array<Int>): Int => v + i
  const mapped = arr.map(dbl)
  Console.info(mapped.join(","))
  const even: Array.Predicate<Int, Array<Int>> = (v: Int, i: Int, a: Array<Int>): Boolean => v % 20 == 0
  const filtered = arr.filter(even)
  Console.info(filtered.join(","))
  let total = 0
  for (const x of arr) {
    total = total + x
  }
  Console.info(total.toString())
  const last = arr.pop()
  Console.info((last ?? 0).toString())
  Console.info(arr.length.toString())
}

main()
"#,
    );

    let out_of_bounds = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const arr: Array<Int> = [10, 20, 30]
  Console.info("before")
  let index: Int = 5
  Console.info(arr[index].toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(out_of_bounds, "array-out-of-bounds");
    assert_eq!(output.stdout, "before\n");
}

#[test]
fn map_and_set_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Map, Set } from "std/collections"

function main(): void {
  const m = new Map<String, Int>()
  m.set("a", 1).set("b", 2)
  m.set("a", 3)
  Console.info(m.size.toString())
  Console.info((m.get("a") ?? 0).toString())
  Console.info((m.get("missing") ?? 99).toString())
  Console.info(m.has("b").toString())
  Console.info(m.delete("b").toString())
  Console.info(m.delete("b").toString())
  Console.info(m.size.toString())
  Console.info((m.get("b") ?? 7).toString())
  m.clear()
  Console.info(m.size.toString())

  const s = new Set<Int>()
  s.add(1).add(2).add(1)
  Console.info(s.size.toString())
  Console.info(s.has(2).toString())
  Console.info(s.delete(1).toString())
  Console.info(s.has(1).toString())
  Console.info(s.size.toString())
  s.clear()
  Console.info(s.size.toString())

  const nanKeys = new Map<Float, Int>()
  nanKeys.set(Float.getNaN(), 5)
  Console.info(nanKeys.has(Float.getNaN()).toString())
  Console.info((nanKeys.get(Float.getNaN()) ?? 0).toString())
  Console.info(nanKeys.size.toString())
}

main()
"#,
    );
}

#[test]
fn async_await_promise_try_catch_finally_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

const logFin: Promise.FinallyHandler<void> = (): void => {
  Console.info("fin")
}

const logFin2: Promise.FinallyHandler<void> = (): void => {
  Console.info("fin2")
}

async function failDirect(): Promise<Int, Error> {
  const x = await Promise.reject(Error("direct"))
  return x
}

async function caught(): Promise<Int> {
  let result = 0
  try {
    const x = await Promise.reject(Error("boom"))
    result = x
  } catch (e) {
    Console.info("caught")
    result = 7
  } finally {
    Console.info("finally")
  }
  return result
}

async function main(): Promise<void> {
  Console.info((await Promise.resolve(5)).toString())
  const add3: Promise.Handler<Int, Int> = (v: Int): Int => v + 3
  const p = Promise.resolve(2).then(add3).finally(logFin)
  Console.info((await p).toString())
  const handle: Promise.Handler<Error, String> = (e: Error): String => "handled:" + e.message
  const r = Promise.reject(Error("oops")).catch(handle).finally(logFin2)
  Console.info(await r)
  Console.info((await caught()).toString())
  try {
    const bad = await failDirect()
    Console.info(bad.toString())
  } catch (e) {
    Console.info("outer")
  }
  const all = await Promise.all<Promise<Int>, void>([Promise.resolve(1), Promise.resolve(2), Promise.resolve(3)])
  Console.info(all.join(","))
  Console.info("done")
}

main()
"#,
    );
}

#[test]
fn unhandled_promise_rejection_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  Console.info("before")
  Promise.reject<never, Error>(Error("unhandled"))
}

main()
"#;
    let output = assert_js_native_parity_failure(source, "unhandled-rejection");
    assert_eq!(output.stdout, "before\n");
}

#[test]
fn multi_module_imports_math_and_console_parity() {
    let math_utils = r#"
export function doubleValue(value: Int): Int {
  return value * 2
}

export function addValues(a: Int, b: Int): Int {
  return a + b
}
"#;
    let text_utils = r#"
export function label(name: String, value: Int): String {
  return name + "=" + value.toString()
}
"#;
    let main = r#"
import { Console } from "std/process"
import { getPi, floor } from "std/math"
import { doubleValue, addValues } from "./math_utils"
import { label } from "./text_utils"

function main(): void {
  const doubled = doubleValue(21)
  const x: Int = doubled
  const sum = addValues(x, 8)
  Console.info(sum.toString())
  Console.info(label("total", sum))
  const pi: Float = getPi()
  Console.info(pi.toString())
  const value: Float = 3.7
  Console.info(floor(value).toString())
}

main()
"#;
    assert_project_parity(
        &[
            ("math_utils.tsp", math_utils),
            ("text_utils.tsp", text_utils),
            ("main.tsp", main),
        ],
        "main.tsp",
    );
}

#[test]
fn constructor_parameter_properties_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class Base {
  constructor(public base: Int) {}
}

class Vec2 extends Base {
  constructor(public x: Int, public readonly y: Int) {
    super(x + 1)
  }

  sum(): Int {
    return this.x + this.y + this.base
  }
}

function main(): void {
  const v = Vec2(3, 4)
  Console.info(v.x.toString())
  Console.info(v.y.toString())
  Console.info(v.base.toString())
  Console.info(v.sum().toString())
}

main()
"#,
        "constructor-parameter-properties",
    );
    assert_eq!(stdout, "3\n4\n4\n11\n");
}

#[test]
fn async_catch_binding_error_message_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  try {
    await Promise.reject(Error("boom"))
  } catch (e) {
    Console.info(e.message)
  }
}

main()
"#,
        "async-catch-binding",
    );
    assert_eq!(stdout, "boom\n");
}

#[test]
fn array_first_index_of_and_negative_zero_string_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

function main(): void {
  const items = [10, 20, 30, 20]
  Console.info(items.firstIndexOf(20).toString())
  Console.info(items.firstIndexOf(20, 2).toString())
  Console.info(items.firstIndexOf(99).toString())

  const zero: Float = -0.0
  Console.info(zero.toString())
  Console.info(`value=${zero}`)
}

main()
"#,
        "first-index-of-negative-zero",
    );
    assert_eq!(stdout, "1\n3\n-1\n0\nvalue=0\n");
}

#[test]
fn for_in_key_names_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class Point {
  constructor(public x: Int, public y: Int) {}
}

function main(): void {
  const point = Point(1, 2)
  for (const key in point) {
    Console.info("point:" + key)
  }
  const items = [10, 20, 30]
  for (const key in items) {
    Console.info("array:" + key)
  }
  const text = "abc"
  for (const key in text) {
    Console.info("string:" + key)
  }
}

main()
"#,
        "for-in-keys",
    );
    assert_eq!(
        stdout,
        "point:x\npoint:y\narray:0\narray:1\narray:2\nstring:0\nstring:1\nstring:2\n"
    );
}

#[test]
fn conditional_compilation_platform_parity() {
    let source = r#"
import { Console } from "std/process"
import { Platform, PlatformTarget, Architecture, ArchitectureTarget } from "std"

@Platform(PlatformTarget.MacOS)
function platformLabel(): String {
  return "darwin"
}

@Platform(PlatformTarget.Linux)
function platformLabel(): String {
  return "linux"
}

@Architecture(ArchitectureTarget.ARM64)
function archLabel(): String {
  return "arm64"
}

@Architecture(ArchitectureTarget.X64)
function archLabel(): String {
  return "x64"
}

function main(): void {
  Console.info(platformLabel() + "-" + archLabel())
}

main()
"#;
    let mac_target = CompilationTarget {
        platform: PlatformTarget::MacOS,
        architecture: ArchitectureTarget::ARM64,
        evaluation: EvaluationPhase::Runtime,
    };
    let mac_model = SemanticModel::analyze_file_with_target("main.tsp", source, mac_target);
    let mac_out = run_js_native_parity(&mac_model, "cond-macos-arm64");
    assert_eq!(mac_out.code, Some(0));
    assert_eq!(mac_out.stdout, "darwin-arm64\n");

    let linux_target = CompilationTarget {
        platform: PlatformTarget::Linux,
        architecture: ArchitectureTarget::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    let linux_model = SemanticModel::analyze_file_with_target("main.tsp", source, linux_target);
    let linux_out = run_js_native_parity(&linux_model, "cond-linux-x64");
    assert_eq!(linux_out.code, Some(0));
    assert_eq!(linux_out.stdout, "linux-x64\n");
}

#[test]
fn generator_range_for_of_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Generator } from "std/collections"

function* range(start: Int, end: Int): Generator<Int> {
  let current = start
  while (current < end) {
    yield current
    current = current + 1
  }
}

function main(): void {
  let sum = 0
  for (const n of range(1, 6)) {
    Console.info("v:" + n.toString())
    sum = sum + n
  }
  Console.info("sum:" + sum.toString())
}

main()
"#,
        "generator-range-for-of",
    );
    assert_eq!(stdout, "v:1\nv:2\nv:3\nv:4\nv:5\nsum:15\n");
}

#[test]
fn generator_yield_star_delegation_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Generator } from "std/collections"

function* inner(): Generator<Int, Int> {
  yield 10
  yield 20
  return 99
}

function* outer(): Generator<Int> {
  yield 1
  const ret = yield* inner()
  yield ret
  yield* [100, 200]
  yield 999
}

function main(): void {
  for (const x of outer()) {
    Console.info(x.toString())
  }
}

main()
"#,
        "generator-yield-star",
    );
    assert_eq!(stdout, "1\n10\n20\n99\n100\n200\n999\n");
}

#[test]
fn generator_manual_next_and_return_value_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Generator, IteratorResult } from "std/collections"

function* steps(): Generator<String, Int> {
  Console.info("start")
  yield "first"
  Console.info("mid")
  yield "second"
  Console.info("end")
  return 42
}

function describe(step: IteratorResult<String, Int>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v,
    IteratorResult.Done(r) => "done:" + (r === undefined ? "undef" : r.toString())
  }
}

function main(): void {
  const g = steps()
  Console.info("created")
  Console.info(describe(g.next()))
  Console.info(describe(g.next()))
  Console.info(describe(g.next()))
  Console.info(describe(g.next()))
}

main()
"#,
        "generator-manual-next",
    );
    assert_eq!(
        stdout,
        "created\nstart\nyield:first\nmid\nyield:second\nend\ndone:42\ndone:undef\n"
    );
}

#[test]
fn generator_early_break_and_using_dispose_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Generator, IteratorResult } from "std/collections"

function* tracked(tag: String): Generator<Int> {
  try {
    yield 1
    yield 2
    yield 3
  } finally {
    Console.info("finally:" + tag)
  }
}

function runUsing(): void {
  using g = tracked("using")
  const first = g.next()
  match (first) {
    IteratorResult.Yield(v) => Console.info("u:" + v.toString()),
    IteratorResult.Done(_) => Console.info("u:done")
  }
  g.dispose()
  g.dispose()
}

function main(): void {
  for (const v of tracked("break")) {
    Console.info("b:" + v.toString())
    if (v === 2) {
      break
    }
  }
  runUsing()
}

main()
"#,
        "generator-dispose-parity",
    );
    assert_eq!(stdout, "b:1\nb:2\nfinally:break\nu:1\nfinally:using\n");
}

#[test]
fn generator_method_and_nested_yield_star_dispose_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Generator } from "std/collections"

class Counter {
  constructor(private prefix: String) {}

  *inner(): Generator<String> {
    try {
      yield this.prefix + ":a"
      yield this.prefix + ":b"
    } finally {
      Console.info(this.prefix + ":inner-clean")
    }
  }

  *outer(): Generator<String> {
    try {
      yield* this.inner()
      yield this.prefix + ":after"
    } finally {
      Console.info(this.prefix + ":outer-clean")
    }
  }
}

function main(): void {
  const c = Counter("c1")
  for (const item of c.outer()) {
    Console.info("got:" + item)
    break
  }
}

main()
"#,
        "generator-method-nested-dispose",
    );
    assert_eq!(stdout, "got:c1:a\nc1:inner-clean\nc1:outer-clean\n");
}

#[test]
fn macro_quote_codegen_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import { Node } from "std/ast"

macro build(fn: Node, bonus: Int): Node[] {
  const prefix = "function "
  const stem = fn.name
  return [
    quote { ${prefix}${stem}A(): Int { return ${bonus} } },
    quote { ${prefix}${stem}B(): Int { return 40 } }
  ]
}

@build(2)
function unused(): Int { return 0 }

function main(): void {
  Console.info((unusedA() + unusedB()).toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-quote-codegen");
    assert_eq!(stdout, "42\n");
}

#[test]
fn macro_context_platform_codegen_parity() {
    let source = r#"
import { Console } from "std/process"
import { Node, useMacroContext } from "std/ast"

macro platformValue(fn: Node): Node {
  const prefix = "function "
  const platform = useMacroContext().getPlatformTarget()
  return quote { ${prefix}${fn.name}Value(): Int { return ${platform} } }
}

@platformValue
function placeholder(): Int { return 0 }

function main(): void {
  Console.info(placeholderValue().toString())
}

main()
"#;

    let macos_model = SemanticModel::analyze_file_with_target(
        "main.tsp",
        source,
        CompilationTarget {
            platform: PlatformTarget::MacOS,
            architecture: ArchitectureTarget::X64,
            evaluation: EvaluationPhase::Runtime,
        },
    );
    let macos = run_js_native_parity(&macos_model, "macro-platform-macos");
    assert_eq!(macos.code, Some(0), "{}", macos.stderr);
    assert_eq!(macos.stdout, "1\n");

    let linux_model = SemanticModel::analyze_file_with_target(
        "main.tsp",
        source,
        CompilationTarget {
            platform: PlatformTarget::Linux,
            architecture: ArchitectureTarget::X64,
            evaluation: EvaluationPhase::Runtime,
        },
    );
    let linux = run_js_native_parity(&linux_model, "macro-platform-linux");
    assert_eq!(linux.code, Some(0), "{}", linux.stderr);
    assert_eq!(linux.stdout, "2\n");
}
