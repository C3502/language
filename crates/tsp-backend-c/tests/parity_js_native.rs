//! Differential tests comparing the JavaScript and C11 native backends.
//!
//! Every case lowers the same TSP program through `tsp-backend-js` and
//! `tsp-backend-c`.  The JavaScript output runs on Node.js while the emitted C11
//! is compiled by `clang` with `-Wall -Wextra -Werror` and ASan/UBSan enabled,
//! then both programs are executed and compared byte-for-byte on stdout and
//! exit-code success/failure.

mod common;
use common::{compile_model_to_c, compile_model_to_js};

use std::ffi::OsStr;
#[cfg(unix)]
use std::ffi::OsString;
use std::fs;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_c::{compile_c_to_binary, NativeOptions};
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
        interrupt: None,
    }
}

fn render_model_errors(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

/// Compiles and runs `model` through both backends, then asserts that stdout
/// and exit codes match exactly.
fn run_js_native_parity(model: &SemanticModel, label: &str) -> ProgramOutput {
    run_js_native_parity_with_tz(model, label, None)
}

fn run_js_native_parity_with_tz(
    model: &SemanticModel,
    label: &str,
    timezone: Option<&OsStr>,
) -> ProgramOutput {
    let env = timezone.map(|tz| ("TZ", Some(tz)));
    run_js_native_parity_with_env(model, label, env.as_slice())
}

fn run_js_native_parity_with_env(
    model: &SemanticModel,
    label: &str,
    env: &[(&str, Option<&OsStr>)],
) -> ProgramOutput {
    if !tsp_macro::has_user_macros(model) {
        assert!(
            !model.has_errors(),
            "semantic errors for {label}:\n{}",
            render_model_errors(model)
        );
    }

    let dir = TempDir::new(label);

    let js = compile_model_to_js(model);
    if js.diagnostics.has_errors() {
        let diagnostics = js.diagnostics.clone().into_vec();
        panic!(
            "JavaScript backend errors for {label}:\n{}",
            render_all(&diagnostics, model.sources())
        );
    }
    let js_path = dir.path().join("program.mjs");
    fs::write(&js_path, &js.code).expect("write JavaScript output");
    let mut js_command = Command::new("node");
    js_command.arg(&js_path);
    configure_environment(&mut js_command, env);
    let js_output = capture(
        js_command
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
    let mut native_command = Command::new(&native_path);
    configure_environment(&mut native_command, env);
    let native_output = capture(
        native_command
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

fn configure_environment(command: &mut Command, env: &[(&str, Option<&OsStr>)]) {
    for (name, value) in env {
        if let Some(value) = value {
            command.env(name, value);
        } else {
            command.env_remove(name);
        }
    }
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

fn parity_stdout_with_tz(source: &str, label: &str, timezone: &str) -> String {
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity_with_tz(&model, label, Some(OsStr::new(timezone)));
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
/// module from disk, asserts JS/native parity and a successful run, and
/// returns the shared stdout.
fn assert_project_parity(files: &[(&str, &str)], entry: &str) -> String {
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
    output.stdout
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
fn hashable_and_equatable_map_set_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Map, Set } from "std/collections"
import { Equatable } from "std/operator"
import { Hashable } from "std/types"

class EqualsOnly implements Equatable<EqualsOnly> {
  public id: Int

  constructor(id: Int) {
    this.id = id
  }

  equals(operand: EqualsOnly): Boolean {
    return this.id == operand.id
  }
}

class HashById implements Hashable {
  public id: Int

  constructor(id: Int) {
    this.id = id
  }

  equals(operand: HashById): Boolean {
    return this.id == operand.id
  }

  hashCode(): Int {
    return this.id
  }
}

function main(): void {
  const e1 = new EqualsOnly(5)
  const e2 = new EqualsOnly(5)
  Console.info((e1 == e2).toString())
  const em = new Map<EqualsOnly, Int>()
  em.set(e1, 1).set(e2, 2)
  Console.info(em.size.toString())
  Console.info((em.get(e1) ?? 0).toString())
  Console.info((em.get(e2) ?? 0).toString())
  const es = new Set<EqualsOnly>()
  es.add(e1).add(e2)
  Console.info(es.size.toString())
  es.add(e1)
  Console.info(es.size.toString())

  const h1 = new HashById(7)
  const h2 = new HashById(7)
  Console.info((h1 == h2).toString())
  const hm = new Map<HashById, Int>()
  hm.set(h1, 10).set(h2, 20)
  Console.info(hm.size.toString())
  Console.info((hm.get(h1) ?? 0).toString())
  Console.info(hm.has(h2).toString())
  const hs = new Set<HashById>()
  hs.add(h1).add(h2)
  Console.info(hs.size.toString())
  Console.info(hs.has(h2).toString())
}

main()
"#,
        "hashable-equatable",
    );
    assert_eq!(stdout, "true\n2\n1\n2\n2\n2\ntrue\n1\n20\ntrue\n1\ntrue\n");
}

#[test]
fn primitive_hash_codes_and_same_value_zero_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Map, Set } from "std/collections"

function main(): void {
  const i: Int = 42
  const neg: Int = -9876543210
  const f: Float = 1.5
  const f2: Float = 1.5
  const negZero: Float = -0.0
  const zero: Float = 0.0
  const nan1: Float = Float.getNaN()
  const nan2: Float = Float.getNaN()
  const text: String = "héllo😀"
  const same: String = "héllo😀"
  const yes: Boolean = true
  const no: Boolean = false

  Console.info((i.hashCode() == 42).toString())
  Console.info((neg.hashCode() == neg).toString())
  Console.info((yes.hashCode() == 1).toString())
  Console.info((no.hashCode() == 0).toString())
  Console.info((text.hashCode() == same.hashCode()).toString())
  Console.info((f.hashCode() == f2.hashCode()).toString())
  Console.info((negZero.hashCode() == zero.hashCode()).toString())
  Console.info((nan1.hashCode() == nan2.hashCode()).toString())
  Console.info(i.hashCode().toString())
  Console.info(neg.hashCode().toString())
  Console.info(f.hashCode().toString())
  Console.info(negZero.hashCode().toString())
  Console.info(nan1.hashCode().toString())
  Console.info(text.hashCode().toString())
  Console.info(yes.hashCode().toString())
  Console.info(no.hashCode().toString())

  const signed = new Map<Float, Int>()
  signed.set(nan1, 11)
  signed.set(nan2, 12)
  signed.set(negZero, 21)
  signed.set(zero, 22)
  Console.info(signed.size.toString())
  Console.info((signed.get(nan2) ?? 0).toString())
  Console.info((signed.get(negZero) ?? 0).toString())
  Console.info((signed.get(zero) ?? 0).toString())

  const values = new Set<Float>()
  values.add(nan1).add(nan2).add(negZero).add(zero)
  Console.info(values.size.toString())
  Console.info(values.has(nan2).toString())
  Console.info(values.has(negZero).toString())
  Console.info(values.has(zero).toString())
}

main()
"#,
        "primitive-hash",
    );
    assert_eq!(
        stdout,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n42\n-9876543210\n4609434219686920192\n0\n9221120239188049920\n-3965788303526670579\n1\n0\n2\n12\n22\n22\n2\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn map_set_standard_methods_and_stress_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Map, Set } from "std/collections"

function main(): void {
  const small = new Map<Int, String>()
  small.set(1, "one").set(2, "two")
  let trace: String = ""
  const visitMap: Map.Callback<Int, String, Map<Int, String>> =
    (value: String, key: Int, source: Map<Int, String>): void => {
      trace = trace + key.toString() + "=" + value + ":" + source.size.toString() + ";"
      return
    }
  small.forEach(visitMap)
  Console.info(trace)

  let keyTrace: String = ""
  for (const key of small.keys()) {
    keyTrace = keyTrace + key.toString() + ","
  }
  Console.info(keyTrace)
  let valueTrace: String = ""
  for (const value of small.values()) {
    valueTrace = valueTrace + value + ","
  }
  Console.info(valueTrace)
  let entryTrace: String = ""
  for (const entry of small.entries()) {
    entryTrace = entryTrace + entry[0].toString() + ":" + entry[1] + ","
  }
  Console.info(entryTrace)
  const smallClone = small.clone()
  smallClone.set(3, "three")
  small.set(1, "ONE")
  Console.info(small.size.toString())
  Console.info(smallClone.size.toString())
  Console.info((smallClone.get(1) ?? ""))
  Console.info((smallClone.get(3) ?? ""))
  Console.info((small.get(1) ?? ""))

  const set = new Set<String>()
  set.add("a").add("b")
  let setTrace: String = ""
  const visitSet: Set.Callback<String, Set<String>> =
    (value: String, valueAgain: String, source: Set<String>): void => {
      setTrace = setTrace + value + "/" + valueAgain + ":" + source.size.toString() + ";"
      return
    }
  set.forEach(visitSet)
  Console.info(setTrace)
  let setKeyTrace: String = ""
  for (const key of set.keys()) {
    setKeyTrace = setKeyTrace + key
  }
  let setValueTrace: String = ""
  for (const value of set.values()) {
    setValueTrace = setValueTrace + value
  }
  let setEntryTrace: String = ""
  for (const entry of set.entries()) {
    setEntryTrace = setEntryTrace + entry[0] + entry[1]
  }
  Console.info(setKeyTrace)
  Console.info(setValueTrace)
  Console.info(setEntryTrace)
  const setClone = set.clone()
  setClone.add("c")
  Console.info(set.size.toString())
  Console.info(setClone.size.toString())
  Console.info(setClone.has("c").toString())

  const bigMap = new Map<Int, Int>()
  for (let i = 0; i < 2000; i = i + 1) {
    bigMap.set(i, i * 3)
  }
  for (let i = 0; i < 2000; i = i + 2) {
    bigMap.delete(i)
  }
  let sum: Int = 0
  let seen: Int = 0
  for (const entry of bigMap.entries()) {
    seen = seen + 1
    sum = sum + entry[1]
  }
  Console.info(bigMap.size.toString())
  Console.info(seen.toString())
  Console.info(sum.toString())
  for (let i = 0; i < 2000; i = i + 2) {
    bigMap.set(i, i)
  }
  Console.info(bigMap.size.toString())
  const bigClone = bigMap.clone()
  Console.info(bigClone.size.toString())
  Console.info((bigClone.get(1998) ?? -1).toString())
  for (let i = 0; i < 2000; i = i + 1) {
    bigMap.delete(i)
  }
  Console.info(bigMap.size.toString())

  const bigSet = new Set<Int>()
  for (let i = 0; i < 2000; i = i + 1) {
    bigSet.add(i)
  }
  for (let i = 0; i < 2000; i = i + 3) {
    bigSet.delete(i)
  }
  Console.info(bigSet.size.toString())
  for (let i = 0; i < 2000; i = i + 3) {
    bigSet.add(i)
  }
  Console.info(bigSet.size.toString())
  let setSum: Int = 0
  for (const value of bigSet.values()) {
    setSum = setSum + value
  }
  Console.info(setSum.toString())
  const setCopy = bigSet.clone()
  Console.info(setCopy.size.toString())
  for (let i = 0; i < 2000; i = i + 1) {
    bigSet.delete(i)
  }
  Console.info(bigSet.size.toString())
}

main()
"#,
        "map-set-methods-stress",
    );
    assert_eq!(
        stdout,
        "1=one:2;2=two:2;\n1,2,\none,two,\n1:one,2:two,\n2\n3\none\nthree\nONE\na/a:2;b/b:2;\nab\nab\naabb\n2\n3\ntrue\n1000\n1000\n3000000\n2000\n2000\n1998\n0\n1333\n2000\n1999000\n2000\n0\n"
    );
}

#[test]
fn array_from_map_group_by_and_flat_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Array, Map } from "std/collections"

const mapped: Array<Int> = Array.from([1, 2], (value: Int, index: Int): Int =>
  value * 2 + index)
Console.info(mapped[0].toString() + "," + mapped[1].toString())

const grouped = Map.groupBy([1, 2, 3], (value: Int, _index: Int): Int =>
  value % 2)
Console.info(grouped.size.toString())
Console.info(grouped.get(0)?.[0]?.toString() ?? "missing")
Console.info(grouped.get(1)?.[0]?.toString() ?? "missing")

const flattened: Array<Int> = [[1, [2]], 3].flat()
Console.info(flattened[0].toString() + "," + flattened[1].toString() + "," +
  flattened[2].toString())
"#,
        "array-from-map-group-by-flat",
    );
    assert_eq!(stdout, "2,5\n2\n2\n1\n1,2,3\n");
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
fn concurrent_async_microtasks_interleave_in_js_order_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Promise } from "std/async"

async function worker(name: String): Promise<Int> {
  let last = 0
  for (let i: Int = 1; i <= 3; i = i + 1) {
    await Promise.resolve(0)
    Console.info(name + i.toString())
    last = i
  }
  return last
}

async function main(): Promise<void> {
  const a = worker("A")
  const b = worker("B")
  const values = await Promise.all<Promise<Int>, void>([a, b])
  Console.info("done:" + values.join(","))
}

await main()
"#,
        "concurrent-async-microtasks",
    );
    assert_eq!(stdout, "A1\nB1\nA2\nB2\nA3\nB3\ndone:3,3\n");
}

#[test]
fn concurrent_async_timers_complete_in_deadline_order_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"

async function sleeper(name: String, ms: Int): Promise<String> {
  await Timer.sleep(ms)
  Console.info(name)
  return name
}

async function main(): Promise<void> {
  const slow = sleeper("slow", 120)
  const fast = sleeper("fast", 30)
  const values = await Promise.all<Promise<String>, void>([slow, fast])
  Console.info(values.join(","))
}

await main()
"#,
        "concurrent-async-timers",
    );
    assert_eq!(stdout, "fast\nslow\nslow,fast\n");
}

#[test]
fn async_try_catch_finally_and_await_using_across_suspension_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise, Timer } from "std/async"
import { type Disposable } from "std/types"

class AsyncGuard implements Disposable<Promise<void>> {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  dispose(): Promise<void> {
    const log: Promise.Handler<Int, void> = (_value: Int): void => {
      Console.info("dispose " + this.label)
    }
    return Promise.resolve(0).then(log)
  }
}

async function directReturn(): Promise<String | Promise<String, Error>, Error> {
  try {
    Console.info("direct:try")
    return Promise.reject<String, Error>(Error("direct"))
  } catch (e) {
    Console.info("direct:caught:" + e.message)
    return "caught"
  } finally {
    await Promise.resolve(0)
    Console.info("direct:finally")
  }
}

async function awaitedReturn(): Promise<String, Error> {
  try {
    return await Promise.reject<String, Error>(Error("awaited"))
  } catch (e) {
    Console.info("awaited:caught:" + e.message)
    return "recovered"
  } finally {
    await Promise.resolve(0)
    Console.info("awaited:finally")
  }
}

async function errorAcrossFinallyAwait(): Promise<String, Error> {
  try {
    try {
      const value = await Promise.reject<Int, Error>(Error("retained"))
      Console.info(value.toString())
    } finally {
      await Timer.sleep(10)
      Console.info("inner:finally")
    }
  } catch (e) {
    Console.info("outer:caught:" + e.message)
  }
  return "ok"
}

async function withAsyncUsing(): Promise<String> {
  await using first = new AsyncGuard("first")
  await using second = new AsyncGuard("second")
  await Promise.resolve(0)
  Console.info("using:body")
  return "resource"
}

async function withAsyncUsingFailure(): Promise<String, Error> {
  await using guard = new AsyncGuard("failure")
  await Promise.resolve(0)
  const value = await Promise.reject<Int, Error>(Error("using-boom"))
  return "never:" + value.toString()
}

async function main(): Promise<void, Error> {
  try {
    const value: String = (await directReturn()) as String
    Console.info("direct:value:" + value)
  } catch (e) {
    Console.info("direct:outer:" + e.message)
  }
  Console.info("awaited:" + (await awaitedReturn()))
  Console.info("retained:" + (await errorAcrossFinallyAwait()))
  Console.info("using:" + (await withAsyncUsing()))
  try {
    Console.info(await withAsyncUsingFailure())
  } catch (e) {
    Console.info("using:caught:" + e.message)
  }
}

await main()
"#,
        "async-try-await-using",
    );
    assert_eq!(
        stdout,
        "direct:try\ndirect:finally\ndirect:outer:direct\n\
         awaited:caught:awaited\nawaited:finally\nawaited:recovered\n\
         inner:finally\nouter:caught:retained\nretained:ok\n\
         using:body\ndispose second\ndispose first\nusing:resource\n\
         dispose failure\nusing:caught:using-boom\n"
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
import { FunctionDeclaration, Node } from "std/ast"

macro build(fn: FunctionDeclaration, bonus: Int): Node[] {
  const prefix = "function "
  const stem = fn.getIdentifier()?.getName() ?? ""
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
fn type_node_factories_and_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  ArrayType,
  FunctionDeclaration,
  Identifier,
  LiteralType,
  Node,
  TypeReference,
  UnionType
} from "std/ast"

type Box<T> = readonly T[]

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const intType = TypeReference.create(Identifier.create("Int"))
  const box = TypeReference.create(Identifier.create("Box"), [intType])
  const payload = UnionType.create([
    TypeReference.create(Identifier.create("Int")),
    LiteralType.create("missing")
  ])
  const values = ArrayType.create(TypeReference.create(Identifier.create("Int")))
  return quote {
    type Wrapped = ${box}
    type Payload = ${payload}
    function read(items: ${values}): Payload {
      if (items.length === 0) {
        return "missing"
      }
      return items[0]
    }
    function ${name}Result(): Int {
      const value: Payload = read([42])
      return value === 42 ? 42 : 0
    }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedResult().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-type-nodes");
    assert_eq!(stdout, "42\n");
}

#[test]
fn expression_factories_and_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  BinaryExpression,
  BinaryOperator,
  CallExpression,
  ConditionalExpression,
  FunctionDeclaration,
  Identifier,
  IntLiteral,
  MemberExpression,
  Node,
  ParenthesizedExpression,
  UnaryExpression,
  UnaryOperator
} from "std/ast"

class Box {
  static answer(): Int { return 40 }
}

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const one = IntLiteral.create(1)
  const condition = ParenthesizedExpression.create(
    BinaryExpression.create(one, BinaryOperator.Equal, one, true)
  )
  const callee = CallExpression.create(
    MemberExpression.create(Identifier.create("Box"), Identifier.create("answer"))
  )
  const fallback = UnaryExpression.create(
    UnaryOperator.Negation,
    IntLiteral.create(7)
  )
  const choice = ConditionalExpression.create(condition, callee, fallback)
  return quote {
    function ${name}Result(): Int { return ${choice} }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedResult().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-expression-nodes");
    assert_eq!(stdout, "40\n");
}

#[test]
fn wave8_parameter_annotation_and_expression_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  ArrayLiteral,
  ArrowFunctionExpression,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  Interpolation,
  LiteralPattern,
  MatchArm,
  MatchExpression,
  Node,
  Parameter,
  StringLiteral,
  TemplateLiteral,
  TypeReference,
  WildcardPattern
} from "std/ast"

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const parameter = Parameter.create(
    IdentifierPattern.create(Identifier.create("value")),
    TypeReference.create(Identifier.create("Int"))
  )
  const arm = MatchArm.create(
    LiteralPattern.create(IntLiteral.create(40)),
    IntLiteral.create(42)
  )
  const fallback = MatchArm.create(WildcardPattern.create(), IntLiteral.create(0))
  const dispatch = MatchExpression.create(
    Identifier.create("value"),
    [arm, fallback]
  )
  const compute = ArrowFunctionExpression.create([parameter], dispatch)
  const values = ArrayLiteral.create([IntLiteral.create(40), IntLiteral.create(2)])
  const template = TemplateLiteral.create(
    ["result: ", ""],
    [Interpolation.create(StringLiteral.create("ok"))]
  )
  return quote {
    function ${name}Result(): Int {
      const message = ${template}
      const values = ${values}
      const compute = ${compute}
      return compute(values[0])
    }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedResult().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-wave8-expression-nodes");
    assert_eq!(stdout, "42\n");
}

#[test]
fn wave9_class_and_interface_member_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  BlockStatement,
  ClassConstructorDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassMethodDeclaration,
  ClassSetterDeclaration,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  InterfaceCallSignature,
  InterfaceConstructSignature,
  InterfaceFieldDeclaration,
  InterfaceGetterDeclaration,
  InterfaceMethodDeclaration,
  InterfaceSetterDeclaration,
  Node,
  Parameter,
  ReturnStatement,
  StaticBlockDeclaration,
  TypeReference
} from "std/ast"

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const className = name + "Wave9Box"
  const interfaceName = name + "Wave9Shape"
  const intType = TypeReference.create(Identifier.create("Int"))

  const field = ClassFieldDeclaration.create(
    Identifier.create("value"),
    intType,
    IntLiteral.create(40)
  )
  const delta = Parameter.create(
    IdentifierPattern.create(Identifier.create("delta")),
    intType
  )
  const add = ClassMethodDeclaration.create(
    Identifier.create("add"),
    [delta],
    BlockStatement.create([ReturnStatement.create(Identifier.create("delta"))]),
    intType
  )
  const bonus = ClassGetterDeclaration.create(
    Identifier.create("bonus"),
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(2))]),
    intType
  )
  const next = Parameter.create(
    IdentifierPattern.create(Identifier.create("next")),
    intType
  )
  const stored = ClassSetterDeclaration.create(
    Identifier.create("stored"),
    [next],
    BlockStatement.create([])
  )
  const base = Parameter.create(
    IdentifierPattern.create(Identifier.create("base")),
    intType
  )
  const constructor = ClassConstructorDeclaration.create(
    [base],
    BlockStatement.create([])
  )
  const initializer = StaticBlockDeclaration.create(BlockStatement.create([]))

  const label = InterfaceFieldDeclaration.create(
    Identifier.create("label"),
    intType
  )
  const value = Parameter.create(
    IdentifierPattern.create(Identifier.create("value")),
    intType
  )
  const method = InterfaceMethodDeclaration.create(
    Identifier.create("addOne"),
    [value],
    intType,
    BlockStatement.create([ReturnStatement.create(Identifier.create("value"))])
  )
  const getter = InterfaceGetterDeclaration.create(
    Identifier.create("bonus"),
    intType,
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(2))])
  )
  const setter = InterfaceSetterDeclaration.create(
    Identifier.create("stored"),
    [next]
  )
  const call = InterfaceCallSignature.create([value], intType)
  const construct = InterfaceConstructSignature.create(
    [value],
    TypeReference.create(Identifier.create(className))
  )

  return quote {
    class ${className} {
      ${field}
      ${constructor}
      ${add}
      ${bonus}
      ${stored}
      ${initializer}
    }

    interface ${interfaceName} {
      ${label}
      ${method}
      ${getter}
      ${setter}
      ${call}
      ${construct}
    }

    function ${name}Wave9Value(): Int {
      const box = ${className}(0);
      return box.add(box.value) + box.bonus;
    }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedWave9Value().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-wave9-member-nodes");
    assert_eq!(stdout, "42\n");
}

#[test]
fn statement_factories_and_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  BinaryExpression,
  BinaryOperator,
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IfStatement,
  IntLiteral,
  Node,
  ReturnStatement,
  VariableKind,
  VariableStatement
} from "std/ast"

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const pattern = IdentifierPattern.create(Identifier.create("value"))
  const declaration = VariableStatement.create(
    VariableKind.Let,
    pattern,
    undefined,
    IntLiteral.create(41)
  )
  const condition = BinaryExpression.create(
    Identifier.create("value"),
    BinaryOperator.Equal,
    IntLiteral.create(41),
    true
  )
  const body = BlockStatement.create([
    declaration,
    IfStatement.create(
      condition,
      BlockStatement.create([ReturnStatement.create(Identifier.create("value"))]),
      BlockStatement.create([ReturnStatement.create(IntLiteral.create(0))])
    )
  ])
  return quote { function ${name}Result(): Int ${body} }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedResult().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-statement-nodes");
    assert_eq!(stdout, "41\n");
}

#[test]
fn pattern_factories_and_rendering_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  ArrayPattern,
  EnumPattern,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  LiteralPattern,
  Node,
  TypePattern,
  TypeReference,
  WildcardPattern
} from "std/ast"

enum Choice { Value(Int), Other() }

macro build(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const arrayPattern = ArrayPattern.create(
    [
      IdentifierPattern.create(Identifier.create("head")),
      undefined,
      WildcardPattern.create()
    ],
    IdentifierPattern.create(Identifier.create("tail"))
  )
  const typePattern = TypePattern.create(
    TypeReference.create(Identifier.create("Int")),
    Identifier.create("bound")
  )
  const enumPattern = EnumPattern.create(
    Identifier.create("Choice.Value"),
    [LiteralPattern.create(IntLiteral.create(5))],
    true
  )
  return quote {
    function ${name}Result(): Int {
      const values: Int[] = [10, 20, 30, 40, 50]
      const arrayMatch: Int = match (values) {
        ${arrayPattern} => head + tail.length,
        _ => 0
      }
      const typeMatch: Int = match (42) {
        ${typePattern} => bound
      }
      const choice: Choice = Choice.Value(5)
      const enumMatch: Int = match (choice) {
        ${enumPattern} => 5,
        _ => 0
      }
      return arrayMatch + typeMatch + enumMatch
    }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedResult().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-pattern-nodes");
    assert_eq!(stdout, "59\n");
}

#[test]
fn primitive_literals_and_enums_agree_between_macro_evaluator_js_and_native() {
    let source = r#"
import { Console } from "std/process"
import {
  BinaryOperator,
  BooleanLiteral,
  FloatLiteral,
  FunctionDeclaration,
  IntLiteral,
  Node,
  NullLiteral,
  StringLiteral,
  UndefinedLiteral,
  VariableKind
} from "std/ast"

macro build(fn: FunctionDeclaration): Node {
  const prefix = "function "
  const target = fn.getIdentifier()?.getName() ?? ""
  const integer = IntLiteral.create(1).setValue(42)
  const text = StringLiteral.create("old").setValue("quoted")
  const enabled = BooleanLiteral.create(false).setValue(true)
  const ratio = FloatLiteral.create(1.0).setValue(2.5)
  const nothing = NullLiteral.create()
  const missing = UndefinedLiteral.create()
  const bonus =
    BinaryOperator.NotEqual === 1 && VariableKind.Using === 2 ? 0 : 100
  return quote {
    ${prefix}${target}Value(): Int {
      const actualText = ${text}
      const actualEnabled = ${enabled}
      const actualRatio = ${ratio}
      const actualNothing = ${nothing}
      const actualMissing = ${missing}
      if (
        actualText !== "quoted" ||
        !actualEnabled ||
        actualRatio !== 2.5 ||
        actualNothing !== null ||
        actualMissing !== undefined
      ) {
        return 0
      }
      return ${integer} + ${bonus}
    }
  }
}

@build
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedValue().toString())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-literal-enum");
    assert_eq!(stdout, "42\n");
}

#[test]
fn identifier_diagnostic_and_quote_agree_between_evaluator_js_and_native() {
    let source = r#"
import { Console } from "std/process"
import { Diagnostic, DiagnosticSeverity, FunctionDeclaration, Identifier, Node, useMacroContext } from "std/ast"

macro compileTimeOnly(fn: FunctionDeclaration): Node {
  const name = Identifier.create(fn.getIdentifier()?.getName() ?? "").clone()
  name.setName(name.getName() + "Value")
  const makeReport = (): Diagnostic =>
    Diagnostic.create("compile-time AST marker", DiagnosticSeverity.Warning, "W-WAVE1", fn)
  useMacroContext().report(makeReport())
  return quote { function ${name}(): Int { return 42 } }
}

@compileTimeOnly
function seed(): Int { return 0 }

function result(): Int { return seedValue() }
Console.info(result().toString())
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    let expanded = tsp_macro::expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let program = tsp_ir::lower_program(&expanded.model);
    for name in ["compileTimeOnly", "$arrow"] {
        assert!(
            program
                .functions
                .iter()
                .any(|function| { function.name.starts_with(name) && function.is_macro }),
            "{name} must be marked compile-time only"
        );
    }
    let evaluated = tsp_macro::eval_named(
        &program,
        "result",
        vec![],
        tsp_macro::EvalCapabilities::macro_runtime(),
    )
    .unwrap();
    assert_eq!(evaluated, tsp_macro::RuntimeValue::Int(42));

    let js = compile_model_to_js(&model);
    let native = compile_model_to_c(&model);
    for (diagnostics, code) in [
        (&js.diagnostics, &js.code),
        (&native.diagnostics, &native.code),
    ] {
        assert!(!diagnostics.has_errors(), "{diagnostics:#?}");
        let reports: Vec<_> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("W-WAVE1"))
            .collect();
        assert_eq!(reports.len(), 1, "{diagnostics:#?}");
        assert_eq!(reports[0].message, "compile-time AST marker");
        assert_eq!(reports[0].severity, tsp_diagnostics::Severity::Warning);
        assert!(code.contains("seedValue"));
        assert!(!code.contains("compileTimeOnly") && !code.contains("compile-time AST marker"));
    }
    let output = run_js_native_parity(&model, "ast-contract-wave1");
    assert_eq!(output.code, Some(0), "{}", output.stderr);
    assert!(output.stderr.is_empty(), "{}", output.stderr);
    assert_eq!(output.stdout, format!("{}\n", evaluated.stringify()));
}

#[test]
fn macro_context_platform_codegen_parity() {
    let source = r#"
import { Console } from "std/process"
import { FunctionDeclaration, Node, useMacroContext } from "std/ast"

macro platformValue(fn: FunctionDeclaration): Node {
  const prefix = "function "
  const platform = useMacroContext().getPlatformTarget()
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? ""}Value(): Int { return ${platform} } }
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

#[test]
fn macro_context_source_file_codegen_parity() {
    let source = r#"
import { Console } from "std/process"
import { FunctionDeclaration, Node, useMacroContext } from "std/ast"

macro sourceSummary(fn: FunctionDeclaration): Node {
  const file = useMacroContext().getSourceFile()
  const statements = file.statements
  const position = file.getSourcePosition()
  const prefix = "function "
  const name = fn.getIdentifier()?.getName() ?? ""
  if (
    file.getSourcePath() === "" ||
    file.getSourceText() !== file.clone().toString() ||
    statements.length === 0 ||
    statements[0].toString() === "" ||
    position === undefined
  ) {
    return fn
  }
  const summary = file.getSourceText().length + statements.length + position.getEnd()
  return quote { ${prefix}${name}Value(): Int { return ${summary} } }
}

@sourceSummary
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedValue().toString())
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, "macro-source-file");
    assert_eq!(output.code, Some(0), "{}", output.stderr);
    assert!(output.stderr.is_empty(), "{}", output.stderr);
    assert!(!output.stdout.trim().is_empty());
}

#[test]
fn macro_type_checker_and_semantic_type_codegen_parity() {
    let source = r#"
import { Console } from "std/process"
import { Ordering } from "std/operator"
import { FunctionDeclaration, Identifier, Node, TypeReference, useMacroContext } from "std/ast"

annotation Marker {}

macro inspect(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const inferred = checker.typeOf(fn)
  const repeated = checker.typeOf(fn)
  let result = 0
  if (
    inferred !== undefined &&
    repeated !== undefined &&
    inferred.toString().length > 0 &&
    inferred.equals(repeated) &&
    inferred.compareTo(repeated) === Ordering.Equal
  ) {
    result += 5
  }
  const identifier = fn.getIdentifier()
  if (identifier !== undefined && checker.resolveDeclaration(identifier) !== undefined) {
    result += 2
  }
  if (checker.getImportedSourceFile("std/ast") !== undefined) {
    result += 8
  }
  const returnType = fn.getReturnType()
  if (
    returnType !== undefined &&
    checker.typeOf(returnType)?.toString() === "Int"
  ) {
    result += 4
  }
  if (checker.getAnnotations(fn).length === 1) {
    result += 16
  }
  const synthetic = TypeReference.create(Identifier.create("Int"))
  if (checker.resolveDeclaration(synthetic) === undefined) {
    result += 1
  }
  if (!fn.isExported && !fn.isDefaultExport) {
    fn.isExported = true
    fn.isDefaultExport = false
    if (fn.isExported && !fn.isDefaultExport) {
      result += 64
    }
  }
  const name = fn.getIdentifier()?.getName() ?? ""
  return quote { function ${name}Checked(): Int { return ${result} } }
}

@inspect
@Marker
function seed(): Int { return 0 }

function main(): void {
  Console.info(seedChecked().toString())
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, "macro-type-checker");
    assert_eq!(output.code, Some(0), "{}", output.stderr);
    assert!(output.stderr.is_empty(), "{}", output.stderr);
    assert_eq!(output.stdout, "100\n");
}

// ----------------------------------------------------------------------
// P0 parity regressions
// ----------------------------------------------------------------------

#[test]
fn module_initialization_follows_import_dependency_order_parity() {
    // main -> b -> a: `a` defines `base`, `b` derives `value = base + 1`, and
    // `main` derives `value + 1`.  Every module must run after its imports.
    let a = r#"
import { Console } from "std/process"

export const base: Int = 40
Console.info("module-a")
"#;
    let b = r#"
import { Console } from "std/process"
import { base } from "./a"

export const value: Int = base + 1
Console.info("module-b")
"#;
    let main = r#"
import { Console } from "std/process"
import { value } from "./b"

Console.info("module-main")
Console.info((value + 1).toString())
"#;
    let stdout = assert_project_parity(
        &[("a.tsp", a), ("b.tsp", b), ("main.tsp", main)],
        "main.tsp",
    );
    assert_eq!(stdout, "module-a\nmodule-b\nmodule-main\n42\n");
}

#[test]
fn module_initialization_shared_dependency_and_cycle_safety_parity() {
    // Diamond: main -> {b, c} -> a.  `a` runs once, before both importers.
    let a = r#"
import { Console } from "std/process"

export const base: Int = 40
Console.info("module-a")
"#;
    let b = r#"
import { Console } from "std/process"
import { base } from "./a"

export const valueB: Int = base + 1
Console.info("module-b")
"#;
    let c = r#"
import { Console } from "std/process"
import { base } from "./a"

export const valueC: Int = base + 2
Console.info("module-c")
"#;
    let main = r#"
import { Console } from "std/process"
import { valueB } from "./b"
import { valueC } from "./c"

Console.info("module-main")
Console.info((valueB + valueC).toString())
"#;
    let stdout = assert_project_parity(
        &[("a.tsp", a), ("b.tsp", b), ("c.tsp", c), ("main.tsp", main)],
        "main.tsp",
    );
    assert_eq!(stdout, "module-a\nmodule-b\nmodule-c\nmodule-main\n83\n");

    // Import cycle a <-> b: the visited set must terminate and initialize each
    // module once instead of recursing forever.
    let a = r#"
import { Console } from "std/process"
import { bValue } from "./b"

export const aValue: Int = 1
Console.info("module-a")
"#;
    let b = r#"
import { Console } from "std/process"
import { aValue } from "./a"

export const bValue: Int = 2
Console.info("module-b")
"#;
    let main = r#"
import { Console } from "std/process"
import { bValue } from "./b"

Console.info("module-main")
Console.info(bValue.toString())
"#;
    let stdout = assert_project_parity(
        &[("a.tsp", a), ("b.tsp", b), ("main.tsp", main)],
        "main.tsp",
    );
    assert_eq!(stdout, "module-a\nmodule-b\nmodule-main\n2\n");
}

#[test]
fn await_microtask_ordering_parity() {
    // The await continuation is queued when the already-fulfilled promise is
    // awaited; a `.then` registered afterwards must run after it (a, c, b).
    let continuation_first = r#"
import { Console } from "std/process"
import { Promise } from "std/async"

const logB: Promise.Handler<Int, void> = (_: Int): void => {
  Console.info("b")
}

async function run(): Promise<void> {
  Console.info("a")
  await Promise.resolve(2)
  Console.info("c")
}

run()
Promise.resolve(1).then(logB)
"#;
    let stdout = parity_stdout(continuation_first, "await-continuation-first");
    assert_eq!(stdout, "a\nc\nb\n");

    // A `.then` registered before the await is queued first and must run
    // before the continuation (a, b, c).
    let reaction_first = r#"
import { Console } from "std/process"
import { Promise } from "std/async"

const logB: Promise.Handler<Int, void> = (_: Int): void => {
  Console.info("b")
}

async function run(): Promise<void> {
  Console.info("a")
  Promise.resolve(1).then(logB)
  await Promise.resolve(2)
  Console.info("c")
}

run()
"#;
    let stdout = parity_stdout(reaction_first, "await-reaction-first");
    assert_eq!(stdout, "a\nb\nc\n");

    // A running reaction queues another job; the await continuation is
    // resumed only after the jobs already queued ahead of it (a, A, A2, c, b).
    let nested = r#"
import { Console } from "std/process"
import { Promise } from "std/async"

const logB: Promise.Handler<Int, void> = (_: Int): void => {
  Console.info("b")
}

const inner: Promise.Handler<Int, void> = (_: Int): void => {
  Console.info("A")
  Promise.resolve(1).then(logB)
  Console.info("A2")
}

async function run(): Promise<void> {
  Console.info("a")
  Promise.resolve(1).then(inner)
  await Promise.resolve(2)
  Console.info("c")
}

run()
"#;
    let stdout = parity_stdout(nested, "await-nested-reaction");
    assert_eq!(stdout, "a\nA\nA2\nc\nb\n");
}

#[test]
fn utf16_string_indexing_slicing_and_iteration_parity() {
    // Non-ASCII slicing must use UTF-16 code-unit offsets, not UTF-8 bytes.
    let slice = r#"
import { Console } from "std/process"

function main(): void {
  const s: String = "aé"
  const p: String = s.slice(1, 2)
  Console.info(p.length.toString())
  Console.info("é".length.toString())
  Console.info((p == "é" ? "equal" : "different"))
  Console.info(p)
  Console.info((p == "é").toString())
  Console.info(s.length.toString())
}

main()
"#;
    let stdout = parity_stdout(slice, "utf16-slice");
    assert_eq!(stdout, "1\n1\nequal\né\ntrue\n2\n");

    // Surrogate pairs occupy two UTF-16 code units for length, indexing,
    // slicing, searching, and comparison.
    let astral = r#"
import { Console } from "std/process"

function main(): void {
  const s: String = "a😀"
  Console.info(s.length.toString())
  const c: String = s.charAt(1)
  Console.info(c.length.toString())
  Console.info((c == "😀").toString())
  Console.info((s.charCodeAt(1) ?? -1).toString())
  Console.info((s.codePointAt(0) ?? -1).toString())
  Console.info((s.codePointAt(1) ?? -1).toString())
  const last: String = s.at(-1) ?? ""
  Console.info(last.length.toString())
  Console.info(s.substring(2, 1))
  const big: String = String.fromCodePoint(0x10000)
  const small: String = String.fromCodePoint(0xE000)
  Console.info((big < small).toString())
  Console.info((small < big).toString())
  Console.info(s.indexOf("😀").toString())
  Console.info(s.indexOf(String.fromCharCode(0xDE00)).toString())
  Console.info(s.lastIndexOf("a").toString())
  Console.info((s.startsWith("a")).toString())
  Console.info((s.endsWith("😀")).toString())
  Console.info(s.includes(String.fromCharCode(0xDE00)).toString())
}

main()
"#;
    let stdout = parity_stdout(astral, "utf16-astral");
    assert_eq!(
        stdout,
        "3\n1\nfalse\n55357\n97\n128512\n1\n\u{FFFD}\ntrue\nfalse\n1\n2\n0\ntrue\ntrue\ntrue\n"
    );

    // `for...of` iterates Unicode code points, so an astral pair yields one
    // two-unit item and never an extra U+FFFD item.
    let iterate = r#"
import { Console } from "std/process"

function main(): void {
  let parts = 0
  let total = 0
  for (const ch of "a😀b") {
    Console.info("[" + ch + "]:" + ch.length.toString())
    parts = parts + 1
    total = total + ch.length
  }
  Console.info("parts=" + parts.toString() + " total=" + total.toString())
}

main()
"#;
    let stdout = parity_stdout(iterate, "utf16-iteration");
    assert_eq!(stdout, "[a]:1\n[😀]:2\n[b]:1\nparts=3 total=4\n");
}

#[test]
fn utf16_string_construction_and_growable_buffer_parity() {
    // Valid surrogate pairs recombine into one astral scalar so the string
    // equals the literal "😀" and prints valid UTF-8.  A lone surrogate keeps
    // its code unit and prints as U+FFFD.
    let from_char_code = r#"
import { Console } from "std/process"

function main(): void {
  const s = String.fromCharCode(0xD83D, 0xDE00)
  Console.info(s.length.toString())
  Console.info((s === "😀").toString())
  Console.info(s)
  const lone = String.fromCharCode(0xD83D)
  Console.info(lone.length.toString())
  Console.info(lone)
}

main()
"#;
    let stdout = parity_stdout(from_char_code, "utf16-from-char-code");
    assert_eq!(stdout, "2\ntrue\n😀\n1\n\u{FFFD}\n");

    // `fromCodePoint` builds 200 astral code points (400 UTF-16 units) without
    // hitting the old fixed 512-byte buffer truncation.
    let long = r#"
import { Console } from "std/process"

function main(): void {
  let s = ""
  let i = 0
  while (i < 200) {
    s = s + String.fromCodePoint(0x10000)
    i = i + 1
  }
  Console.info(s.length.toString())
}

main()
"#;
    let stdout = parity_stdout(long, "utf16-from-code-point-length");
    assert_eq!(stdout, "400\n");
}

#[test]
fn async_generator_function_and_method_parity() {
    // `async function*` can await between yields and is consumed by `for await`.
    let free_function = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Generator } from "std/collections"

async function* gen(): Generator<Int> {
  Console.info("start")
  await Promise.resolve(0)
  Console.info("after-await")
  yield 10
  await Promise.resolve(0)
  yield 20
  Console.info("end")
}

async function main(): Promise<void> {
  const items: Int[] = []
  for await (const x of gen()) {
    Console.info("got:" + x.toString())
    items.push(x)
  }
  Console.info(items.join(","))
}

main()
"#;
    let stdout = parity_stdout(free_function, "async-generator-function");
    assert_eq!(stdout, "start\nafter-await\ngot:10\ngot:20\nend\n10,20\n");

    // Async generator class method: `for await` and manual `await next()`
    // returning `Promise<IteratorResult<T>>` both match across backends.
    let method = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Generator, IteratorResult } from "std/collections"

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

function describe(step: IteratorResult<Int, void>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(_) => "done"
  }
}

async function main(): Promise<void> {
  const c = Counter(5)
  for await (const x of c.range(3)) {
    Console.info("got:" + x.toString())
  }
  const g = c.range(2)
  const first = await g.next()
  Console.info(describe(first))
  const second = await g.next()
  Console.info(describe(second))
  const third = await g.next()
  Console.info(describe(third))
}

main()
"#;
    let stdout = parity_stdout(method, "async-generator-method");
    assert_eq!(stdout, "got:5\ngot:6\ngot:7\nyield:5\nyield:6\ndone\n");
}

#[test]
fn async_generator_fifo_queue_and_concurrent_interleaving_parity() {
    // Concurrent `next()` calls are queued FIFO and resume on microtasks
    // without reentrancy traps, and two generators plus a timer can progress
    // independently while each other is suspended.
    let source = r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Generator, IteratorResult } from "std/collections"

function describe(step: IteratorResult<Int, void>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(_) => "done"
  }
}

async function* queued(): Generator<Int> {
  Console.info("queued:start")
  await Promise.resolve(0)
  Console.info("queued:after-await")
  yield 1
  Console.info("queued:after-yield-1")
  await Promise.resolve(0)
  yield 2
  Console.info("queued:after-yield-2")
  yield 3
  Console.info("queued:end")
}

async function* timed(): Generator<Int> {
  Console.info("timed:start")
  await Timer.sleep(25)
  Console.info("timed:awake-1")
  yield 1
  await Timer.sleep(25)
  Console.info("timed:awake-2")
  yield 2
}

async function* eager(): Generator<Int> {
  Console.info("eager:start")
  await Promise.resolve(0)
  Console.info("eager:tick-1")
  yield 10
  await Promise.resolve(0)
  Console.info("eager:tick-2")
  yield 20
}

async function consume(name: String, source: Generator<Int>): Promise<void> {
  for await (const value of source) {
    Console.info(name + ":got:" + value.toString())
  }
}

async function main(): Promise<void> {
  const g = queued()
  const p1 = g.next()
  const p2 = g.next()
  const p3 = g.next()
  const all = await Promise.all([p1, p2, p3])
  let summary: String = ""
  for (const step of all) {
    summary = summary + describe(step) + ","
  }
  Console.info("all=" + summary)
  Console.info("p4=" + describe(await g.next()))

  const timedWorker = consume("timed", timed())
  const eagerWorker = consume("eager", eager())
  await eagerWorker
  await timedWorker
  Console.info("interleaved-done")
}

main()
"#;
    let stdout = parity_stdout(source, "async-generator-fifo-interleave");
    assert_eq!(
        stdout,
        "queued:start\n\
         queued:after-await\n\
         queued:after-yield-1\n\
         queued:after-yield-2\n\
         all=yield:1,yield:2,yield:3,\n\
         queued:end\n\
         p4=done\n\
         timed:start\n\
         eager:start\n\
         eager:tick-1\n\
         eager:got:10\n\
         eager:tick-2\n\
         eager:got:20\n\
         timed:awake-1\n\
         timed:got:1\n\
         timed:awake-2\n\
         timed:got:2\n\
         interleaved-done\n"
    );
}

#[test]
fn async_generator_dispose_cleanup_and_delegation_parity() {
    // Early `for await` exit, explicit `dispose()` on suspended/idle/awaiting
    // generators, and `yield*` delegation all await their async cleanup.  The
    // idle generator is disposed before its body starts, so it never logs.
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Generator, IteratorResult } from "std/collections"
import { type Disposable } from "std/types"

function describe(step: IteratorResult<Int, void>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(_) => "done"
  }
}

function describeAny<T>(step: IteratorResult<Int, T>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(_) => "done"
  }
}

function describeReturn(step: IteratorResult<Int, Int>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(v) => "done:" + v.toString()
  }
}

class Gate implements Disposable<Promise<void>> {
  public label: String
  constructor(label: String) { this.label = label }
  dispose(): Promise<void> {
    Console.info("gate-start:" + this.label)
    const finish: Promise.Handler<Int, void> = (_v: Int): void => {
      Console.info("gate-end:" + this.label)
    }
    return Promise.resolve(1).then(finish)
  }
}

async function* guarded(label: String): Generator<Int> {
  await using gate = new Gate(label)
  try {
    Console.info(label + ":start")
    yield 1
    yield 2
    Console.info(label + ":end")
  } finally {
    Console.info(label + ":finally-start")
    await Promise.resolve(0)
    Console.info(label + ":finally-end")
  }
}

async function* slow(): Generator<Int> {
  Console.info("slow:start")
  await Promise.resolve(0)
  Console.info("slow:after-await")
  try {
    yield 5
  } finally {
    Console.info("slow:finally")
    await Promise.resolve(0)
    Console.info("slow:finally-end")
  }
}

async function* child(): Generator<Int, Int> {
  try {
    Console.info("child:start")
    yield 10
    yield 20
    return 7
  } finally {
    Console.info("child:finally")
    await Promise.resolve(0)
    Console.info("child:finally-end")
  }
}

async function* outer(): Generator<Int, Int> {
  const r = yield* child()
  Console.info("outer:delegated=" + r.toString())
  return r + 1
}

async function main(): Promise<void> {
  for await (const x of guarded("break")) {
    Console.info("break:got:" + x.toString())
    break
  }
  Console.info("break:after-loop")

  const d = guarded("dispose")
  Console.info("dispose:first=" + describe(await d.next()))
  await d.dispose()
  Console.info("dispose:after=" + describe(await d.next()))

  const h = guarded("queued-dispose")
  const q1 = h.next()
  const qd = h.dispose()
  Console.info("queued-dispose:first=" + describe(await q1))
  await qd
  Console.info("queued-dispose:after=" + describe(await h.next()))

  const idle = guarded("idle")
  await idle.dispose()
  Console.info("idle:after=" + describe(await idle.next()))

  const s = slow()
  const sp = s.next()
  const sd = s.dispose()
  Console.info("slow:first=" + describe(await sp))
  await sd
  Console.info("slow:after=" + describe(await s.next()))

  const o = outer()
  Console.info("delegate:1=" + describeReturn(await o.next()))
  Console.info("delegate:2=" + describeReturn(await o.next()))
  const done = await o.next()
  Console.info("delegate:3=" + describeReturn(done))

  const oe = outer()
  Console.info("delegate-early:1=" + describeReturn(await oe.next()))
  await oe.dispose()
  Console.info("delegate-early:after=" + describeAny(await oe.next()))

  Console.info("done")
}

main()
"#;
    let stdout = parity_stdout(source, "async-generator-dispose");
    assert_eq!(
        stdout,
        "break:start\n\
         break:got:1\n\
         break:finally-start\n\
         break:finally-end\n\
         gate-start:break\n\
         gate-end:break\n\
         break:after-loop\n\
         dispose:start\n\
         dispose:first=yield:1\n\
         dispose:finally-start\n\
         dispose:finally-end\n\
         gate-start:dispose\n\
         gate-end:dispose\n\
         dispose:after=done\n\
         queued-dispose:start\n\
         queued-dispose:finally-start\n\
         queued-dispose:first=yield:1\n\
         queued-dispose:finally-end\n\
         gate-start:queued-dispose\n\
         gate-end:queued-dispose\n\
         queued-dispose:after=done\n\
         idle:after=done\n\
         slow:start\n\
         slow:after-await\n\
         slow:finally\n\
         slow:first=yield:5\n\
         slow:finally-end\n\
         slow:after=done\n\
         child:start\n\
         delegate:1=yield:10\n\
         delegate:2=yield:20\n\
         child:finally\n\
         child:finally-end\n\
         outer:delegated=7\n\
         delegate:3=done:8\n\
         child:start\n\
         delegate-early:1=yield:10\n\
         child:finally\n\
         child:finally-end\n\
         delegate-early:after=done\n\
         done\n"
    );
}

#[test]
fn async_generator_error_queue_and_catch_parity() {
    // A rejected `await` rejects only the request that drove it and leaves
    // every queued request observing terminal completion; a surrounding
    // `try/catch` inside the generator can recover and keep yielding.
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Generator, IteratorResult } from "std/collections"

function describe(step: IteratorResult<Int, void>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(_) => "done"
  }
}

async function* bad(): Generator<Int> {
  yield 1
  await Promise.resolve(0)
  await Promise.reject<Int, Error>(Error("boom"))
  yield 99
}

async function* catcher(): Generator<Int> {
  try {
    Console.info("catcher:before")
    await Promise.reject<Int, Error>(Error("caught-boom"))
    yield 0
  } catch (e) {
    Console.info("catcher:caught=" + e.message)
    yield 9
  } finally {
    Console.info("catcher:finally")
  }
  await Promise.resolve(0)
  yield 11
}

async function main(): Promise<void> {
  const g = bad()
  const p1 = g.next()
  const p2 = g.next()
  const p3 = g.next()
  Console.info("p1=" + describe(await p1))
  try {
    Console.info("p2=" + describe(await p2))
  } catch (e) {
    Console.info("p2-error=" + e.message)
  }
  Console.info("p3=" + describe(await p3))
  Console.info("p4=" + describe(await g.next()))
  await g.dispose()
  Console.info("disposed")

  const c = catcher()
  const c1 = c.next()
  const c2 = c.next()
  Console.info("c1=" + describe(await c1))
  Console.info("c2=" + describe(await c2))
  Console.info("c3=" + describe(await c.next()))
}

main()
"#;
    let stdout = parity_stdout(source, "async-generator-error-queue");
    assert_eq!(
        stdout,
        "p1=yield:1\n\
         p2-error=boom\n\
         p3=done\n\
         p4=done\n\
         disposed\n\
         catcher:before\n\
         catcher:caught=caught-boom\n\
         catcher:finally\n\
         c1=yield:9\n\
         c2=yield:11\n\
         c3=done\n"
    );
}

#[test]
fn async_generator_slot_and_queue_gc_pressure_parity() {
    // The generator holds arrays, strings and queued promises across `await`
    // and `yield` while the main task allocates thousands of objects, forcing
    // natural collections before the generator resumes.
    let source = r#"
import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Generator, IteratorResult } from "std/collections"

function describe(step: IteratorResult<Int, Int>): String {
  return match (step) {
    IteratorResult.Yield(v) => "yield:" + v.toString(),
    IteratorResult.Done(v) => "done:" + v.toString()
  }
}

async function* staged(seed: Int): Generator<Int, Int> {
  const values: Int[] = [seed, seed + 1, seed + 2]
  const label: String = "held-" + seed.toString()
  yield values[0]
  await Timer.sleep(5)
  yield values[1] + label.length
  await Promise.resolve(0)
  yield values[2]
  return label.length
}

function churn(rounds: Int): Int {
  let total: Int = 0
  let text: String = ""
  for (let i = 0; i < rounds; i = i + 1) {
    const bucket: Int[] = [i, i + 1, i + 2]
    total = total + bucket[1]
    if (i % 100 == 0) {
      text = text + "x"
    }
  }
  return total + text.length
}

async function main(): Promise<void> {
  const g = staged(10)
  const p1 = g.next()
  const p2 = g.next()
  const p3 = g.next()
  const p4 = g.next()
  Console.info("churn=" + churn(4000).toString())
  Console.info(describe(await p1))
  Console.info(describe(await p2))
  Console.info(describe(await p3))
  Console.info(describe(await p4))

  const h = staged(100)
  const h1 = h.next()
  Console.info(describe(await h1))
  Console.info("churn2=" + churn(4000).toString())
  Console.info(describe(await h.next()))
  Console.info(describe(await h.next()))
  Console.info(describe(await h.next()))
}

main()
"#;
    let stdout = parity_stdout(source, "async-generator-gc-pressure");
    assert_eq!(
        stdout,
        "churn=8002040\n\
         yield:10\n\
         yield:18\n\
         yield:12\n\
         done:7\n\
         yield:100\n\
         churn2=8002040\n\
         yield:109\n\
         yield:102\n\
         done:8\n"
    );
}

#[test]
fn json_value_parse_stringify_contract_parity() {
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
  entries.set("name", JsonValue.String("tsp"))
  entries.set("count", JsonValue.Number(2.5))
  entries.set("ok", JsonValue.Boolean(true))
  entries.set("none", JsonValue.Null())
  entries.set("list", JsonValue.Array([JsonValue.Number(1.0), JsonValue.Number(2.0), JsonValue.String("a\"b\\c\nd")]))
  const root = JsonValue.Object(entries)

  const compact: String = Json.stringify(root)
  Console.info(compact)
  const indented: String = Json.stringify(root, 2)
  Console.info(indented)
  const negative: String = Json.stringify(root, -3)
  Console.info(negative)

  const parsed: JsonValue = Json.parse(compact)
  Console.info(describe(parsed))
  const reparsed: String = Json.stringify(parsed)
  Console.info(reparsed)

  const nested: JsonValue = Json.parse("{\"a\":[1,true,null,\"x\\u00e9\\ud83d\\ude00\"],\"b\":{\"c\":-2.5e2}}")
  Console.info(describe(nested))
  const nestedText: String = Json.stringify(nested)
  Console.info(nestedText)
  Console.info(describe(Json.parse(nestedText)))

  const scalars: JsonValue = Json.parse("  [ 0, -0, 1.0, 1e3, \"\\u0041\" ]  ")
  Console.info(Json.stringify(scalars))

  try {
    const bad: JsonValue = Json.parse("{\"a\":")
    Console.info("unexpected:" + describe(bad))
  } catch (e) {
    Console.info("parse-rejected")
  }
  try {
    const bad2: JsonValue = Json.parse("[1,2,]")
    Console.info("unexpected:" + describe(bad2))
  } catch (e) {
    Console.info("trailing-comma-rejected")
  }
  try {
    const bad3: JsonValue = Json.parse("")
    Console.info("unexpected:" + describe(bad3))
  } catch (e) {
    Console.info("empty-rejected")
  }
  try {
    const text: String = Json.stringify(JsonValue.Number(Float.getNaN()))
    Console.info("unexpected:" + text)
  } catch (e) {
    Console.info("nan-rejected")
  }
  try {
    const text: String = Json.stringify(JsonValue.Number(Float.getPositiveInfinity()))
    Console.info("unexpected:" + text)
  } catch (e) {
    Console.info("inf-rejected")
  }
}

await main()
"#;
    let stdout = parity_stdout(source, "json-contract");
    assert_eq!(
        stdout,
        r#"{"name":"tsp","count":2.5,"ok":true,"none":null,"list":[1,2,"a\"b\\c\nd"]}
{
  "name": "tsp",
  "count": 2.5,
  "ok": true,
  "none": null,
  "list": [
    1,
    2,
    "a\"b\\c\nd"
  ]
}
{"name":"tsp","count":2.5,"ok":true,"none":null,"list":[1,2,"a\"b\\c\nd"]}
obj:5
{"name":"tsp","count":2.5,"ok":true,"none":null,"list":[1,2,"a\"b\\c\nd"]}
obj:2
{"a":[1,true,null,"xé😀"],"b":{"c":-250}}
obj:2
[0,0,1,1000,"A"]
parse-rejected
trailing-comma-rejected
empty-rejected
nan-rejected
inf-rejected
"#
    );
}

#[test]
fn json_number_formatting_and_escaping_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"

async function show(value: Float): Promise<void, Error> {
  const text: String = Json.stringify(JsonValue.Number(value))
  Console.info(text)
}

async function main(): Promise<void, Error> {
  await show(0.0)
  await show(-0.0)
  await show(1.5)
  await show(0.1)
  await show(0.1 + 0.2)
  await show(1.0 / 3.0)
  await show(2.5e-10)
  await show(1.0 / 1000000.0)
  await show(1.0 / 10000000.0)
  await show(100000000000000000000.0)
  await show(1000000000000000000000.0)
  await show(5.0e-324)
  await show(1.7976931348623157e308)
  await show(123456789.125)
  await show(-123456789.125)
  await show(12345678901234567890.0)

  const parsed: JsonValue = Json.parse("[1e21,1e-7,1e-6,0.000001,1.5e-7,5e-324,1.7976931348623157e308,-0,0.30000000000000004,123456789012345678901234567890]")
  Console.info(Json.stringify(parsed))

  const strs: JsonValue = Json.parse("[\"a\\u0001b\\u001fc\",\"\\u2028\\u2029\",\"\\ud83d\\ude00\",\"\\ud83d\",\"quote\\\"slash\\\\tab\\t\"]")
  Console.info(Json.stringify(strs))
  const round: JsonValue = Json.parse(Json.stringify(strs))
  Console.info(Json.stringify(round))
}

await main()
"#;
    let stdout = parity_stdout(source, "json-number-formatting");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec![
            "0",
            "0",
            "1.5",
            "0.1",
            "0.30000000000000004",
            "0.3333333333333333",
            "2.5e-10",
            "0.000001",
            "1e-7",
            "100000000000000000000",
            "1e+21",
            "5e-324",
            "1.7976931348623157e+308",
            "123456789.125",
            "-123456789.125",
            "12345678901234567000",
            "[1e+21,1e-7,0.000001,0.000001,1.5e-7,5e-324,1.7976931348623157e+308,0,0.30000000000000004,1.2345678901234568e+29]",
            "[\"a\\u0001b\\u001fc\",\"\u{2028}\u{2029}\",\"😀\",\"\\ud83d\",\"quote\\\"slash\\\\tab\\t\"]",
            "[\"a\\u0001b\\u001fc\",\"\u{2028}\u{2029}\",\"😀\",\"\\ud83d\",\"quote\\\"slash\\\\tab\\t\"]",
        ]
    );
}

#[test]
fn json_promise_contract_deep_nesting_and_lone_surrogate_parity() {
    // `Json.parse`/`Json.stringify` are synchronous: they return values or
    // throw an `Error` immediately, and the error carries the same kind and
    // prefix on both backends.
    let sync_contract = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  Console.info("before-stringify")
  Console.info("stringify:" + Json.stringify(JsonValue.Null()))
  Console.info("after-stringify")
  try {
    Json.parse("{bad")
    Console.info("unexpected")
  } catch (e) {
    Console.info("rejected-prefix:" + e.message.startsWith("Json.parse failed:").toString())
  }
  Console.info("after-parse")

  try {
    const bad: JsonValue = Json.parse("[1,")
    Console.info("unexpected")
  } catch (e) {
    Console.info("name=" + e.name)
    Console.info("prefix=" + e.message.startsWith("Json.parse failed:").toString())
  }
}

await main()
"#;
    let stdout = parity_stdout(sync_contract, "json-sync-contract");
    assert_eq!(
        stdout,
        "before-stringify\nstringify:null\nafter-stringify\nrejected-prefix:true\nafter-parse\nname=Error\nprefix=true\n"
    );

    // Nesting beyond the old hard-coded 64-level limit round-trips intact.
    let deep = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  let text: String = "1"
  let i = 0
  while (i < 200) {
    text = "[" + text + "]"
    i = i + 1
  }
  const value: JsonValue = Json.parse(text)
  const out: String = Json.stringify(value)
  Console.info((out == text ? "same" : "different"))
  Console.info(out.length.toString())
  const pretty: String = Json.stringify(value, 1)
  Console.info((pretty.length > text.length ? "grown" : "short"))
}

await main()
"#;
    let stdout = parity_stdout(deep, "json-deep-nesting");
    assert_eq!(stdout, "same\n401\ngrown\n");

    // Lone surrogates survive parse/stringify as escapes, surrogate pairs
    // print as one astral character, and negative zero formats as `0`.
    let lone_surrogate = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const lone: JsonValue = Json.parse("\"\\ud83d\"")
  const text: String = Json.stringify(lone)
  Console.info(text)
  const round: JsonValue = Json.parse(text)
  Console.info((Json.stringify(round) == text ? "round" : "diff"))
  const pair: JsonValue = Json.parse("\"\\ud83d\\ude00\"")
  Console.info(Json.stringify(pair))
  const raw: JsonValue = JsonValue.String("a" + String.fromCharCode(0xD83D, 0xDE00) + "b")
  Console.info(Json.stringify(raw))
  Console.info((Json.stringify(JsonValue.Number(0.0 - 0.0))) + "|" + (Json.stringify(JsonValue.Number(-0.0))))
}

await main()
"#;
    let stdout = parity_stdout(lone_surrogate, "json-lone-surrogate");
    assert_eq!(stdout, "\"\\ud83d\"\nround\n\"😀\"\n\"a😀b\"\n0|0\n");
}

#[test]
fn enum_structural_equality_parity() {
    let source = r#"
import { Console } from "std/process"

enum Color {
  Red,
  Green
}

enum Option<T> {
  Some(value: T),
  None()
}

function main(): void {
  Console.info((Color.Red === Color.Red).toString())
  Console.info((Color.Red === Color.Green).toString())
  Console.info((Option.Some(1) === Option.Some(1)).toString())
  Console.info((Option.Some(1) === Option.Some(2)).toString())
  Console.info((Option.Some(1) === Option.None()).toString())
  Console.info((Option.None() === Option.None()).toString())
  Console.info((Option.Some("a") === Option.Some("a")).toString())
  Console.info((Option.Some(Option.Some(1)) === Option.Some(Option.Some(1))).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "enum-equality");
    assert_eq!(
        stdout,
        "true\nfalse\ntrue\nfalse\nfalse\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn error_instanceof_and_stack_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"

function main(): void {
  const err = Error("boom")
  Console.info((err instanceof Error).toString())
  Console.info(err.name)
  Console.info(err.message)
  const stack = err.stack ?? ""
  Console.info((stack.length > 0).toString())
  Console.info(err.toString())
  const typed: Error = err
  Console.info((typed instanceof Error).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "error-instanceof-stack");
    assert_eq!(stdout, "true\nError\nboom\ntrue\nError: boom\ntrue\n");
}

#[test]
fn getter_setter_dispatch_parity() {
    let source = r#"
import { Console } from "std/process"

class Base {
  public _value: Int = 0
  get value(): Int { return this._value }
  set value(next: Int) { this._value = next }
  get doubled(): Int { return this._value * 2 }
}

class Child extends Base {
  set value(next: Int) { this._value = next + 1 }
}

class Counter {
  public static _count: Int = 0
  static get count(): Int { return Counter._count }
  static set count(next: Int) { Counter._count = next }
}

function main(): void {
  const b = new Base()
  b.value = 5
  Console.info(b.value.toString())
  Console.info(b.doubled.toString())
  const c = new Child()
  c.value = 10
  Console.info(c.value.toString())
  Console.info(c.doubled.toString())
  Counter.count = 7
  Console.info(Counter.count.toString())
}

main()
"#;
    let stdout = parity_stdout(source, "getter-setter");
    assert_eq!(stdout, "5\n10\n11\n22\n7\n");
}

#[test]
fn for_await_sync_iterable_of_promises_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  const items: Promise<Int, Error>[] = [Promise.resolve(1), Promise.resolve(2)]
  let sum = 0
  for await (const x of items) {
    Console.info(x.toString())
    sum = sum + x
  }
  Console.info(sum.toString())
}

await main()
"#;
    let stdout = parity_stdout(source, "for-await-promises");
    assert_eq!(stdout, "1\n2\n3\n");
}

#[test]
fn generator_pending_error_propagates_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Generator } from "std/collections"

async function* failing(): Generator<Int> {
  Console.info("begin")
  yield 1
  await Promise.reject(Error("boom"))
  yield 2
}

async function main(): Promise<void> {
  try {
    for await (const x of failing()) {
      Console.info("item:" + x.toString())
    }
  } catch (e) {
    Console.info("caught:" + e.message)
  }
  Console.info("done")
}

await main()
"#;
    let stdout = parity_stdout(source, "generator-pending-error");
    assert_eq!(stdout, "begin\nitem:1\ncaught:boom\ndone\n");
}

#[test]
fn float_tostring_tofixed_and_shift_parity() {
    let source = r#"
import { Console } from "std/process"

function main(): void {
  const tiny: Float = 1.0 / 10000000.0
  const millionth: Float = 1.0 / 1000000.0
  const big: Float = 100000000000000000000.0
  const huge: Float = 1000000000000000000000.0
  const sum: Float = 0.1 + 0.2
  const rounded: Float = 1.005
  const third: Float = 1.0 / 3.0
  Console.info(tiny.toString())
  Console.info(millionth.toString())
  Console.info(big.toString())
  Console.info(huge.toString())
  Console.info(sum.toString())
  Console.info(Float.getNaN().toString())
  Console.info(Float.getPositiveInfinity().toString())
  Console.info(Float.getNegativeInfinity().toString())
  Console.info(Float.getNaN().toFixed(2))
  Console.info(Float.getPositiveInfinity().toFixed(2))
  Console.info(Float.getNegativeInfinity().toFixed(2))
  Console.info(rounded.toFixed(2))
  Console.info(third.toFixed(4))
  Console.info(huge.toFixed(2))
  Console.info((1 << 0).toString())
  Console.info((1 << 63).toString())
  Console.info((-8 >> 1).toString())
  Console.info((-1 >>> 63).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "float-formatting");
    assert_eq!(
        stdout,
        "1e-7\n0.000001\n100000000000000000000\n1e+21\n0.30000000000000004\nNaN\nInfinity\n-Infinity\nNaN\nInfinity\n-Infinity\n1.00\n0.3333\n1e+21\n1\n-9223372036854775808\n-4\n1\n"
    );
}

#[test]
fn shift_count_out_of_range_traps_parity() {
    let negative = r#"
import { Console } from "std/process"

function main(): void {
  const shift = -1
  Console.info((1 << shift).toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(negative, "shift-negative");
    assert_eq!(output.stdout, "");

    let too_large = r#"
import { Console } from "std/process"

function main(): void {
  const shift = 64
  Console.info((1 >>> shift).toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(too_large, "shift-64");
    assert_eq!(output.stdout, "");
}

#[test]
fn process_namespace_parity() {
    let source = r#"
import { Console, Process } from "std/process"
import { Optional } from "std/types"

function main(): void {
  const proc = Process.getCurrentProcess()
  const args = proc.getArguments()
  Console.info((args.length >= 1).toString())
  Console.info((args[0].length > 0).toString())
  const path: Optional<String> = proc.getEnvironmentVariable("PATH")
  Console.info(path == undefined ? "unset" : "set")
  const missing: Optional<String> = proc.getEnvironmentVariable("TSP_DEFINITELY_UNSET_XYZ")
  Console.info(missing == undefined ? "unset" : "set")
  const cwd = proc.getCurrentWorkingDirectory()
  Console.info((cwd.length > 0).toString())
  Console.info((cwd == proc.getCurrentWorkingDirectory()).toString())
  Console.info((proc == Process.getCurrentProcess()).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "process-namespace");
    assert_eq!(stdout, "true\ntrue\nset\nunset\ntrue\ntrue\ntrue\n");
}

#[test]
fn process_exit_code_parity() {
    let source = r#"
import { Console, Process } from "std/process"

function main(): void {
  const proc = Process.getCurrentProcess()
  Console.info("before-exit")
  proc.exit(7)
  Console.info("unreachable")
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", source);
    let output = run_js_native_parity(&model, "process-exit");
    assert_eq!(output.code, Some(7));
    assert_eq!(output.stdout, "before-exit\n");

    let default_exit = r#"
import { Console, Process } from "std/process"

function main(): void {
  Console.info("default-exit")
  Process.getCurrentProcess().exit()
}

main()
"#;
    let model = SemanticModel::analyze_file("main.tsp", default_exit);
    let output = run_js_native_parity(&model, "process-default-exit");
    assert_eq!(output.code, Some(0));
    assert_eq!(output.stdout, "default-exit\n");
}

#[test]
fn promise_combinators_and_settle_mode_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise, SettleMode } from "std/async"

async function main(): Promise<void, Error> {
  const deferred = Promise.withResolvers<Int, Error>()
  deferred.resolve(7)
  Console.info((await deferred.promise).toString())
  Console.info((await Promise.race<Int>([3, 4])).toString())
  const good: Promise<Int, Error> = Promise.resolve(9)
  const bad: Promise<Int, Error> = Promise.reject(Error("x"))
  Console.info((await Promise.any<Promise<Int, Error>>([bad, good])).toString())
  try {
    const fail: Promise<Int, Error> = Promise.reject(Error("bad"))
    const one: Promise<Int, Error> = Promise.resolve(1)
    await Promise.all<Promise<Int, Error>, void>([one, fail], SettleMode.FailFast)
  } catch (error) {
    Console.info("failfast")
  }
  const two: Promise<Int, Error> = Promise.resolve(2)
  const no: Promise<Int, Error> = Promise.reject(Error("no"))
  const settled = await Promise.all<Promise<Int, Error>, void>(
    [two, no],
    SettleMode.AllSettled
  )
  for (const item of settled) {
    Console.info(match (item) {
      Promise.SettledResult.Fulfilled(value) => "ok:" + value.toString(),
      Promise.SettledResult.Rejected(reason) => "err:" + reason.toString()
    })
  }
}

main()
"#,
    );
}

#[test]
fn regexp_literals_and_methods_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"
import { IteratorResult } from "std/collections"

async function main(): Promise<void, Error> {
  const literal = /foo([0-9]+)/i
  Console.info(literal.test("FOO7").toString())
  const re = RegExp.parse("foo(\\d+)", "i")
  Console.info(re.source)
  Console.info(re.flags)
  Console.info(re.toString())
  Console.info(re.test("FOO42").toString())
  const hit = re.exec("FOO42")
  Console.info((hit != undefined).toString())
  Console.info(RegExp.escape("a.b+c"))
  const text: String = "foo7"
  Console.info(text.match(re) == undefined ? "none" : "matched")
  const global = RegExp.parse("foo([0-9]+)", "gi")
  const step = text.matchAll(global).next()
  Console.info(match (step) {
    IteratorResult.Yield(_) => "matched",
    IteratorResult.Done(_) => "none"
  })
}

main()
"#,
    );
}

#[test]
fn abort_controller_and_signal_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { AbortController, AbortSignal, Promise } from "std/async"

async function main(): Promise<void, Error> {
  const controller = new AbortController()
  Console.info(controller.signal.aborted.toString())
  const handle = controller.signal.onAbort((_reason: Error | undefined): void => Console.info("aborted"))
  controller.abort(Error("stop"))
  Console.info(controller.signal.aborted.toString())
  try {
    controller.signal.throwIfAborted()
  } catch (_error) {
    Console.info("thrown")
  }
  handle.dispose()
  Console.info(AbortSignal.abort().aborted.toString())
}

main()
"#,
    );
}

#[test]
fn timer_sleep_and_abort_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { AbortController, Promise, Timer } from "std/async"

async function main(): Promise<void, Error> {
  await Timer.sleep(10)
  Console.info("slept")
  const controller = new AbortController()
  controller.abort(Error("cancelled"))
  try {
    await Timer.sleep(500, controller.signal)
    Console.info("unexpected")
  } catch (_error) {
    Console.info("aborted")
  }
}

main()
"#,
    );
}

#[test]
fn math_stdlib_parity() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"
import { getEulerNumber, getPi, getNaturalLogarithmOf2, getNaturalLogarithmOf10, getLogarithm2OfE, getLogarithm10OfE, getSquareRootOf2, getSquareRootOfHalf, absolute, sign, minimum, maximum, clamp, ceiling, floor, round, truncate, power, squareRoot, cubeRoot, hypotenuse, sumPrecise, exponential, exponentialMinusOne, naturalLogarithm, naturalLogarithmOnePlus, logarithm2, logarithm10, sine, cosine, tangent, arcSine, arcCosine, arcTangent, arcTangent2, hyperbolicSine, hyperbolicCosine, hyperbolicTangent, inverseHyperbolicSine, inverseHyperbolicCosine, inverseHyperbolicTangent, random } from "std/math"

function printF(value: Float): void {
  Console.info(value.toFixed(9))
}

function main(): void {
  printF(getEulerNumber())
  printF(getPi())
  printF(getNaturalLogarithmOf2())
  printF(getNaturalLogarithmOf10())
  printF(getLogarithm2OfE())
  printF(getLogarithm10OfE())
  printF(getSquareRootOf2())
  printF(getSquareRootOfHalf())
  Console.info(absolute(-7).toString())
  printF(absolute(-2.5))
  Console.info(sign(-3).toString())
  Console.info(sign(0).toString())
  Console.info(sign(9).toString())
  printF(sign(-2.5))
  printF(sign(0.0))
  const m1: Int = 5
  const m2: Int = -3
  const m3: Int = 9
  const m4: Int = 2
  Console.info(minimum(m1, m2, m3, m4).toString())
  Console.info(maximum(m1, m2, m3, m4).toString())
  printF(minimum(3.5, -2.25, 8.0))
  printF(maximum(3.5, -2.25, 8.0))
  Console.info(clamp(12, 0, 10).toString())
  Console.info(clamp(-4, 0, 10).toString())
  printF(clamp(1.5, 0.0, 1.0))
  printF(ceiling(2.1))
  printF(floor(-2.1))
  printF(round(2.5))
  printF(round(-2.5))
  printF(round(2.4))
  printF(truncate(-2.9))
  printF(power(2.0, 10.0))
  printF(squareRoot(2.0))
  printF(cubeRoot(27.0))
  printF(cubeRoot(-8.0))
  printF(hypotenuse(3.0, 4.0))
  printF(hypotenuse(1.0, 2.0, 2.0))
  const items: Array<Float> = [1.5, 2.25, -0.75, 4.0]
  printF(sumPrecise(items))
  printF(exponential(1.0))
  printF(exponentialMinusOne(0.0))
  printF(naturalLogarithm(10.0))
  printF(naturalLogarithmOnePlus(0.0))
  printF(logarithm2(8.0))
  printF(logarithm10(1000.0))
  printF(sine(1.0))
  printF(cosine(1.0))
  printF(tangent(1.0))
  printF(arcSine(0.5))
  printF(arcCosine(0.5))
  printF(arcTangent(1.0))
  printF(arcTangent2(1.0, 2.0))
  printF(hyperbolicSine(1.0))
  printF(hyperbolicCosine(1.0))
  printF(hyperbolicTangent(1.0))
  printF(inverseHyperbolicSine(1.0))
  printF(inverseHyperbolicCosine(2.0))
  printF(inverseHyperbolicTangent(0.5))
  const random_unit: Float = random()
  Console.info((random_unit >= 0.0 && random_unit < 1.0).toString())
  const random_int: Int = random(10, 20)
  Console.info((random_int >= 10 && random_int <= 20).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "math-stdlib");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        56,
        "unexpected math output line count:\n{stdout}"
    );
    assert_eq!(lines[0], "2.718281828");
    assert_eq!(lines[1], "3.141592654");
    assert_eq!(lines[8], "7");
    assert_eq!(lines[15], "-3");
    assert_eq!(lines[28], "1024.000000000");
    assert_eq!(lines[34], "7.000000000");
    assert_eq!(lines[54], "true");
    assert_eq!(lines[55], "true");
}

#[test]
fn math_edge_case_parity() {
    let source = r#"
import { Console } from "std/process"
import { minimum, maximum, clamp, ceiling, round, power, sign, absolute, hypotenuse } from "std/math"

function divide(a: Float, b: Float): Float {
  return a / b
}

function isNegativeZero(value: Float): Boolean {
  return (1.0 / value) < 0.0
}

function isPositiveZero(value: Float): Boolean {
  return value == 0.0 && (1.0 / value) > 0.0
}

function isNan(value: Float): Boolean {
  return value != value
}

function main(): void {
  const inf: Float = divide(1.0, 0.0)
  const negInf: Float = 0.0 - inf
  const nan: Float = divide(0.0, 0.0)

  Console.info(isNegativeZero(minimum(0.0, -0.0)).toString())
  Console.info(isNegativeZero(minimum(-0.0, 0.0)).toString())
  Console.info(isPositiveZero(maximum(0.0, -0.0)).toString())
  Console.info(isPositiveZero(maximum(-0.0, 0.0)).toString())
  Console.info(isPositiveZero(clamp(-0.0, 0.0, 1.0)).toString())
  Console.info(isPositiveZero(clamp(0.0, -0.0, 1.0)).toString())
  Console.info((minimum() == inf).toString())
  Console.info((maximum() == negInf).toString())

  Console.info(isNegativeZero(round(-0.0)).toString())
  Console.info(isNegativeZero(round(-0.5)).toString())
  Console.info(round(0.49999999999999994).toString())
  Console.info(round(-1.5).toString())
  Console.info(round(1.5).toString())
  Console.info(isNegativeZero(ceiling(-0.5)).toString())
  Console.info(isNegativeZero(sign(-0.0)).toString())
  Console.info(isPositiveZero(absolute(-0.0)).toString())
  Console.info(isNan(sign(nan)).toString())

  Console.info(isNan(power(1.0, inf)).toString())
  Console.info(isNan(power(-1.0, inf)).toString())
  Console.info(isNan(power(1.0, negInf)).toString())
  Console.info(isNan(power(1.0, nan)).toString())
  Console.info(power(nan, 0.0).toString())
  Console.info((hypotenuse(inf, nan) == inf).toString())
  Console.info(isNan(hypotenuse(nan, 1.0)).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "math-edge-cases");
    assert_eq!(
        stdout,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n0\n-1\n2\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n1\ntrue\ntrue\n"
    );
}

#[test]
fn base64_and_text_encoding_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Array } from "std/collections"
import { Base64, TextEncoding } from "std/encoding"

async function main(): Promise<void, Error> {
  const hi: Array<Int.UInt8> = [104, 105]
  Console.info(Base64.encode(hi))
  const raw: Array<Int.UInt8> = [0, 1, 2, 250, 251, 252, 253, 254, 255]
  Console.info(Base64.encode(raw))
  Console.info(Base64.encode(raw, Base64.Alphabet.UrlSafe))
  const decoded: Array<Int.UInt8> = Base64.decode("AAEC+vv8/f7/")
  Console.info(decoded.length.toString() + ":" + decoded[0].toString() + ":" + decoded[8].toString())
  const decoded_url: Array<Int.UInt8> = Base64.decode("AAEC-vv8_f7_", Base64.Alphabet.UrlSafe)
  Console.info(decoded_url.length.toString() + ":" + decoded_url[3].toString())
  const empty: Array<Int.UInt8> = Base64.decode("")
  Console.info(empty.length.toString())
  try {
    const bad: Array<Int.UInt8> = Base64.decode("aGk")
    Console.info(bad.length.toString())
  } catch (e) {
    Console.info("b64-rejected:" + e.message)
  }
  try {
    const bad: Array<Int.UInt8> = Base64.decode("aGk*")
    Console.info(bad.length.toString())
  } catch (e) {
    Console.info("b64-rejected:" + e.message)
  }
  try {
    const bad: Array<Int.UInt8> = Base64.decode("aGk+", Base64.Alphabet.UrlSafe)
    Console.info(bad.length.toString())
  } catch (e) {
    Console.info("b64-rejected:" + e.message)
  }

  const text: String = "héllo 世界 😀"
  const bytes: Array<Int.UInt8> = TextEncoding.encode(text)
  Console.info(bytes.length.toString())
  const back: String = TextEncoding.decode(bytes)
  Console.info(back)
  Console.info(Base64.encode(TextEncoding.encode(text)))
  const tabbed: String = TextEncoding.decode(TextEncoding.encode("a\tb"))
  Console.info(tabbed.length.toString())
  const explicit: String = TextEncoding.decode(TextEncoding.encode(text, TextEncoding.Utf8), TextEncoding.Utf8)
  Console.info(explicit)
  const invalid: Array<Int.UInt8> = [0xff, 0xfe]
  try {
    const bad: String = TextEncoding.decode(invalid)
    Console.info(bad)
  } catch (e) {
    Console.info("utf8-rejected:" + e.message)
  }
  const surrogate: Array<Int.UInt8> = [0xed, 0xa0, 0x80]
  try {
    const bad: String = TextEncoding.decode(surrogate)
    Console.info(bad)
  } catch (e) {
    Console.info("utf8-rejected:" + e.message)
  }
}

await main()
"#;
    let stdout = parity_stdout(source, "base64-text-encoding");
    assert_eq!(
        stdout,
        "aGk=\nAAEC+vv8/f7/\nAAEC-vv8_f7_\n9:0:255\n9:250\n0\nb64-rejected:Base64.decode: invalid base64 text\nb64-rejected:Base64.decode: invalid base64 text\nb64-rejected:Base64.decode: invalid base64 text\n18\nhéllo 世界 😀\naMOpbGxvIOS4lueVjCDwn5iA\n3\nhéllo 世界 😀\nutf8-rejected:TextEncoding.decode: invalid UTF-8\nutf8-rejected:TextEncoding.decode: invalid UTF-8\n"
    );
}

#[test]
fn date_stdlib_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Date, Month, Weekday } from "std/time"
import { Ordering } from "std/operator"

async function main(): Promise<void, Error> {
  const epoch: Date = Date.fromTimestamp(0)
  const utc: Date = epoch.toUtc()
  Console.info((utc.getYear() == 1970).toString())
  Console.info((utc.getMonth() == Month.January).toString())
  Console.info((utc.getDay() == 1).toString())
  Console.info((utc.getWeekday() == Weekday.Thursday).toString())
  Console.info((utc.getHour() == 0).toString())
  Console.info((utc.getMinute() == 0).toString())
  Console.info((utc.getSecond() == 0).toString())
  Console.info((utc.getMillisecond() == 0).toString())
  Console.info(utc.toIsoString())
  Console.info(epoch.getTimezoneOffsetMinutes().toString())
  Console.info(utc.getTimezoneOffsetMinutes().toString())
  Console.info(epoch.toIsoString())
  Console.info(epoch.toString())
  Console.info(epoch.addMilliseconds(3661001).toIsoString())
  Console.info((epoch.equals(Date.fromTimestamp(0))).toString())
  Console.info((epoch.equals(Date.fromTimestamp(1))).toString())
  Console.info((epoch.hashCode() == epoch.getTimestamp()).toString())
  Console.info((epoch.compareTo(epoch) == Ordering.Equal).toString())
  Console.info((epoch.compareTo(Date.fromTimestamp(1)) == Ordering.Less).toString())
  Console.info((Date.fromTimestamp(2).compareTo(epoch) == Ordering.Greater).toString())
  Console.info((epoch.toUtc().toLocal().equals(epoch)).toString())
  Console.info((Date.timestamp() > 0).toString())
  Console.info((Date.now().getTimestamp() > 0).toString())
  Console.info((Date.utc().getTimestamp() > 0).toString())

  const created: Date = Date.create(2024, Month.February, 29, 12, 30, 45, 678, 0)
  Console.info(created.toIsoString())
  const local_created: Date = Date.create(2024, Month.February, 29)
  Console.info((local_created.getMonth() == Month.February).toString())
  Console.info((local_created.getDay() == 29).toString())
  const offset_created: Date = Date.create(2024, Month.February, 29, 12, 30, 45, 678, 480)
  Console.info(offset_created.toIsoString())
  const parsed: Date = Date.parse("2024-02-29T12:00:00.000Z")
  Console.info(parsed.toIsoString())
  const parsed_date: Date = Date.parse("2024-02-29")
  Console.info(parsed_date.toIsoString())
  const parsed_offset: Date = Date.parse("2024-02-29T12:00:00+08:00")
  Console.info(parsed_offset.toIsoString())
  const parsed_compact: Date = Date.parse("2024-02-29T12:00:00-0530")
  Console.info(parsed_compact.toIsoString())
  const parsed_fraction: Date = Date.parse("2024-02-29t12:00:00.1z")
  Console.info(parsed_fraction.toIsoString())
  try {
    const bad: Date = Date.parse("2024-02-30")
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("parse-rejected:" + e.message)
  }
  try {
    const bad: Date = Date.parse("not-a-date")
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("parse-rejected:" + e.message)
  }
  try {
    const bad: Date = Date.create(2023, Month.February, 29)
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("create-rejected:" + e.message)
  }
  try {
    const bad: Date = Date.create(2024, Month.January, 1, 24)
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("create-rejected:" + e.message)
  }
  const derived: Date = created.withMonth(Month.March)
  Console.info(derived.toIsoString())
  const derived_utc: Date = utc.withHour(5)
  Console.info(derived_utc.toIsoString())
  Console.info(derived_utc.getHour().toString())
  const derived_utc_day: Date = utc.withDay(15)
  Console.info(derived_utc_day.toIsoString())
  try {
    const bad: Date = created.withYear(2023)
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("with-rejected:" + e.message)
  }
  try {
    const bad: Date = created.withDay(31)
    Console.info(bad.toIsoString())
  } catch (e) {
    Console.info("with-rejected:" + e.message)
  }
}

await main()
"#;
    let stdout = parity_stdout(source, "date-stdlib");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        43,
        "unexpected date output line count:\n{stdout}"
    );
    assert_eq!(lines[0], "true");
    assert_eq!(lines[8], "1970-01-01T00:00:00.000Z");
    assert_eq!(lines[9], lines[10]);
    assert!(lines[9].parse::<i64>().is_ok());
    assert_eq!(lines[11], "1970-01-01T00:00:00.000Z");
    assert_eq!(lines[12], "1970-01-01T00:00:00.000Z");
    assert_eq!(lines[13], "1970-01-01T01:01:01.001Z");
    assert_eq!(lines[14], "true");
    assert_eq!(lines[15], "false");
    assert_eq!(lines[16], "true");
    assert_eq!(lines[17], "true");
    assert_eq!(lines[18], "true");
    assert_eq!(lines[19], "true");
    assert_eq!(lines[20], "true");
    assert_eq!(lines[21], "true");
    assert_eq!(lines[22], "true");
    assert_eq!(lines[23], "true");
    assert_eq!(lines[24], "2024-02-29T12:30:45.678Z");
    assert_eq!(lines[25], "true");
    assert_eq!(lines[26], "true");
    assert_eq!(lines[27], "2024-02-29T04:30:45.678Z");
    assert_eq!(lines[28], "2024-02-29T12:00:00.000Z");
    assert_eq!(lines[29], "2024-02-29T00:00:00.000Z");
    assert_eq!(lines[30], "2024-02-29T04:00:00.000Z");
    assert_eq!(lines[31], "2024-02-29T17:30:00.000Z");
    assert_eq!(lines[32], "2024-02-29T12:00:00.100Z");
    assert!(lines[33].starts_with("parse-rejected:Date.parse: invalid date \"2024-02-30\""));
    assert!(lines[34].starts_with("parse-rejected:Date.parse: invalid date \"not-a-date\""));
    assert_eq!(
        lines[35],
        "create-rejected:Date.create: invalid calendar date"
    );
    assert_eq!(
        lines[36],
        "create-rejected:Date.create: invalid calendar date"
    );
    assert_eq!(lines[37], "2024-03-29T12:30:45.678Z");
    assert_eq!(lines[38], "1970-01-01T05:00:00.000Z");
    assert_eq!(lines[39], "5");
    assert_eq!(lines[40], "1970-01-15T00:00:00.000Z");
    assert_eq!(lines[41], "with-rejected:Date: invalid calendar date");
    assert_eq!(lines[42], "with-rejected:Date: invalid calendar date");
}

#[cfg(unix)]
#[test]
fn date_local_dst_gap_and_overlap_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Date, Month } from "std/time"

async function main(): Promise<void, Error> {
  const spring: Date = Date.create(2024, Month.March, 10, 2, 30)
  const fall: Date = Date.create(2024, Month.November, 3, 1, 30)
  Console.info(spring.getTimestamp().toString())
  Console.info(fall.getTimestamp().toString())
}

await main()
"#;
    let stdout = parity_stdout_with_tz(source, "date-local-dst", "America/New_York");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "unexpected DST output:\n{stdout}");
    assert_eq!(lines[0].parse::<i64>().unwrap(), 1_710_055_800_000);
    assert_eq!(lines[1].parse::<i64>().unwrap(), 1_730_611_800_000);
}

#[test]
fn rust_runtime_ffi_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Array } from "std/collections"
import { TextEncoding } from "std/encoding"

async function main(): Promise<void, Error> {
  const sharp: String = "ß"
  const greek: String = "ΑΣ"
  const dotted: String = "İ"
  Console.info(sharp.toUpperCase())
  Console.info(greek.toLowerCase())
  Console.info(dotted.toLowerCase().length.toString())
  const padded: String = " ﻿ hello ﻿ "
  Console.info((padded.trim() == "hello").toString())
  Console.info((padded.trimStart() == "hello ﻿ ").toString())
  Console.info((padded.trimEnd() == " ﻿ hello").toString())
  const lone: String = String.fromCharCode(0xD800)
  Console.info((lone.toWellFormed() == String.fromCharCode(0xFFFD)).toString())
  Console.info(lone.toWellFormed().length.toString())
  const bom: Array<Int.UInt8> = [239, 187, 191, 104, 105]
  Console.info(TextEncoding.decode(bom))
  const twice: Array<Int.UInt8> = [239, 187, 191, 239, 187, 191, 104, 105]
  Console.info((TextEncoding.decode(twice)).length.toString())
  Console.info(Float.getMinValue().toString())
  const f255: Float = 255.0
  const f11: Float = 1.1
  const f123: Float = 123.456
  const f1005: Float = 1.005
  const f999: Float = 999.9
  Console.info(f255.toString(16))
  Console.info(f11.toString(16))
  Console.info(f123.toExponential())
  Console.info(f1005.toExponential(2))
  Console.info(f123.toPrecision())
  Console.info(f999.toPrecision(3))
  Console.info((Float.getNaN() ** 2.0).toString())
  Console.info(((-1.0) ** Float.getPositiveInfinity()).toString())
  Console.info((0.0 ** Float.getNegativeInfinity()).toString())
  Console.info(((-0.0) ** -3.0).toString())
}

await main()
"#;
    let stdout = parity_stdout(source, "rust-runtime-ffi");
    assert_eq!(
        stdout,
        "SS\nας\n2\ntrue\ntrue\ntrue\ntrue\n1\nhi\n3\n5e-324\nff\n1.199999999999a\n1.23456e+2\n1.00e+0\n123.456\n1.00e+3\nNaN\nNaN\nInfinity\n-Infinity\n"
    );
}

#[test]
fn array_full_method_surface_parity() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"
import { Ordering } from "std/operator"

function main(): void {
  const values: Array<Int> = [4, 1, 3, 2, 4]

  let visited = 0
  const visit: Array.ForEachCallback<Int, Array<Int>> =
    (value: Int, index: Int, source: Array<Int>): void => {
      visited = visited + value * (index + 1)
      return
    }
  values.forEach(visit)
  Console.info("forEach:" + visited.toString())

  const positive: Array.Predicate<Int, Array<Int>> =
    (value: Int, index: Int, source: Array<Int>): Boolean => value > 0
  const atLeastFour: Array.Predicate<Int, Array<Int>> =
    (value: Int, index: Int, source: Array<Int>): Boolean => value >= 4
  const lastPosition: Array.Predicate<Int, Array<Int>> =
    (value: Int, index: Int, source: Array<Int>): Boolean => index >= 3
  Console.info("every:" + values.every(positive).toString())
  Console.info("some:" + values.some(atLeastFour).toString())
  Console.info("none:" + values.some(lastPosition).toString())
  Console.info("findFirst:" + (values.findFirst(atLeastFour) ?? -1).toString())
  Console.info("findFirstIndex:" + values.findFirstIndex(atLeastFour).toString())
  Console.info("findLast:" + (values.findLast(atLeastFour) ?? -1).toString())
  Console.info("findLastIndex:" + values.findLastIndex(atLeastFour).toString())
  Console.info("missing:" + (values.findFirst((value: Int): Boolean => value > 99) ?? -1).toString())
  Console.info("missingIndex:" + values.findLastIndex((value: Int): Boolean => value > 99).toString())

  const add: Array.Reducer<Int, Int, Array<Int>> =
    (accumulator: Int, value: Int, index: Int, source: Array<Int>): Int =>
      accumulator + value
  const append: Array.Reducer<Int, String, Array<Int>> =
    (accumulator: String, value: Int, index: Int, source: Array<Int>): String =>
      accumulator + value.toString()
  Console.info("reduce:" + values.reduce(add, 0).toString())
  Console.info("reduceSeedless:" + values.reduce(add).toString())
  Console.info("reduceRight:" + values.reduceRight(add, 0).toString())
  Console.info("left:" + values.reduce(append, "L"))
  Console.info("right:" + values.reduceRight(append, "R"))

  const ascending: Array.Comparator<Int> =
    (left: Int, right: Int): Ordering => left.compareTo(right)
  const descending: Array.Comparator<Int> =
    (left: Int, right: Int): Ordering => right.compareTo(left)
  consoleSorted(values.toSorted(ascending), "toSorted")
  consoleSorted(values.toSorted(descending), "toSortedDesc")
  consoleSorted(values, "sourceUnchanged")
  const inPlace: Array<Int> = [3, 1, 2]
  consoleSorted(inPlace.sort(ascending), "sort")
  consoleSorted(inPlace, "sortReturnedSelf")
  const mutableReverse: Array<Int> = [1, 2, 3, 4]
  Console.info((mutableReverse.reverse() === mutableReverse).toString())
  Console.info("reverse:" + mutableReverse.join(","))
  Console.info("toReversed:" + mutableReverse.toReversed().join(","))
  Console.info("toReversedSource:" + mutableReverse.join(","))

  const spliced: Array<Int> = [1, 2, 3, 4]
  const removed = spliced.splice(1, 2, 8, 9)
  Console.info("removed:" + removed.join(","))
  Console.info("spliced:" + spliced.join(","))
  const untouched: Array<Int> = [1, 2, 3, 4]
  const copied = untouched.toSpliced(-2, 1, 7, 8)
  Console.info("toSpliced:" + copied.join(","))
  Console.info("toSplicedSource:" + untouched.join(","))
  Console.info("toSplicedCopy:" + untouched.toSpliced().join(","))
  const noopSplice: Array<Int> = [5, 6]
  const noopRemoved = noopSplice.splice()
  Console.info("spliceNoArgs:" + noopSplice.join(",") + "/" + noopRemoved.join(","))

  const replaced = untouched.with(-1, 99)
  Console.info("with:" + replaced.join(","))
  Console.info("withSource:" + untouched.join(","))
  const shifted: Array<Int> = [10, 20, 30]
  Console.info("shift:" + (shifted.shift() ?? -1).toString())
  Console.info("afterShift:" + shifted.join(","))
  Console.info("unshift:" + shifted.unshift(1, 2).toString())
  Console.info("afterUnshift:" + shifted.join(","))
  Console.info("concatArrays:" + [1, 2].concat([3, 4]).join(","))
  Console.info("concatValue:" + [1, 2].concat(3).join(","))

  const nested: Array<Array<Int>> = [[1, 2], [], [3]]
  Console.info("flat:" + nested.flat().join(","))
  const deep: Array<Array<Array<Int>>> = [[[1], [2, 3]], [[4]]]
  Console.info("flat1:" + deep.flat(1).flat().join(","))
  const flatMapMapper: Array.Mapper<Int, Array<Int>, Array<Int>> =
    (value: Int, index: Int, source: Array<Int>): Array<Int> => [value, index]
  Console.info("flatMap:" + [7, 8].flatMap(flatMapMapper).join(","))

  const filled: Array<Int> = [1, 2, 3, 4]
  Console.info((filled.fill(9, 1, 3) === filled).toString())
  Console.info("fill:" + filled.join(","))
  const copiedWithin: Array<Int> = [1, 2, 3, 4, 5]
  Console.info((copiedWithin.copyWithin(0, 3, 5) === copiedWithin).toString())
  Console.info("copyWithin:" + copiedWithin.join(","))

  let keys = 0
  for (const key of values.keys()) {
    keys = keys + key
  }
  let total = 0
  for (const value of values.values()) {
    total = total + value
  }
  let paired = 0
  for (const entry of values.entries()) {
    paired = paired + entry[0] * 10 + entry[1]
  }
  Console.info("keys:" + keys.toString())
  Console.info("values:" + total.toString())
  Console.info("entries:" + paired.toString())

  const original: Array<Int> = [1, 2, 3]
  const cloned = original.clone()
  cloned.push(4)
  Console.info("clone:" + original.join(",") + "/" + cloned.join(","))
}

function consoleSorted(values: Array<Int>, label: String): void {
  Console.info(label + ":" + values.join(","))
}

main()
"#;
    let stdout = parity_stdout(source, "array-full-methods");
    assert_eq!(
        stdout,
        "forEach:43\nevery:true\nsome:true\nnone:true\nfindFirst:4\nfindFirstIndex:0\nfindLast:4\nfindLastIndex:4\nmissing:-1\nmissingIndex:-1\nreduce:14\nreduceSeedless:14\nreduceRight:14\nleft:L41324\nright:R42314\ntoSorted:1,2,3,4,4\ntoSortedDesc:4,4,3,2,1\nsourceUnchanged:4,1,3,2,4\nsort:1,2,3\nsortReturnedSelf:1,2,3\ntrue\nreverse:4,3,2,1\ntoReversed:1,2,3,4\ntoReversedSource:4,3,2,1\nremoved:2,3\nspliced:1,8,9,4\ntoSpliced:1,2,7,8,4\ntoSplicedSource:1,2,3,4\ntoSplicedCopy:1,2,3,4\nspliceNoArgs:5,6/\nwith:1,2,3,99\nwithSource:1,2,3,4\nshift:10\nafterShift:20,30\nunshift:4\nafterUnshift:1,2,20,30\nconcatArrays:1,2,3,4\nconcatValue:1,2,3\nflat:1,2,3\nflat1:1,2,3,4\nflatMap:7,0,8,1\ntrue\nfill:1,9,9,4\ntrue\ncopyWithin:4,5,3,4,5\nkeys:10\nvalues:14\nentries:114\nclone:1,2,3/1,2,3,4\n"
    );
}

#[test]
fn array_mutator_huge_int_bounds_parity() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const hi: Int = 9223372036854775807
  const lo: Int = -9223372036854775808
  const a: Array<Int> = [1, 2, 3]
  Console.info("spliceHi:" + a.splice(hi, hi).join(",") + "/" + a.join(","))
  const b: Array<Int> = [1, 2, 3]
  Console.info("spliceLo:" + b.splice(lo, hi).join(",") + "/" + b.join(","))
  const c: Array<Int> = [1, 2, 3]
  Console.info("toSplicedHi:" + c.toSpliced(hi, hi).join(","))
  const d: Array<Int> = [1, 2, 3]
  d.fill(9, lo, hi)
  Console.info("fillBounds:" + d.join(","))
  const e: Array<Int> = [1, 2, 3, 4]
  e.copyWithin(hi, lo, hi)
  Console.info("copyTargetHi:" + e.join(","))
  const f: Array<Int> = [1, 2, 3, 4]
  f.copyWithin(lo, hi, hi)
  Console.info("copyStartHi:" + f.join(","))
}
main()
"#;
    let stdout = parity_stdout(source, "array-mutator-huge-int-bounds");
    assert_eq!(
        stdout,
        "spliceHi:/1,2,3\nspliceLo:1,2,3/\ntoSplicedHi:1,2,3\nfillBounds:9,9,9\ncopyTargetHi:1,2,3,4\ncopyStartHi:1,2,3,4\n"
    );
}

#[test]
fn string_extras_and_linear_iteration_parity() {
    let source = r#"
import { Console } from "std/process"
import { Array } from "std/collections"

function main(): void {
  const seven: String = "7"
  const x: String = "x"
  const csv: String = "a,b,,c"
  const commas: String = ",a,"
  const abc: String = "abc"
  const limitedCsv: String = "a,b,c"
  const empty: String = ""
  const dash: String = "a-b-c"
  const doubled: String = "aa"
  Console.info(seven.padStart(4, "ab"))
  Console.info(seven.padEnd(4, "ab"))
  Console.info("[" + x.padStart(5) + "]")
  Console.info(x.padEnd(4, "😀").length.toString())
  Console.info(seven.padStart(2, "ab"))
  Console.info(seven.padStart(5, ""))

  Console.info(csv.split(",").join("|"))
  Console.info(commas.split(",").join("|"))
  Console.info(abc.split("", 2).join("|"))
  Console.info(limitedCsv.split(",", 2).join("|"))
  Console.info(empty.split("").length.toString())
  Console.info(abc.split("b").join("|"))
  Console.info(abc.split("x").join("|"))

  Console.info(dash.replace("-", ":"))
  Console.info(dash.replaceAll("-", ":"))
  Console.info(abc.replace("b", "[$&]"))
  Console.info(abc.replace("b", "[$`][$'][$$]"))
  Console.info(abc.replaceAll("", "-"))
  Console.info(doubled.replaceAll("a", "$&$&"))

  const padded = String.fromCharCode(0x00A0, 0xFEFF, 0x20) + "hi" +
    String.fromCharCode(0x09, 0x2003)
  Console.info(padded.length.toString())
  Console.info(padded.trimStart().length.toString())
  Console.info(padded.trimEnd().length.toString())
  Console.info(padded.trimStart().charAt(0))
  Console.info((padded.trimStart() == "hi" + String.fromCharCode(0x09, 0x2003)).toString())
  Console.info((padded.trimEnd() == String.fromCharCode(0x00A0, 0xFEFF, 0x20) + "hi").toString())

  const combining = "e" + String.fromCharCode(0x0301)
  const nfc = combining.normalize()
  Console.info((nfc == "é").toString())
  Console.info(nfc.length.toString())
  const eacute: String = "é"
  const nfd = eacute.normalize("NFD")
  Console.info((nfd == combining).toString())
  Console.info(nfd.length.toString())
  Console.info((nfd.charCodeAt(1) ?? -1).toString())
  Console.info(String.fromCharCode(0x2460).normalize("NFKC"))
  Console.info(String.fromCharCode(0xFB01).normalize("NFKD"))
  Console.info((nfc.normalize("NFKC") == "é").toString())

  const ab: String = "ab"
  const big = ab.repeat(600000)
  Console.info(big.length.toString())
  Console.info(big.substring(0, 2) + big.substring(big.length - 2))
  const long = x.repeat(40000)
  let count = 0
  let units = 0
  for (const ch of long) {
    count = count + 1
    units = units + ch.length
  }
  Console.info(count.toString() + ":" + units.toString())
  const chars = Array.from(long)
  Console.info(chars.length.toString())
}

main()
"#;
    let stdout = parity_stdout(source, "string-extras-linear");
    assert_eq!(
        stdout,
        "aba7\n7aba\n[    x]\n4\na7\n7\na|b||c\n|a|\na|b\na|b\n0\na|c\nabc\na:b-c\na:b:c\na[b]c\na[a][c][$]c\n-a-b-c-\naaaa\n7\n4\n5\nh\ntrue\ntrue\ntrue\n1\ntrue\n2\n769\n1\nfi\ntrue\n1200000\nabab\n40000:40000\n40000\n"
    );
}

#[test]
fn primitive_compare_to_ordering_parity() {
    let source = r#"
import { Console } from "std/process"
import { Ordering } from "std/operator"
import { Date } from "std/time"

function main(): void {
  const one: Int = 1
  const two: Int = 2
  Console.info((one.compareTo(two) == Ordering.Less).toString())
  Console.info((two.compareTo(two) == Ordering.Equal).toString())
  Console.info((two.compareTo(one) == Ordering.Greater).toString())

  const low: Float = 1.5
  const high: Float = 2.5
  const nan: Float = Float.getNaN()
  Console.info((low.compareTo(high) == Ordering.Less).toString())
  Console.info((high.compareTo(high) == Ordering.Equal).toString())
  Console.info((high.compareTo(low) == Ordering.Greater).toString())
  Console.info((nan.compareTo(low) == Ordering.Unordered).toString())
  Console.info((low.compareTo(nan) == Ordering.Unordered).toString())
  Console.info((nan.compareTo(nan) == Ordering.Unordered).toString())

  const a: String = "alpha"
  const b: String = "beta"
  Console.info((a.compareTo(b) == Ordering.Less).toString())
  Console.info((a.compareTo(a) == Ordering.Equal).toString())
  Console.info((b.compareTo(a) == Ordering.Greater).toString())
  Console.info((a.compareTo("alpha!") == Ordering.Less).toString())

  const d1: Date = Date.fromTimestamp(1000)
  const d2: Date = Date.fromTimestamp(2000)
  Console.info((d1.compareTo(d2) == Ordering.Less).toString())
  Console.info((d2.compareTo(d1) == Ordering.Greater).toString())
  Console.info((d1.compareTo(Date.fromTimestamp(1000)) == Ordering.Equal).toString())
}

main()
"#;
    assert_eq!(
        parity_stdout(source, "compare-to-ordering"),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn date_extreme_timestamp_ubsan_parity() {
    let source = r#"
import { Console } from "std/process"
import { Date } from "std/time"

function main(): void {
  const extreme: Date = Date.fromTimestamp(Int.getMaxValue())
  Console.info("constructed")
  const timestamp: Int = extreme.getTimestamp()
  Console.info(timestamp.toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(source, "date-extreme-timestamp");
    assert_eq!(output.stdout, "constructed\n");
    assert!(
        !output.stderr.contains("AddressSanitizer"),
        "AddressSanitizer reported an error:\n{}",
        output.stderr
    );
    assert!(
        !output.stderr.contains("runtime error:"),
        "UBSan reported an error:\n{}",
        output.stderr
    );

    let hash_source = r#"
import { Console } from "std/process"
import { Date } from "std/time"

function main(): void {
  const extreme: Date = Date.fromTimestamp(Int.getMaxValue())
  Console.info("constructed")
  const hash: Int = extreme.hashCode()
  Console.info(hash.toString())
}

main()
"#;
    let hash_output = assert_js_native_parity_failure(hash_source, "date-extreme-hash");
    assert_eq!(hash_output.stdout, "constructed\n");
    assert!(
        !hash_output.stderr.contains("AddressSanitizer"),
        "AddressSanitizer reported an error:\n{}",
        hash_output.stderr
    );
    assert!(
        !hash_output.stderr.contains("runtime error:"),
        "UBSan reported an error:\n{}",
        hash_output.stderr
    );
}

#[test]
fn int_float_parse_edge_cases_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  Console.info((Int.parse("42")).toString())
  Console.info((Int.parse("-ff", 16)).toString())
  Console.info((Int.parse("101", 2)).toString())
  Console.info((Int.parse("+7")).toString())
  const padded = String.fromCharCode(0x00A0, 0xFEFF, 0x20) + "13" +
    String.fromCharCode(0x09, 0x2003)
  Console.info((Int.parse(padded)).toString())
  try {
    const value: Int = Int.parse("0x10", 16)
    Console.info("unexpected:" + value.toString())
  } catch (e) {
    Console.info("hex-rejected")
  }
  try {
    const value: Int = Int.parse("12z", 16)
    Console.info("unexpected:" + value.toString())
  } catch (e) {
    Console.info("digit-rejected")
  }
  try {
    const value: Int = Int.parse("   ")
    Console.info("unexpected:" + value.toString())
  } catch (e) {
    Console.info("empty-rejected")
  }
  try {
    const value: Int = Int.parse("9223372036854775808")
    Console.info("unexpected:" + value.toString())
  } catch (e) {
    Console.info("overflow-rejected")
  }
  Console.info((Int.parse("-9223372036854775808")).toString())

  Console.info((Float.parse("1.25")).toString())
  Console.info((Float.parse("-2e3")).toString())
  const fpadded = String.fromCharCode(0x00A0) + ".5" + String.fromCharCode(0x2003)
  Console.info((Float.parse(fpadded)).toString())
  Console.info((Float.parse("1e400")).toString())
  Console.info((Float.parse("1e-400")).toString())
  Console.info((Float.parse("-1e400")).toString())
  try {
    Console.info((Float.parse("inf")).toString())
  } catch (e) {
    Console.info("inf-rejected")
  }
  try {
    Console.info((Float.parse("nan")).toString())
  } catch (e) {
    Console.info("nan-rejected")
  }
  try {
    Console.info((Float.parse("Infinity")).toString())
  } catch (e) {
    Console.info("infinity-rejected")
  }
  try {
    Console.info((Float.parse("1.2.3")).toString())
  } catch (e) {
    Console.info("syntax-rejected")
  }
  try {
    Console.info((Float.parse("1e")).toString())
  } catch (e) {
    Console.info("exponent-rejected")
  }
}

main()
"#;
    assert_eq!(
        parity_stdout(source, "int-float-parse-edges"),
        "42\n-255\n5\n7\n13\nhex-rejected\ndigit-rejected\nempty-rejected\noverflow-rejected\n-9223372036854775808\n1.25\n-2000\n0.5\nInfinity\n0\n-Infinity\ninf-rejected\nnan-rejected\ninfinity-rejected\nsyntax-rejected\nexponent-rejected\n"
    );

    let low_radix = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  Console.info("before")
  const value: Int = Int.parse("10", 1)
  Console.info(value.toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(low_radix, "int-parse-radix-low");
    assert_eq!(output.stdout, "before\n");

    let high_radix = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  Console.info("before")
  const value: Int = Int.parse("10", 37)
  Console.info(value.toString())
}

main()
"#;
    let output = assert_js_native_parity_failure(high_radix, "int-parse-radix-high");
    assert_eq!(output.stdout, "before\n");
}

#[test]
fn int_parse_error_messages_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void, Error> {
  try {
    const a: Int = Int.parse("bad")
    Console.info("unexpected:" + a.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const b: Int = Int.parse("")
    Console.info("unexpected:" + b.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const c: Int = Int.parse("-")
    Console.info("unexpected:" + c.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const d: Int = Int.parse("12z", 16)
    Console.info("unexpected:" + d.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const f: Int = Int.parse("0x10", 16)
    Console.info("unexpected:" + f.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const g: Int = Int.parse("9223372036854775808")
    Console.info("unexpected:" + g.toString())
  } catch (e) {
    Console.info(e.message)
  }
  try {
    const h = Int.Int8.parse("200")
    Console.info("unexpected:" + h.toString())
  } catch (e) {
    Console.info(e.message)
  }
  Console.info((Int.parse("  +42  ")).toString())
}

main()
"#;
    assert_eq!(
        parity_stdout(source, "int-parse-error-messages"),
        "Int.parse: invalid digit \"b\"\nInt.parse: empty string\nInt.parse: missing digits\nInt.parse: invalid digit \"z\"\nInt.parse: invalid digit \"x\"\nInt.parse: value out of range\nInt.Int8.parse: value out of range\n42\n"
    );
}

#[test]
fn json_object_insertion_order_parity() {
    let source = r#"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"
import { Json, JsonValue } from "std/encoding"

async function main(): Promise<void, Error> {
  const parsed: JsonValue = Json.parse("{\"2\":1,\"1\":2,\"a\":3,\"0\":4}")
  Console.info(Json.stringify(parsed))
  const nested: JsonValue = Json.parse(
    "{\"z\":{\"2\":1,\"1\":2},\"a\":true,\"10\":null,\"2\":[1,2]}"
  )
  Console.info(Json.stringify(nested))
  match (parsed) {
    JsonValue.Object(entries) => {
      let trace: String = ""
      for (const entry of entries.entries()) {
        trace = trace + entry[0] + "=" + (Json.stringify(entry[1])) + ";"
      }
      Console.info(trace)
    },
    _ => Console.info("not-object")
  }
}

main()
"#;
    assert_eq!(
        parity_stdout(source, "json-insertion-order"),
        "{\"2\":1,\"1\":2,\"a\":3,\"0\":4}\n{\"z\":{\"2\":1,\"1\":2},\"a\":true,\"10\":null,\"2\":[1,2]}\n2=1;1=2;a=3;0=4;\n"
    );
}

#[test]
fn iteration_and_tostring_parity() {
    let source = r#"
import { Console } from "std/process"
import { Array, Map, Set } from "std/collections"
import { Hashable } from "std/types"

class Label {
  public name: String

  constructor(name: String) {
    this.name = name
  }

  toString(): String {
    return "Label(" + this.name + ")"
  }
}

class Plain {
  public value: Int

  constructor(value: Int) {
    this.value = value
  }
}

class Keyed implements Hashable {
  public id: Int

  constructor(id: Int) {
    this.id = id
  }

  equals(operand: Keyed): Boolean {
    return this.id == operand.id
  }

  hashCode(): Int {
    return this.id
  }

  toString(): String {
    return "Keyed#" + this.id.toString()
  }
}

function main(): void {
  const label = new Label("x")
  Console.info(label.toString())
  Console.info(`${label}`)
  const plain = new Plain(3)
  Console.info(`${plain}`)

  const map = new Map<String, Int>()
  map.set("a", 1).set("b", 2)
  Console.info(`${map}`)
  const set = new Set<Int>()
  set.add(1).add(2).add(1)
  Console.info(`${set}`)

  const values: Array<Int> = Array.from(set)
  Console.info(values.join(","))
  const keyValues: Array<String> = Array.from(map.keys())
  Console.info(keyValues.join(","))
  let seen: String = ""
  for (const value of set) {
    seen = seen + value.toString()
  }
  Console.info(seen)
  let keys: String = ""
  for (const entry of map.entries()) {
    keys = keys + entry[0] + entry[1].toString()
  }
  Console.info(keys)

  const keyed = new Keyed(9)
  const keyedSet = new Set<Keyed>()
  keyedSet.add(keyed)
  Console.info(`${keyedSet}`)
}

main()
"#;
    let stdout = parity_stdout(source, "iteration-tostring");
    assert_eq!(
        stdout,
        "Label(x)\nLabel(x)\n[object Object]\nMap(a => 1, b => 2)\nSet(1, 2)\n1,2\na,b\n12\na1b2\nSet(Keyed#9)\n"
    );
}

#[test]
fn regexp_utf16_match_state_sticky_and_empty_advancement_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"
import { IteratorResult } from "std/collections"

async function main(): Promise<void, Error> {
  const plain = RegExp.parse("a")
  const emojiText: String = "😀a"
  const emojiHit = plain.exec(emojiText)
  // Derive the UTF-16 position from the same matched input so both backends
  // exercise the surrogate-pair indexing contract without relying on a
  // backend-specific property dispatcher.
  Console.info("index=" + emojiText.indexOf("a").toString())

  const sticky = RegExp.parse("a", "y")
  Console.info("sticky-zero=" + (sticky.exec(emojiText) == undefined).toString())
  Console.info("sticky-reset=" + sticky.lastIndex.toString())
  sticky.lastIndex = 2
  sticky.exec(emojiText)
  Console.info("sticky-hit=" + emojiText.indexOf("a").toString() + ":" + sticky.lastIndex.toString())
  Console.info("sticky-end=" + (sticky.exec(emojiText) == undefined).toString())
  Console.info("sticky-final=" + sticky.lastIndex.toString())

  const empty = RegExp.parse("", "g")
  const first = empty.exec("ab")
  Console.info("empty-exec=" + (first == undefined).toString() + ":" + empty.lastIndex.toString())
  const text: String = "ab"
  const all = text.matchAll(empty)
  let step = all.next()
  let done = false
  let position = 0
  while (!done) {
    match (step) {
      IteratorResult.Yield(item) => {
        Console.info("empty-all=" + position.toString())
        position = position + 1
        step = all.next()
      },
      IteratorResult.Done(_) => done = true
    }
  }
  Console.info("empty-count=" + position.toString())
  Console.info("empty-saved=" + empty.lastIndex.toString())
}

await main()
"#;
    let stdout = parity_stdout(source, "regexp-utf16-state");
    assert_eq!(
        stdout,
        "index=2\nsticky-zero=true\nsticky-reset=0\nsticky-hit=2:3\nsticky-end=true\nsticky-final=0\nempty-exec=false:0\nempty-all=0\nempty-all=1\nempty-all=2\nempty-count=3\nempty-saved=0\n"
    );
}

#[test]
fn regexp_round4_surface_and_lazy_match_all_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"
import { IteratorResult } from "std/collections"

async function main(): Promise<void, Error> {
  const plain = RegExp.parse("a")
  plain.lastIndex = 1
  const plainHit = plain.exec("ab")
  Console.info(plainHit == undefined ? "none" : plainHit.index.toString() + ":" + plain.lastIndex.toString())
  const ordered = RegExp.parse("a", "ig")
  Console.info(ordered.flags)

  const named = RegExp.parse("(?<word>[a-z]+)", "di")
  const namedHit = named.exec("AbC")
  Console.info((namedHit?.groups?.get("word")?.toString() ?? "none") + ":" +
    (namedHit?.indices?.length?.toString() ?? "none"))
  Console.info(namedHit?.indices?.groups == undefined ? "no-index-groups" : "index-groups")
  const namedRange = namedHit?.indices?.groups?.get("word")
  if (namedRange == undefined) {
    Console.info("no-index-range")
  } else {
    Console.info(namedRange[0].toString() + "," + namedRange[1].toString())
  }

  const lone = String.fromCharCode(0xD83D)
  const loneRe = RegExp.parse(lone)
  Console.info((loneRe.exec(lone) == undefined ? "lone:no" : "lone:yes"))

  const empty = RegExp.parse("", "gu")
  empty.lastIndex = 1
  const emoji = String.fromCharCode(0xD83D, 0xDE00)
  const first = empty.exec(emoji)
  Console.info(first == undefined ? "empty:none" : first.index.toString() + ":" + empty.lastIndex.toString())

  const global = RegExp.parse("a", "g")
  global.lastIndex = 1
  const text: String = "aba"
  const all = text.matchAll(global)
  let step = all.next()
  match (step) {
    IteratorResult.Yield(value) => Console.info("all:yield:" + value.index.toString()),
    IteratorResult.Done(_) => Console.info("all:done")
  }
  Console.info("saved:" + global.lastIndex.toString())
  step = all.next()
  match (step) {
    IteratorResult.Yield(_) => Console.info("all:yield"),
    IteratorResult.Done(_) => Console.info("all:done")
  }

  for (const flags of ["u", "v", "z", "uv"]) {
    try {
      const bad = RegExp.parse("a", flags)
      Console.info("accepted:" + bad.flags)
    } catch (_) {
      Console.info("rejected:" + flags)
    }
  }
}

await main()
"#;
    let stdout = parity_stdout(source, "regexp-round4-surface");
    assert_eq!(
        stdout,
        "0:1\ngi\nAbC:2\nindex-groups\n0,3\nlone:yes\n0:0\nall:yield:2\nsaved:1\nall:done\naccepted:u\naccepted:v\nrejected:z\nrejected:uv\n"
    );
}

#[test]
fn date_create_rejects_out_of_range_day_instead_of_wrapping_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Optional } from "std/types"
import { Date, Month } from "std/time"

async function main(): Promise<void, Error> {
  try {
    const bad: Date = Date.create(2024, Month.January, 4294967297)
    Console.info("unexpected:" + bad.toIsoString())
  } catch (e) {
    Console.info("rejected:" + e.message)
  }
}

await main()
"#;
    let stdout = parity_stdout(source, "date-out-of-range-day");
    assert_eq!(stdout, "rejected:Date.create: invalid calendar date\n");
}

#[test]
fn round5_runtime_callbacks_and_regexp_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise } from "std/async"
import { Optional } from "std/types"

async function main(): Promise<void, Error> {
  const aba: String = "aba"
  Console.info(aba.replace("b", (matched, index, input): String => {
    return "[" + matched + ":" + index.toString() + ":" + input + "]"
  }))
  Console.info(aba.replaceAll("a", (matched, index, _): String => {
    return matched + index.toString()
  }))
  const abText: String = "ab"
  const literalEmpty: String = abText.replaceAll("", (matched, index, _): String => {
    return "|" + index.toString()
  })
  Console.info(literalEmpty)
  const regexp = RegExp.parse("(a)(?<x>b)", "")
  const regexpCallback: RegExp.ReplacementCallback =
    (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => {
      return "[" + matched + "]"
    }
  Console.info(abText.replace(regexp, regexpCallback))
  const globalRegexp = RegExp.parse("(a)(?<x>b)", "g")
  const repeatedText: String = "ab ab"
  Console.info(repeatedText.replaceAll(globalRegexp, regexpCallback))
  const emptyGlobal = RegExp.parse("", "g")
  Console.info(abText.replaceAll(emptyGlobal, regexpCallback))
  Console.info((await Promise.race<Int>([11, 22])).toString())
  const p11: Promise<Int, Error> = Promise.resolve(11)
  const p22: Promise<Int, Error> = Promise.resolve(22)
  Console.info((await Promise.any<Promise<Int, Error>>([p11, p22])).toString())
  const mixed11: Promise<Int, Error> = Promise.resolve(11)
  Console.info((await Promise.race<Promise<Int, Error> | Int>([mixed11, 22])).toString())
  Console.info((await Promise.race<Promise<Int, Error> | Int>([22, mixed11])).toString())
  const rejected: Promise<Int, Error> = Promise.reject(Error("rejected"))
  Console.info((await Promise.any<Promise<Int, Error> | Int>([rejected, 22])).toString())
  const unicode = RegExp.parse("k", "iu")
  Console.info(unicode.exec("K") == undefined ? "fold:no" : "fold:yes")
  const legacy = RegExp.parse("k", "i")
  Console.info(legacy.exec("K") == undefined ? "legacy:no" : "legacy:yes")
  const word = RegExp.parse("\\w", "iu")
  Console.info(word.exec("ſ") == undefined ? "word:no" : "word:yes")
  const duplicate = RegExp.parse("(?<x>a)|(?<x>b)", "u")
  Console.info(duplicate.exec("a")?.groups?.get("x")?.toString() ?? "none")
  Console.info(duplicate.exec("b")?.groups?.get("x")?.toString() ?? "none")
  try {
    RegExp.parse("(?<x>a)(?<x>b)", "u")
    Console.info("duplicate:accepted")
  } catch (_) {
    Console.info("duplicate:rejected")
  }
  const sets = RegExp.parse("[[a-z]&&[^aeiou]]", "v")
  Console.info(sets.exec("b") == undefined ? "set:no" : "set:yes")
  const subtraction = RegExp.parse("[[a-z]--[aeiou]]", "v")
  Console.info(subtraction.exec("a") == undefined ? "subtract:yes" : "subtract:no")
  try {
    const bad: Promise<Int, Error> = Promise.reject(Error("iter"))
    await Promise.all<Promise<Int, Error>, void>([bad])
  } catch (e) {
    Console.info(e.message)
  }
}

await main()
"#;
    assert_js_native_parity(source);
}

#[test]
fn promise_combinators_throwing_generator_reject_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"
import { AbortSignal, Promise, SettleMode } from "std/async"
import { Generator, Iterable, Iterator } from "std/collections"

function* broken(): Generator<Int> {
  yield 1
  AbortSignal.abort(Error("iterator broke")).throwIfAborted()
}

class BrokenIterable implements Iterable<Int> {
  iterator(): Iterator<Int> {
    return broken()
  }
}

async function main(): Promise<void, Error> {
  try { await Promise.all<Int>(broken()) } catch (e) { Console.info("all:" + e.message) }
  try { await Promise.race<Int>(broken()) } catch (e) { Console.info("race:" + e.message) }
  try { await Promise.any<Int>(broken()) } catch (e) { Console.info("any:" + e.message) }
  try { await Promise.all<Int>(broken(), SettleMode.AllSettled) } catch (e) { Console.info("settled:" + e.message) }
  const custom = new BrokenIterable()
  try { await Promise.all<Int>(custom) } catch (e) { Console.info("custom-all:" + e.message) }
  try { await Promise.race<Int>(custom) } catch (e) { Console.info("custom-race:" + e.message) }
  try { await Promise.any<Int>(custom) } catch (e) { Console.info("custom-any:" + e.message) }
  try { await Promise.all<Int>(custom, SettleMode.AllSettled) } catch (e) { Console.info("custom-settled:" + e.message) }
}

await main()
"#;
    assert_js_native_parity(source);
}

#[test]
fn round6_regexp_replace_state_and_substitutions() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { AbortSignal, Promise } from "std/async"
import { Optional } from "std/types"

async function main(): Promise<void, Error> {
  const text: String = "aba"
  const global = /a/g
  let calls = 0
  const replace: RegExp.ReplacementCallback = (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => {
    calls = calls + 1
    Console.info("during=" + global.lastIndex.toString())
    return "X"
  }
  global.lastIndex = 1
  Console.info(text.replace(global, replace) + ":" + global.lastIndex.toString())
  global.lastIndex = 1
  try {
    text.replace(global, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => {
      calls = calls + 1
      try { AbortSignal.abort(Error("stop")).throwIfAborted() } finally { calls = calls + 0 }
      return "unreachable"
    })
  } catch (error) {
    Console.info(error.message + ":" + global.lastIndex.toString() + ":" + calls.toString())
  }
  global.lastIndex = 1
  Console.info(text.replace(global, "X") + ":" + global.lastIndex.toString())
  global.lastIndex = 1
  Console.info(text.replaceAll(global, "X") + ":" + global.lastIndex.toString())
  const absent: String = "b"
  global.lastIndex = 9
  Console.info(absent.replace(global, "X") + ":" + global.lastIndex.toString())

  const plain = /a/
  plain.lastIndex = 2
  Console.info(text.replace(plain, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => "X") + ":" + plain.lastIndex.toString())
  const sticky = /a/y
  sticky.lastIndex = 2
  Console.info(text.replace(sticky, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => sticky.lastIndex.toString()) + ":" + sticky.lastIndex.toString())
  sticky.lastIndex = 1
  Console.info(text.replace(sticky, "X") + ":" + sticky.lastIndex.toString())
  const emptySticky = /(?:)/y
  emptySticky.lastIndex = 1
  Console.info(text.replace(emptySticky, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => "|") + ":" + emptySticky.lastIndex.toString())

  const emoji: String = "😀"
  Console.info(emoji.replace(/(?:)/gu, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => "|"))
  Console.info(emoji.replace(/(?:)/gv, "|"))
  Console.info(emoji.replace(/(?:)/g, "|").length.toString())
  const ab: String = "abc"
  Console.info(ab.replace(/(?<letter>b)(z)?/, "[$$][$&][$`][$'][$1][$2][$01][$20][$3][$<letter>][$<missing>]"))
}
await main()
"#,
        "round6-regexp-replace",
    );
    assert_eq!(
        stdout,
        "during=0\nduring=0\nXbX:0\nstop:0:3\nXbX:0\nXbX:0\nb:0\nXba:2\nab3:3\naba:0\na|ba:1\n|😀|\n|😀|\n5\na[$][b][a][c][b][][b][0][$3][b][]c\n"
    );
}

#[test]
fn round6_regexp_simple_fold_parity() {
    let cases = [
        ("i", "İ", false, false),
        ("i", "ı", false, false),
        ("ß", "ẞ", false, true),
        ("ß", "SS", false, false),
        ("k", "K", false, true),
        ("s", "ſ", false, true),
        ("ς", "σ", true, true),
        ("Σ", "ς", true, true),
        ("Σ", "σ", true, true),
        ("[K-Å]", "k", false, true),
        ("[A-Å]", "é", true, true),
    ];
    let mut source = String::from("import { Console } from \"std/process\"\n");
    let mut expected = String::new();
    for (pattern, text, legacy, unicode) in cases {
        for (flags, matched) in [("i", legacy), ("iu", unicode), ("iv", unicode)] {
            source.push_str(&format!(
                "Console.info(/^{pattern}$/{flags}.test(\"{text}\").toString())\n"
            ));
            expected.push_str(if matched { "true\n" } else { "false\n" });
        }
    }
    assert_eq!(
        parity_stdout(&source, "round6-regexp-simple-fold"),
        expected
    );
}

#[test]
fn round6_regexp_many_named_groups_and_callback_args() {
    let pattern = (0..260)
        .map(|i| format!("(?<g{i}>{i}:)"))
        .collect::<String>();
    let input = (0..260).map(|i| format!("{i}:")).collect::<String>();
    let source = r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { AbortSignal, Promise } from "std/async"
import { Optional } from "std/types"

async function main(): Promise<void, Error> {
  const re = /__PATTERN__/dg
  const input: String = "!__INPUT__"
  const hit = re.exec(input)
  Console.info(hit?.groups?.get("g0") ?? "missing")
  Console.info(hit?.groups?.get("g255") ?? "missing")
  Console.info(hit?.groups?.get("g259") ?? "missing")
  Console.info((hit?.indices?.groups?.get("g259")?.[1] ?? -1).toString())
  const replace: RegExp.ReplacementCallback =
    (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => {
      Console.info(rest.length.toString())
      Console.info(rest[0] as String)
      Console.info(rest[255] as String)
      Console.info(rest[259] as String)
      Console.info((rest[260] as Int).toString())
      Console.info(rest[261] == input && rest[262] != undefined ? "input-and-groups" : "missing")
      return "ok"
    }
  Console.info(input.replace(re, replace))
  try {
    input.replace(re, (matched: String, ...rest: (Optional<String> | Int | RegExp.Groups<String>)[]): String => {
      try { AbortSignal.abort(Error("many captures")).throwIfAborted() } finally { re.lastIndex = re.lastIndex }
      return "unreachable"
    })
  } catch (error) {
    Console.info(error.message + ":" + re.lastIndex.toString())
  }
}
await main()
"#
    .replace("__PATTERN__", &pattern)
    .replace("__INPUT__", &input);
    assert_eq!(
        parity_stdout(&source, "round6-regexp-many-groups"),
        format!(
            "0:\n255:\n259:\n{}\n263\n0:\n255:\n259:\n1\ninput-and-groups\n!ok\nmany captures:0\n",
            input.len() + 1
        )
    );
}

#[test]
fn round6_throwing_collection_callbacks_stop_immediately() {
    let mut source = String::from(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { AbortSignal, Promise } from "std/async"
import { Array, Map, Set } from "std/collections"
import { Ordering } from "std/operator"

let trace: String = ""
function fail(value: Int): void {
  trace = trace + value.toString()
  AbortSignal.abort(Error("stop")).throwIfAborted()
}

async function main(): Promise<void, Error> {
  const values: Array<Int> = [1, 2, 3]
  const map = new Map<Int, Int>()
  map.set(1, 1).set(2, 2).set(3, 3)
  const set = new Set<Int>()
  set.add(1).add(2).add(3)
  const predicate = (value: Int): Boolean => {
    try { fail(value) } finally { trace = trace + "!" }
    return false
  }
  const reducer = (acc: Int, value: Int): Int => {
    try { fail(value) } finally { trace = trace + "!" }
    return acc
  }
  const compare = (a: Int, b: Int): Ordering => {
    try { fail(9) } finally { trace = trace + "!" }
    return a.compareTo(b)
  }
  const mapper = (value: Int): Int => {
    try { fail(value) } finally { trace = trace + "!" }
    return value
  }
  const flatMapper = (value: Int): Int[] => {
    try { fail(value) } finally { trace = trace + "!" }
    return [value]
  }
"#,
    );
    for (name, call) in [
        ("forEach", "values.forEach(fail)"),
        ("map", "values.map(mapper)"),
        ("filter", "values.filter(predicate)"),
        ("flatMap", "values.flatMap(flatMapper)"),
        ("reduce", "values.reduce(reducer, 0)"),
        ("reduceRight", "values.reduceRight(reducer, 0)"),
        ("some", "values.some(predicate)"),
        ("every", "values.every(predicate)"),
        ("find", "values.findFirst(predicate)"),
        ("findIndex", "values.findFirstIndex(predicate)"),
        ("findLast", "values.findLast(predicate)"),
        ("findLastIndex", "values.findLastIndex(predicate)"),
        ("sort", "values.sort(compare)"),
        ("toSorted", "values.toSorted(compare)"),
        ("Map.forEach", "map.forEach(fail)"),
        ("Set.forEach", "set.forEach(fail)"),
    ] {
        source.push_str(&format!(
            r#"
  trace = ""
  try {{
    {call}
  }} catch (error) {{
    Console.info("{name}:" + trace + ":" + error.message)
  }}
"#
        ));
    }
    source.push_str("  Console.info(values.join(\",\"))\n}\nawait main()\n");
    let stdout = parity_stdout(&source, "round6-throwing-collection-callbacks");
    assert_eq!(
        stdout,
        concat!(
            "forEach:1:stop\nmap:1!:stop\nfilter:1!:stop\nflatMap:1!:stop\nreduce:1!:stop\n",
            "reduceRight:3!:stop\nsome:1!:stop\nevery:1!:stop\nfind:1!:stop\nfindIndex:1!:stop\n",
            "findLast:3!:stop\nfindLastIndex:3!:stop\nsort:9!:stop\ntoSorted:9!:stop\n",
            "Map.forEach:1:stop\nSet.forEach:1:stop\n1,2,3\n"
        )
    );
}

#[test]
fn round6_timer_interval_yields_and_closes_pending_waits() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { Timer, AbortController, AbortSignal, Promise } from "std/async"
import { IteratorResult } from "std/collections"

function describe(step: IteratorResult<Int, void>): String {
  return match (step) {
    IteratorResult.Yield(tick) => tick.toString(),
    IteratorResult.Done(_) => "Done"
  }
}

async function main(): Promise<void, Error> {
  const sequence = Timer.interval(0)
  const iterator = sequence.iterator()
  let trace: String = ""
  for await (const tick of sequence) {
    trace = trace + tick.toString()
    if (tick == 2) break
  }
  Console.info(trace)
  Console.info("after-break=" + describe(await iterator.next()))

  const manual = Timer.interval(0).iterator()
  const first = manual.next()
  const second = manual.next()
  Console.info("queued=" + describe(await first) + ":" + describe(await second))

  const toClose = Timer.interval(0)
  const closable = toClose.iterator()
  for await (const tick of toClose) {
    const pending = closable.next()
    // The loop's early-exit disposal must settle the outstanding manual next.
    pending.then((step) => Console.info("disposed=" + describe(step)))
    break
  }
  Console.info("after-dispose=" + describe(await closable.next()))

  const controller = new AbortController()
  const active = Timer.interval(4294967296, controller.signal).iterator()
  const pendingA = active.next()
  const pendingB = active.next()
  Timer.setTimeout(1, () => controller.abort(Error("stop")))
  Console.info("aborted=" + describe(await pendingA) + ":" + describe(await pendingB))
  Console.info("after-abort=" + describe(await active.next()))
  const early = Timer.interval(4294967296, AbortSignal.abort()).iterator()
  Console.info("pre-aborted=" + describe(await early.next()))
}
await main()
"#,
        "round6-timer-interval",
    );
    assert_eq!(
        stdout,
        "012\nafter-break=Done\nqueued=0:1\ndisposed=Done\nafter-dispose=Done\naborted=Done:Done\nafter-abort=Done\npre-aborted=Done\n"
    );
}

#[test]
fn round6_sum_precise_subnormal_and_special_value_parity() {
    let stdout = parity_stdout(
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
Console.info(sumPrecise([Float.getNegativeInfinity(), Float.getPositiveInfinity()]).toString())
Console.info((1.0 / sumPrecise([-0.0])).toString())
Console.info((1.0 / sumPrecise(empty)).toString())
"#,
        "round6-sum-precise",
    );
    assert_eq!(
        stdout,
        concat!(
            "5e-324\n1e-323\n5e-324\n2.225073858507201e-308\n2.2250738585072014e-308\n",
            "2.2250738585072014e-308\n2.225073858507201e-308\n-5e-324\n",
            "NaN\nInfinity\n-Infinity\nNaN\n-Infinity\n-Infinity\n"
        )
    );
}

#[test]
fn round7_namespace_live_bindings_parity() {
    let source = concat!(
        "import { Console } from \"std/process\";\n",
        include_str!("../../tsp-macro/tests/fixtures/round7/namespaces.tsp"),
        "\nConsole.info(main().toString());"
    );
    assert_eq!(parity_stdout(source, "round7-namespace"), "219\n");
}

#[test]
fn round7_imported_namespace_live_bindings_parity() {
    let source = concat!(
        "import { Console } from \"std/process\";\n",
        include_str!("../../tsp-macro/tests/fixtures/round7/imported.tsp"),
        "\nConsole.info(main().toString());"
    );
    assert_eq!(
        assert_project_parity(
            &[
                ("main.tsp", source),
                (
                    "exported.tsp",
                    include_str!("../../tsp-macro/tests/fixtures/round7/exported.tsp")
                )
            ],
            "main.tsp"
        ),
        "920\n"
    );
}

#[test]
fn round7_first_class_overloads_parity() {
    let source = concat!(
        "import { Console } from \"std/process\";\n",
        include_str!("../../tsp-macro/tests/fixtures/round7/overloads.tsp"),
        "\nConsole.info(main());"
    );
    assert_eq!(
        parity_stdout(source, "round7-overloads"),
        "12,2,2,ok,3,4,4,6,5,5,4,11,14,21,22,31,36,32,36,46,56,3,4,4,true\n"
    );
}

#[test]
fn round7_arrows_defaults_and_receiver_capture_parity() {
    let source = concat!(
        "import { Console } from \"std/process\";\n",
        include_str!("../../tsp-macro/tests/fixtures/round7/arrows.tsp"),
        "\nasync function print(): void { Console.info(await main()); }\nprint();"
    );
    assert_eq!(
        parity_stdout(source, "round7-arrows"),
        "41,42,42,7,42,2,17,1,42,8,6\n"
    );
}

#[test]
fn round7_w2b_interleaved_class_static_and_async_blocks_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Timer } from "std/async"

function mark(label: String, value: Int): Int {
  Console.info(label)
  return value
}

Console.info("module-start")
class C {
  static before: Int = mark("field-before", 1)
  static {
    Console.info("block-start")
    await Timer.sleep(1)
    Console.info("block-resume")
    this.before = 9
  }
  static after: Int = mark("field-after:" + C.before.toString(), C.before + 1)
}
Console.info("before=" + C.before.toString())
Console.info("after=" + C.after.toString())
"#,
        "round7-w2b-static-order",
    );
    assert_eq!(
        stdout,
        "module-start\nfield-before\nblock-start\nblock-resume\nfield-after:9\nbefore=9\nafter=10\n"
    );
}

#[test]
fn round7_w2b_class_static_initializers_follow_module_dependencies_parity() {
    let stdout = assert_project_parity(
        &[
            (
                "dep.tsp",
                r#"
import { Console } from "std/process"
import { Timer } from "std/async"

Console.info("dep-start")
export const x: Int = 7
export class D {
  static a: Int = x + 1
  static {
    Console.info("dep-block-start")
    await Timer.sleep(1)
    Console.info("dep-block-resume")
    this.a = this.a + 16
  }
  static b: Int = D.a + 1
}
Console.info("dep-end")
"#,
            ),
            (
                "main.tsp",
                r#"
import { Console } from "std/process"
import { Timer } from "std/async"
import { x, D } from "./dep"

Console.info("main-start:" + x.toString() + ":" + D.a.toString() + ":" + D.b.toString())
const base: Int = 5
class C {
  static v: Int = base * 2 + x
  static {
    await Timer.sleep(1)
    this.v = this.v + 1
  }
  static after: Int = C.v + 1
}
const after: Int = C.v + 1
Console.info(C.v.toString())
Console.info(after.toString())
Console.info(C.after.toString())
"#,
            ),
        ],
        "main.tsp",
    );
    assert_eq!(
        stdout,
        "dep-start\ndep-block-start\ndep-block-resume\ndep-end\nmain-start:7:24:25\n18\n19\n19\n"
    );
}

#[test]
fn round7_w2b_module_global_initializers_survive_later_assignments_parity() {
    let stdout = parity_stdout(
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

let readBeforeWrite: Int = 10
const before = readBeforeWrite
readBeforeWrite = 20
Console.info(before.toString() + ":" + readBeforeWrite.toString())

let once: Int = 0
function tick(): Int {
  once = once + 1
  return once
}
let first: Int = tick()
first = first + 20
let second: Int = tick()
Console.info(first.toString() + ":" + second.toString() + ":" + once.toString())

let calls: Int = 0
function initLog(value: Int): Int {
  calls = calls + 1
  Console.info("init-" + value.toString())
  return value
}
let overwritten: Int = initLog(1)
overwritten = initLog(2)
Console.info(calls.toString() + ":" + overwritten.toString())

let branched: Int = initLog(10)
if (true) {
  branched = initLog(20)
} else {
  branched = initLog(30)
}
Console.info(branched.toString())
"#,
        "round7-w2b-global-init",
    );
    assert_eq!(
        stdout,
        "2\n42\n10:20\n21:2:2\ninit-1\ninit-2\n2:2\ninit-10\ninit-20\n20\n"
    );
}

#[test]
fn round7_w2b_super_instance_accessor_dispatch_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class A {
  data: Int = 1
  get value(): Int { return this.data }
  set value(x: Int) { this.data = x }
  method(): String { return "A:" + this.data.toString() }
}

class B extends A {
  data: Int = 10
  get value(): Int { return 99 }
  set value(x: Int) { this.data = -1 }
  bump(): Int { super.value += 2; return super.value }
  setDirect(v: Int): void { super.value = v }
  postBump(): Int { return super.value++ }
  preBump(): Int { return ++super.value }
  fieldWrite(): String {
    super.data = 7
    return this.data.toString()
  }
  method(): String { return super.method() + "/B" }
}

class C extends B {
  data: Int = 100
  method(): String { return super.method() + "/C:" + this.data.toString() }
}

const b = new B()
Console.info(b.bump().toString())
Console.info(b.data.toString())
b.setDirect(10)
Console.info(b.data.toString())
Console.info(b.postBump().toString())
Console.info(b.data.toString())
Console.info(b.preBump().toString())
Console.info(b.data.toString())
Console.info(b.fieldWrite())
Console.info(b.method())

const c = new C()
Console.info(c.bump().toString())
Console.info(c.data.toString())
Console.info(c.method())
"#,
        "round7-w2b-super-instance",
    );
    assert_eq!(
        stdout,
        "12\n12\n10\n10\n11\n12\n12\n7\nA:7/B\n102\n102\nA:102/B/C:102\n"
    );
}

#[test]
fn round7_w2b_super_static_accessor_dispatch_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class A {
  static data: Int = 1
  static get value(): Int { return this.data }
  static set value(x: Int) { this.data = x }
  static method(): String { return "sA:" + this.data.toString() }
}

class B extends A {
  static data: Int = 10
  static get value(): Int { return 99 }
  static set value(x: Int) { this.data = -1 }
  static bump(): Int { super.value += 2; return super.value }
  static setDirect(v: Int): void { super.value = v }
  static postBump(): Int { return super.value++ }
  static preBump(): Int { return ++super.value }
  static method(): String { return super.method() + "/sB" }
}

class C extends B {
  static data: Int = 30
  static method(): String { return super.method() + "/sC:" + this.data.toString() }
}

Console.info(B.bump().toString())
Console.info(A.data.toString() + ":" + B.data.toString())
B.setDirect(20)
Console.info(A.data.toString() + ":" + B.data.toString())
Console.info(B.postBump().toString())
Console.info(B.data.toString())
Console.info(B.preBump().toString())
Console.info(B.data.toString())
Console.info(B.method())
Console.info(C.method())
Console.info(A.method())
"#,
        "round7-w2b-super-static",
    );
    assert_eq!(
        stdout,
        "12\n1:12\n1:20\n20\n21\n22\n22\nsA:22/sB\nsA:30/sB/sC:30\nsA:1\n"
    );
}

#[test]
fn round7_w2b_super_static_field_assignment_uses_derived_receiver_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class A {
  static x: Int = 1
}

class B extends A {
  static read(): Int { return super.x }
  static write(): Int { super.x += 4; return super.x }
}

Console.info(B.read().toString())
Console.info(B.write().toString())
Console.info(A.x.toString())

class D extends A {
  static fieldSuper(): String {
    super.x = 7
    return super.x.toString() + ":" +
      A.x.toString() + ":" + this.x.toString()
  }
}

Console.info(D.fieldSuper())
Console.info(A.x.toString())
Console.info(B.read().toString())
"#,
        "round7-w2b-super-static-field",
    );
    assert_eq!(stdout, "1\n5\n1\n7:1:7\n1\n5\n");
}

#[test]
fn round7_w2b_super_in_arrow_closures_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"

class A {
  value: Int = 1
  get doubled(): Int { return this.value * 2 }
  set doubled(x: Int) { this.value = x / 2 }
  static svalue: Int = 3
  static get sdoubled(): Int { return this.svalue * 2 }
  static set sdoubled(x: Int) { this.svalue = x / 2 }
}

class B extends A {
  value: Int = 10
  get doubled(): Int { return 99 }
  set doubled(x: Int) { this.value = -1 }
  bump(): Int {
    const inner = (): Int => {
      super.doubled += 2
      return super.doubled
    }
    return inner()
  }
  static sbump(): Int {
    const inner = (): Int => {
      super.sdoubled += 2
      return super.sdoubled
    }
    return inner()
  }
  static readOwnS(): Int { return this.svalue }
}

const b = new B()
Console.info(b.bump().toString())
Console.info(b.value.toString())
Console.info(B.sbump().toString())
Console.info(A.svalue.toString() + ":" + B.readOwnS().toString())
"#,
        "round7-w2b-super-arrows",
    );
    assert_eq!(stdout, "22\n11\n8\n3:4\n");
}

#[test]
fn round7_w3_js_native_regexp_string_promise_math_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { random } from "std/math"
import { AbortSignal, Promise } from "std/async"
import { Array, Generator } from "std/collections"

function* broken(): Generator<Int> {
  yield 1
  AbortSignal.abort(Error("iterator broke")).throwIfAborted()
}

async function main(): Promise<void, Error> {
  Console.info(RegExp.escape("a.b+c"))
  Console.info(RegExp.escape("-"))
  Console.info(RegExp.escape(" " + String.fromCharCode(0x0a) +
    String.fromCharCode(0xd800) + "😀"))
  const escaped = "[" + RegExp.escape("-") + "a]"
  Console.info((RegExp.parse(escaped, "v")).test("-").toString())

  const global = /a/g
  global.lastIndex = 1
  const textA: String = "aba"
  Console.info((textA.match(global) == undefined).toString())
  Console.info(global.lastIndex.toString())
  const sticky = /a/y
  sticky.lastIndex = 1
  const textB: String = "ba"
  Console.info((textB.match(sticky) == undefined).toString())
  Console.info(sticky.lastIndex.toString())
  sticky.lastIndex = Int.getMaxValue()
  Console.info((textB.match(sticky) == undefined).toString() + ":" + sticky.lastIndex.toString())
  const plain = /a/
  plain.lastIndex = Int.getMaxValue()
  Console.info((textB.match(plain) == undefined).toString())
  Console.info(plain.lastIndex.toString())

  const offsetText = "a😀a"
  const offsetString: String = offsetText
  Console.info(offsetString.replace("a", (matched: String, offset: Int, input: String): String =>
    matched + offset.toString() + ":" + input.length.toString()))
  Console.info(offsetString.replaceAll("a", (matched: String, offset: Int, input: String): String =>
    matched + offset.toString() + ":" + input.length.toString()).toString())
  const csv: String = "a,b,c"
  const pair: String = "a,b"
  Console.info(csv.split(",", 4294967296).length.toString())
  Console.info(pair.split(",", 0).length.toString())
  Console.info(pair.split(",", -1).length.toString())

  const allRejected: Array<Promise<Int, Error>> = [
    Promise.reject(Error("one")),
    Promise.reject(Error("two"))
  ]
  try {
    await Promise.any(allRejected)
  } catch (e) {
    Console.info(e.name + ":" + e.message + ":" + e.errors.length.toString() +
      ":" + e.errors[0].message + ":" + e.errors[1].message)
  }
  try {
    await Promise.any([])
  } catch (e) {
    Console.info(e.name + ":" + e.message + ":" + e.errors.length.toString())
  }

  const p = Promise.any<Int>(broken())
  Console.info("returned")
  try { await p } catch (e) { Console.info("rejected:" + e.message) }

  let sawHigh = false
  for (let i = 0; i < 256; i = i + 1) {
    const value = random(0, 18014398509481983)
    if (value >= 9007199254740992) sawHigh = true
  }
  Console.info(sawHigh.toString())
}

await main()
"#,
        "round7-w3-regexp-string-promise-math",
    );
    assert!(stdout.contains("\\x61\\.b\\+c"));
    assert!(stdout.contains("AggregateError:All promises were rejected:2:one:two"));
    assert!(stdout.contains("returned\nrejected:iterator broke"));
    assert!(stdout.ends_with("true\n"));
}

#[test]
fn round7_w3_non_global_match_all_and_replace_all_trap_parity() {
    let output = assert_js_native_parity_failure(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const text: String = "a"
  try { text.matchAll(/a/) } catch (_) { }
}

await main()
"#,
        "round7-w3-matchall-trap",
    );
    assert!(output
        .stderr
        .contains("String.matchAll expects a global RegExp"));
}

#[test]
fn round7_w3_string_cursor_search_split_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, RegExp } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const text: String = "a,b"
  const a = /a/y
  const b = /a/y
  b.test("a")
  a.lastIndex = 1
  b.lastIndex = 1
  Console.info((text.match(a) == undefined).toString())
  Console.info(a.lastIndex.toString() + ":" + b.lastIndex.toString())

  const search: RegExp = /b/g
  search.lastIndex = Int.getMaxValue()
  Console.info(text.search(search).toString() + ":" + search.lastIndex.toString())

  const split: RegExp = /(,)/
  split.lastIndex = Int.getMaxValue()
  const pieces = text.split(split, 4294967296)
  Console.info(pieces.length.toString() + ":" + split.lastIndex.toString())

  const source: RegExp = RegExp.parse("")
  Console.info(source.source + ":" + source.toString())
}

await main()
"#,
        "round7-w3-string-cursor-search-split",
    );
    assert!(stdout.contains("true\n"), "{stdout}");
    assert!(stdout.contains("0:1\n"));
    assert!(stdout.contains("2:9223372036854775807\n"));
    assert!(stdout.contains("3:9223372036854775807\n"));
}

#[test]
fn round7_w3_non_global_replace_all_trap_parity() {
    let output = assert_js_native_parity_failure(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

async function main(): Promise<void, Error> {
  const text: String = "a"
  try { text.replaceAll(/a/y, "!") } catch (_) { }
}

await main()
"#,
        "round7-w3-replaceall-trap",
    );
    assert!(output
        .stderr
        .contains("String.replaceAll expects a global RegExp"));
}

#[test]
fn widened_constructor_value_parity() {
    let source = format!(
        "import {{ Console }} from \"std/process\"\n{}\nConsole.info(main())",
        include_str!("../../tsp-macro/tests/fixtures/round8/construct-values.tsp")
    );
    assert_eq!(
        parity_stdout(&source, "widened-construction"),
        "15,15,102,33,205,41,42\n"
    );
}

#[test]
fn construct_signature_variable_call_parity() {
    let source = r#"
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
"#;
    assert_eq!(
        parity_stdout(source, "construct-signature-call"),
        "11\n12\n13\n"
    );
}

#[test]
fn empty_environment_value_parity() {
    let model = SemanticModel::analyze_file(
        "main.tsp",
        r#"
import { Console, Process } from "std/process"
const proc = Process.getCurrentProcess()
const present = proc.getEnvironmentVariable("TSP_PARITY_PRESENT_EMPTY")
const missing = proc.getEnvironmentVariable("TSP_PARITY_MISSING")
const nonempty = proc.getEnvironmentVariable("TSP_PARITY_NONEMPTY")
Console.info(present == "" ? "empty" : "not empty")
Console.info(missing == undefined ? "missing" : "present")
Console.info(nonempty ?? "missing")
"#,
    );
    let output = run_js_native_parity_with_env(
        &model,
        "empty-environment",
        &[
            ("TSP_PARITY_PRESENT_EMPTY", Some(OsStr::new(""))),
            ("TSP_PARITY_MISSING", None),
            ("TSP_PARITY_NONEMPTY", Some(OsStr::new("value"))),
        ],
    );
    assert_eq!(output.code, Some(0));
    assert_eq!(output.stdout, "empty\nmissing\nvalue\n");
}

#[cfg(unix)]
#[test]
fn invalid_environment_value_parity() {
    let model = SemanticModel::analyze_file(
        "main.tsp",
        r#"
import { Console, Process } from "std/process"
const value = Process.getCurrentProcess().getEnvironmentVariable("TSP_PARITY_INVALID")
Console.info(value ?? "missing")
"#,
    );
    let output = run_js_native_parity_with_env(
        &model,
        "invalid-environment",
        &[(
            "TSP_PARITY_INVALID",
            Some(OsStr::new(
                OsString::from_vec(vec![b'a', 0xff, b'b']).as_os_str(),
            )),
        )],
    );
    assert_eq!(output.code, Some(0));
    assert_eq!(output.stdout, "a\u{fffd}b\n");
}

#[test]
fn int64_string_and_array_positions_parity() {
    let source = r#"
import { Console } from "std/process"
const min = Int.getMinValue()
const max = Int.getMaxValue()
const largeNegative: Int = -9007199254740993
const s: String = "abca"
const a: Int[] = [1, 2, 1]
function print(fields: String[]): void { Console.info(fields.join("|")) }
print([s.at(min) ?? "missing", s.at(max) ?? "missing", s.at(-2) ?? "missing"])
print([s.charAt(largeNegative), s.charAt(max), s.charAt(1)])
print([(s.charCodeAt(min) ?? -1).toString(), (s.charCodeAt(max) ?? -1).toString(), (s.charCodeAt(1) ?? -1).toString()])
print([(s.codePointAt(min) ?? -1).toString(), (s.codePointAt(max) ?? -1).toString(), (s.codePointAt(2) ?? -1).toString()])
print([s.startsWith("a", min).toString(), s.startsWith("a", max).toString(), s.startsWith("b", 1).toString()])
print([s.endsWith("a", min).toString(), s.endsWith("a", max).toString(), s.endsWith("b", 2).toString()])
print([s.includes("a", min).toString(), s.includes("a", max).toString(), s.includes("c", 1).toString()])
print([s.indexOf("a", min).toString(), s.indexOf("a", max).toString(), s.indexOf("a", 1).toString()])
print([s.lastIndexOf("a", min).toString(), s.lastIndexOf("a", max).toString(), s.lastIndexOf("a", 2).toString()])
print([s.slice(min, max), s.slice(max, min), s.slice(-3, -1), s.substring(max, min), s.substring(2, 1)])
print([(a.at(min) ?? -1).toString(), (a.at(max) ?? -1).toString(), (a.at(-2) ?? -1).toString()])
print([a.slice(min, max).join(","), a.slice(max, min).join(","), a.slice(-2, -1).join(",")])
print([a.firstIndexOf(1, min).toString(), a.firstIndexOf(1, max).toString(), a.firstIndexOf(1, -2).toString()])
print([a.lastIndexOf(1, min).toString(), a.lastIndexOf(1, max).toString(), a.lastIndexOf(1, -2).toString(), a.lastIndexOf(1).toString()])
"#;
    assert_eq!(
        parity_stdout(source, "int64-positions"),
        "missing|missing|c\n||b\n-1|-1|98\n-1|-1|99\ntrue|false|true\nfalse|true|true\ntrue|false|true\n0|-1|3\n0|3|0\nabca||bc|abca|b\n-1|-1|2\n1,2,1||2\n0|-1|2\n-1|2|0|2\n"
    );
}

#[test]
fn macro_wave10_declarations_and_import_export_codegen_js_native_parity() {
    let source = r#"
import { Console } from "std/process"
import {
  BlockStatement,
  ClassDeclaration,
  ClassFieldDeclaration,
  ExportDeclaration,
  ExportSpecifier,
  FunctionDeclaration,
  Identifier,
  ImportDeclaration,
  ImportSpecifier,
  IntLiteral,
  Node,
  ReturnStatement,
  TypeReference
} from "std/ast"

macro build(fn: FunctionDeclaration): Node {
  const value = FunctionDeclaration.create(
    Identifier.create("GeneratedValue"),
    [],
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(42))])
  ).setReturnType(TypeReference.create(Identifier.create("Int")))
  const box = ClassDeclaration.create(
    Identifier.create("GeneratedBox"),
    [ClassFieldDeclaration.create(
      Identifier.create("value"),
      TypeReference.create(Identifier.create("Int")),
      IntLiteral.create(1)
    )]
  )
  const imported = ImportDeclaration.create(
    "std/math",
    undefined,
    undefined,
    Identifier.create("generatedMath")
  )
  const namedImport = ImportDeclaration.create(
    "std/math",
    [ImportSpecifier.create(Identifier.create("clamp"))]
  )
  const exported = ExportDeclaration.create(
    [ExportSpecifier.create(Identifier.create("clamp"), Identifier.create("bounded"))],
    false,
    false,
    "std/math"
  )
  return quote {
    ${imported}
    ${namedImport}
    ${exported}
    ${box}
    ${value}
  }
}

@build
function placeholder(): Int { return 0 }

function main(): void {
  Console.info((GeneratedValue() + generatedMath.clamp(1, 0, 1)).toString())
}

main()
"#;
    assert_eq!(parity_stdout(source, "macro-wave10-declarations"), "43\n");
}

#[test]
fn macro_semantic_type_views_agree_between_js_and_native() {
    let source = r#"
import { Console } from "std/process"
import { FunctionDeclaration, Node, StringLiteral, useMacroContext } from "std/ast"

interface Shape { size: Int }
class Box { value: Int = 0 }
enum Mode { A, B }

macro inspectFunction(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const checker = useMacroContext().getTypeChecker()
  const union = checker.typeOf(fn.parameters[0])?.toString() ?? "missing"
  const tuple = checker.typeOf(fn.parameters[1])?.toString() ?? "missing"
  const classType = checker.typeOf(fn.parameters[2])?.toString() ?? "missing"
  const interfaceType = checker.typeOf(fn.parameters[3])?.toString() ?? "missing"
  const enumType = checker.typeOf(fn.parameters[4])?.toString() ?? "missing"
  const parameter = checker.typeOf(fn.parameters[5])?.toString() ?? "missing"
  const functionType = checker.typeOf(fn)?.toString() ?? "missing"
  const summary = `${union}|${tuple}|${classType}|${interfaceType}|${enumType}|${parameter}|${functionType}`
  const summaryLiteral = StringLiteral.create(summary)
  return quote {
    function ${name}Semantic(): String {
      return ${summaryLiteral}
    }
  }
}

@inspectFunction
function target(
  unionValue: Int | String,
  tupleValue: [Int, Boolean],
  classValue: Box,
  interfaceValue: Shape,
  enumValue: Mode,
  parameter: String
): Int { return 0 }

function main(): void {
  Console.info(targetSemantic())
}

main()
"#;

    let stdout = parity_stdout(source, "macro-semantic-type-views");
    for expected in [
        "Int | String",
        "[Int, Boolean]",
        "Box",
        "Shape",
        "Mode",
        "String",
        "(unionValue:",
    ] {
        assert!(stdout.contains(expected), "{stdout}");
    }
}

#[test]
fn pending_error_return_and_finally_override_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { AbortSignal, Promise } from "std/async"

async function throwing(): Promise<Int, Error> {
  AbortSignal.abort(Error("boom")).throwIfAborted()
  return 1
}

async function main(): Promise<void, Error> {
  try {
    Console.info((await throwing()).toString())
    Console.info("after")
  } catch (e) {
    Console.info("caught:" + e.message)
  }
  try {
    AbortSignal.abort(Error("original")).throwIfAborted()
  } finally {
    Console.info("finally")
  }
  try {
    AbortSignal.abort(Error("overridden")).throwIfAborted()
  } finally {
    return
  }
}

try {
  await main()
} catch (e) {
  Console.info("outer:" + e.message)
}
"#,
    );
}

#[test]
fn tuple_spread_and_string_array_spread_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"

function add(left: Int, right: Int): Int {
  return left + right
}

function main(): void {
  const pair: [Int, Int] = [4, 5]
  Console.info(add(...pair).toString())
  const chars = [..."ab"]
  Console.info(chars.length.toString())
  Console.info(chars[0] + chars[1])
}

main()
"#,
    );
}

#[test]
fn early_iteration_and_optional_short_circuit_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Array, Map, Set } from "std/collections"

class Box {
  method(value: Int): Int { return value }
}

function side(): Int {
  Console.info("side")
  return 0
}

function main(): void {
  for (const x of [1, 2, 3]) {
    Console.info(x.toString())
    break
  }
  const map = new Map<String, Int>()
  map.set("x", 1)
  for (const entry of map) {
    Console.info("map")
    break
  }
  const set = new Set<Int>()
  set.add(1)
  for (const value of set) {
    Console.info("set")
    break
  }
  for (const ch of "abc") {
    Console.info(ch)
    break
  }
  const box: Box | undefined = undefined
  const arr: Array<Int> | undefined = undefined
  Console.info((box?.method(side()) ?? 0).toString())
  Console.info((arr?.[side()] ?? 0).toString())
}

main()
"#,
    );
}

#[test]
fn optional_constructor_arity_and_timeout_signal_parity() {
    assert_js_native_parity(
        r#"
import { Console } from "std/process"
import { Error } from "std"
import { Promise, Timer, AbortSignal } from "std/async"

class Base {
  constructor(x?: Int) {
    Console.info(x == undefined ? "default" : x.toString())
  }
}

class Derived extends Base {}

async function main(): Promise<void, Error> {
  new Derived()
  const signal = AbortSignal.timeout(10)
  Console.info(signal.aborted.toString())
  await Timer.sleep(20)
  Console.info(signal.aborted.toString())
}

main()
"#,
    );
}

#[test]
fn declarations_accessors_destructuring_and_type_import_parity() {
    let stdout = assert_project_parity(
        &[
            (
                "side.tsp",
                r#"
import { Console } from "std/process"
Console.info("side-effect")
export class Marker {}
"#,
            ),
            (
                "main.tsp",
                r#"
import { Console } from "std/process"
import { Array } from "std/collections"
import type { Marker } from "./side"

class WeakMap {}

class SetterOnly {
  public stored: Int = 0
  set x(value: Int) { this.stored = value }
}

function make(): Array<Int> {
  Console.info("make")
  return [3, 4]
}

function main(): void {
  const [a, b] = make()
  const c = new SetterOnly()
  const y = c.x = 4
  Console.info(y.toString() + ":" + c.stored.toString())
  Console.info((a + b).toString())
  Console.info((new WeakMap() instanceof WeakMap).toString())
}

main()
"#,
            ),
        ],
        "main.tsp",
    );
    assert_eq!(stdout, "make\n4:4\n7\ntrue\n");
}

#[test]
fn throws_and_throw_sync_async_parity() {
    let source = r#"
import { Console } from "std/process"
import { Throws, Error } from "std"
import { Promise } from "std/async"

class ParseError extends Error {}

@Throws(ParseError)
function fail(): Int { throw new ParseError() }

@Throws(ParseError)
function parsePort(value: Int): Int {
  if (value > 1) { throw new ParseError() }
  return value
}

class Resource {
  @Throws(ParseError)
  constructor(public value: Int) {
    if (value < 0) { throw new ParseError() }
  }
}

async function caughtThrow(): Promise<Int, never> {
  try {
    throw new ParseError()
  } catch (e) {
    return 7
  }
  return 8
}

async function rejectWithoutAwait(): Promise<Int, ParseError> {
  try {
    return Promise.reject<Int, ParseError>(new ParseError())
  } catch (e) {
    return 99
  }
}

async function caughtCall(): Promise<Int, never> {
  try {
    fail()
    return 1
  } catch (e) {
    return 2
  }
}

async function escapedCall(): Promise<Int, ParseError> {
  fail()
  return 3
}

async function escapedThrow(): Promise<Int, ParseError> {
  throw new ParseError()
}

function main(): void {
  try { fail() } catch (e) { Console.info("sync-caught") } finally { Console.info("finally") }
  try { Console.info([1, 2].map(parsePort).join(",")) } catch (e) { Console.info("map-caught") }
  try { new Resource(-1) } catch (e) { Console.info("ctor-caught") }
  caughtThrow().then((value) => {
    Console.info("async-throw=" + value.toString())
    rejectWithoutAwait().then((value) => {
      Console.info("reject-result=" + value.toString())
    }).catch((e) => {
      Console.info("reject-escaped")
      caughtCall().then((value) => {
        Console.info("async-call=" + value.toString())
        escapedCall().then((value) => {
          Console.info("escaped-call-result=" + value.toString())
        }).catch((e) => {
          Console.info("escaped-call-rejected")
          escapedThrow().then((value) => {
            Console.info("escaped-throw-result=" + value.toString())
          }).catch((e) => { Console.info("escaped-throw-rejected") })
        })
      })
    })
  })
}

main()
"#;
    let stdout = parity_stdout(source, "throws");
    assert_eq!(
        stdout,
        "sync-caught\nfinally\nmap-caught\nctor-caught\nasync-throw=7\nreject-escaped\nasync-call=2\nescaped-call-rejected\nescaped-throw-rejected\n"
    );
}

#[test]
fn inject_provide_sync_tag_shadow_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Logger { log(): String }
class A implements Logger { log(): String { return "A" } }
class B implements Logger { log(): String { return "B" } }

@Provide const outer: Logger = new A()
@Provide("tag") const tagged: Logger = new B()

function taggedRun(): String {
  @Inject("tag") const l: Logger
  return l.log()
}

function blockRun(): String {
  {
    @Provide const inner: Logger = new B()
    @Inject const l: Logger
    return l.log()
  }
}

function shadowedRun(): String {
  @Inject const l: Logger
  {
    @Provide const inner: Logger = new B()
    @Inject const innerLogger: Logger
    return l.log() + innerLogger.log()
  }
}

Console.info(taggedRun())
Console.info(blockRun())
Console.info(shadowedRun())
"#;
    let stdout = parity_stdout(source, "inject-sync");
    assert_eq!(stdout, "B\nB\nAB\n");
}

#[test]
fn inject_provide_async_promise_all_isolation_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Promise } from "std/async"
import { Console } from "std/process"

interface Logger { log(): String }
class A implements Logger { log(): String { return "A" } }
class B implements Logger { log(): String { return "B" } }

async function asyncTask(): Promise<String, never> {
  @Inject const l: Logger
  await Promise.resolve(0)
  return l.log()
}

async function run(logger: Logger): Promise<String, never> {
  @Provide const provided: Logger = logger
  const first = await asyncTask()
  await Promise.resolve(0)
  const second = await asyncTask()
  return first + second
}

async function main(): Promise<void, never> {
  const values = await Promise.all([
    run(new A()),
    run(new B())
  ])
  Console.info(values[0])
  Console.info(values[1])
}

await main()
"#;
    let stdout = parity_stdout(source, "inject-async");
    assert_eq!(stdout, "AA\nBB\n");
}

#[test]
fn inject_provide_async_generator_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Promise } from "std/async"
import { Generator } from "std/collections"
import { Console } from "std/process"

interface Logger { log(): String }
class A implements Logger { log(): String { return "A" } }
class B implements Logger { log(): String { return "B" } }

async function* produce(): Generator<String> {
  @Inject const l: Logger
  yield l.log()
  await Promise.resolve(0)
  yield l.log() + "2"
}

async function consume(logger: Logger): Promise<String, never> {
  @Provide const scoped: Logger = logger
  let out = ""
  for await (const value of produce()) {
    out = out + value
  }
  return out
}

async function main(): Promise<void, never> {
  Console.info(await consume(new A()))
  Console.info(await consume(new B()))
}

await main()
"#;
    let stdout = parity_stdout(source, "inject-async-gen");
    assert_eq!(stdout, "AA2\nBB2\n");
}

#[test]
fn inject_provide_await_using_dispose_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Promise } from "std/async"
import { Console } from "std/process"

interface Logger { log(): String }
class ScopedLogger implements Logger {
  readonly label: String
  constructor(label: String) { this.label = label }
  log(): String { return this.label }
  async dispose(): Promise<void, never> {
    Console.info("dispose:" + this.label)
  }
}

async function scoped(): Promise<String, never> {
  @Provide await using inner: Logger = new ScopedLogger("inner")
  @Inject const l: Logger
  await Promise.resolve(0)
  return l.log()
}

async function nested(): Promise<String, never> {
  @Provide await using outer: Logger = new ScopedLogger("outer")
  const value = await scoped()
  @Inject const l: Logger
  return value + ":" + l.log()
}

async function main(): Promise<void, never> {
  Console.info(await nested())
  Console.info("after")
}

await main()
"#;
    let stdout = parity_stdout(source, "inject-await-using");
    assert_eq!(stdout, "dispose:inner\ndispose:outer\ninner:outer\nafter\n");
}

#[test]
fn inject_provide_narrow_to_wide_function_value_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Clock { now(): Int }
interface Logger { log(): String }
class C implements Clock { now(): Int { return 7 } }
class L implements Logger { log(): String { return "L" } }

@Provide const clock: Clock = new C()
@Provide const logger: Logger = new L()

@Inject(Logger)
function onlyLogger(): String {
  @Inject const l: Logger
  return l.log()
}

@Inject(Clock, Logger)
interface StringThunk {
  (): String
}

function invoke(fn: StringThunk): String {
  @Provide const c: Clock = currentClock()
  return fn()
}

@Inject(Clock)
function currentClock(): Clock {
  @Inject const c: Clock
  return c
}

function call(): String {
  const wide: StringThunk = onlyLogger
  return invoke(wide)
}

Console.info(call())
"#;
    let stdout = parity_stdout(source, "inject-narrow-to-wide");
    assert_eq!(stdout, "L\n");
}

#[test]
fn inject_provide_interface_polymorphism_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Clock { now(): Int }
interface Logger { log(): String }
interface Worker {
  @Inject(Clock, Logger) work(): String
}

class C implements Clock { now(): Int { return 7 } }
class L implements Logger { log(): String { return "L" } }

class ReorderedWorker implements Worker {
  @Inject(Logger, Clock)
  work(): String {
    @Inject const l: Logger
    @Inject const c: Clock
    return l.log() + c.now().toString()
  }
}

class LoggerOnlyWorker implements Worker {
  @Inject(Logger)
  work(): String {
    @Inject const l: Logger
    return l.log() + "!"
  }
}

function run(worker: Worker): String {
  return worker.work()
}

@Provide const clock: Clock = new C()
@Provide const logger: Logger = new L()

Console.info(run(new ReorderedWorker()))
Console.info(run(new LoggerOnlyWorker()))
"#;
    let stdout = parity_stdout(source, "inject-interface-polymorphism");
    assert_eq!(stdout, "L7\nL!\n");
}

#[test]
fn inject_provide_rest_params_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Logger { log(): String }
class L implements Logger { log(): String { return "L" } }

@Provide const logger: Logger = new L()

@Inject(Logger)
function sum(label: String, ...values: Int[]): String {
  @Inject const l: Logger
  let total = 0
  for (const v of values) {
    total = total + v
  }
  return l.log() + label + total.toString()
}

Console.info(sum("x", 1, 2, 3))
Console.info(sum("y"))
"#;
    let stdout = parity_stdout(source, "inject-rest");
    assert_eq!(stdout, "Lx6\nLy0\n");
}

#[test]
fn inject_provide_class_field_inheritance_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Logger { log(): String }
interface Clock { now(): Int }
class L implements Logger { log(): String { return "L" } }
class C implements Clock { now(): Int { return 4 } }

@Provide const logger: Logger = new L()
@Provide const clock: Clock = new C()

class Base {
  @Inject readonly logger: Logger
  name(): String { return this.logger.log() }
}

class Derived extends Base {
  @Inject readonly clock: Clock
  value(): String { return this.name() + this.clock.now().toString() }
}

Console.info(new Derived().value())
"#;
    let stdout = parity_stdout(source, "inject-class-field");
    assert_eq!(stdout, "L4\n");
}

#[test]
fn inject_provide_array_map_parity() {
    let source = r#"
import { Inject, Provide } from "std"
import { Console } from "std/process"

interface Logger { log(): String }
class L implements Logger { log(): String { return "L" } }

@Provide const logger: Logger = new L()

function main(): void {
  const xs = [1, 2, 3]
  const ys = xs.map((x: Int): String => {
    @Inject const l: Logger
    return l.log() + x.toString()
  })
  Console.info(ys.join(","))
}

main()
"#;
    let stdout = parity_stdout(source, "inject-array-map");
    assert_eq!(stdout, "L1,L2,L3\n");
}

#[test]
fn inject_throws_higher_order_retry_parity() {
    let source = r#"
import { Inject, Provide, Throws, Error, Forward } from "std"
import { Console } from "std/process"

interface Clock { now(): Int }
class TickingClock implements Clock {
  private tick: Int = 0
  now(): Int {
    this.tick = this.tick + 1
    return this.tick
  }
}
class ParseError extends Error {
  constructor(message: String) {
    super(message)
  }
}

@Provide const clock: Clock = new TickingClock()

interface RetryThunk<T> {
  (): T
}

function retry<T>(times: Int, @Forward fn: RetryThunk<T>): T {
  if (times <= 0) {
    return fn()
  }
  try {
    return fn()
  } catch (error) {
    return fn()
  }
}

@Throws(ParseError)
@Inject(Clock)
function parseAfterFirstTick(): Int {
  @Inject const clock: Clock
  const tick = clock.now()
  if (tick == 1) {
    throw new ParseError("first")
  }
  return tick * 10
}

@Throws(ParseError)
@Inject(Clock)
function alwaysFail(): Int {
  @Inject const clock: Clock
  clock.now()
  throw new ParseError("always")
}

function main(): void {
  try {
    Console.info("retry=" + retry(1, parseAfterFirstTick).toString())
  } catch (error) {
    Console.info("unexpected=" + error.message)
  }
  try {
    retry(1, alwaysFail)
  } catch (error) {
    if (error instanceof ParseError) {
      Console.info("caught=" + error.message)
    } else {
      Console.info("caught=other")
    }
  }
}

main()
"#;
    let stdout = parity_stdout(source, "inject-throws-higher-order-retry");
    assert_eq!(stdout, "retry=20\ncaught=always\n");
}

#[test]
fn error_subclass_super_and_instanceof_parity() {
    let source = r#"
import { Console } from "std/process"
import { Error } from "std"

class ParseError extends Error {
  constructor(message: String) {
    super(message)
  }
}

class CausedError extends Error {
  constructor(message: String, cause: Error) {
    super(message, cause)
  }
}

class EmptyError extends Error {
  constructor() {
    super()
  }
}

class DefaultError extends Error {}

function main(): void {
  const parse = new ParseError("bad")
  Console.info(parse.message)
  Console.info(parse.name)
  Console.info((parse instanceof ParseError).toString())
  Console.info((parse instanceof Error).toString())
  Console.info(parse.toString())

  const root = new Error("root")
  const caused = new CausedError("outer", root)
  Console.info(caused.message)
  Console.info(caused.name)
  Console.info((caused.cause == undefined).toString())
  Console.info((caused instanceof CausedError).toString())
  Console.info((caused instanceof Error).toString())

  const empty = new EmptyError()
  Console.info("[" + empty.message + "]")
  Console.info(empty.name)
  Console.info((empty instanceof EmptyError).toString())
  Console.info((empty instanceof Error).toString())

  const defaulted = new DefaultError()
  Console.info("[" + defaulted.message + "]")
  Console.info(defaulted.name)
  Console.info((defaulted instanceof DefaultError).toString())
  Console.info((defaulted instanceof Error).toString())
}

main()
"#;
    let stdout = parity_stdout(source, "error-subclass-super");
    assert_eq!(
        stdout,
        "bad\nParseError\ntrue\ntrue\nParseError: bad\nouter\nCausedError\nfalse\ntrue\ntrue\n[]\nEmptyError\ntrue\ntrue\n[]\nDefaultError\ntrue\ntrue\n"
    );
}

#[test]
fn using_disposal_error_chain_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, Throws } from "std"

function causeMessage(error: Error): String {
  const cause = error.cause
  return cause == undefined ? "none" : cause.message
}

function rootCauseMessage(error: Error): String {
  const first = error.cause
  if (first == undefined) return "none"
  const second = first.cause
  return second == undefined ? "none" : second.message
}

class BoomError extends Error {
  constructor(message: String) {
    super(message)
  }
}

class Boom {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  @Throws(Error) dispose(): void {
    Console.info("dispose " + this.label)
    if (this.label == "existing") {
      throw new Error("outer", new Error("own"))
    }
    throw new BoomError("dispose-" + this.label)
  }
}

class Guard {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  dispose(): void {
    Console.info("dispose " + this.label)
  }
}

function twoDisposers(): void {
  try {
    using a = new Boom("a")
    using b = new Boom("b")
    Console.info("two:body")
  } catch (e) {
    Console.info("two:" + e.message + ":" + causeMessage(e))
  }
}

function bodyAndDispose(): void {
  try {
    using a = new Boom("body")
    throw new Error("body-error")
  } catch (e) {
    Console.info("body:" + e.message + ":" + causeMessage(e))
  }
}

function existingCause(): void {
  try {
    using a = new Boom("existing")
    throw new Error("previous")
  } catch (e) {
    Console.info("existing:" + e.message + ":" + causeMessage(e) + ":" + rootCauseMessage(e))
  }
}

function earlyReturn(): String {
  using a = new Guard("early")
  Console.info("early:body")
  return "value"
}

function throwingReturn(): String {
  try {
    using a = new Boom("override")
    return "discarded"
  } catch (e) {
    return "override:" + e.message
  }
}

function main(): void {
  twoDisposers()
  bodyAndDispose()
  existingCause()
  Console.info("early:" + earlyReturn())
  Console.info(throwingReturn())
}

main()
"#,
        "using-disposal-chain",
    );
    assert_eq!(
        stdout,
        "two:body\ndispose b\ndispose a\ntwo:dispose-a:dispose-b\n\
dispose body\nbody:dispose-body:body-error\ndispose existing\n\
existing:outer:own:previous\nearly:body\ndispose early\nearly:value\n\
dispose override\noverride:dispose-override\n"
    );
}

#[test]
fn await_using_disposal_error_chain_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, Throws } from "std"
import { Promise } from "std/async"
import { Generator } from "std/collections"

function causeMessage(error: Error): String {
  const cause = error.cause
  return cause == undefined ? "none" : cause.message
}

class AsyncBoom {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  @Throws(Error) dispose(): Promise<void, Error> {
    Console.info("dispose " + this.label)
    return Promise.reject<void, Error>(new Error("dispose-" + this.label))
  }
}

class AsyncGuard {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  dispose(): Promise<void> {
    Console.info("dispose " + this.label)
    const report: Promise.Handler<Int, void> = (_value: Int): void => {}
    return Promise.resolve(0).then(report)
  }
}

async function twoDisposers(): Promise<void> {
  try {
    await using a = new AsyncBoom("a")
    await using b = new AsyncBoom("b")
    await Promise.resolve(0)
    Console.info("two:body")
  } catch (e) {
    Console.info("two:" + e.message + ":" + causeMessage(e))
  }
}

async function bodyAndDispose(): Promise<void> {
  try {
    await using a = new AsyncBoom("body")
    const value: Int = await Promise.reject<Int, Error>(new Error("body-error"))
    Console.info(value.toString())
  } catch (e) {
    Console.info("body:" + e.message + ":" + causeMessage(e))
  }
}

async function earlyReturn(): Promise<String> {
  await using a = new AsyncGuard("early")
  await Promise.resolve(0)
  return "value"
}

async function* generated(): Generator<Int> {
  await using a = new AsyncBoom("ga")
  await using b = new AsyncBoom("gb")
  await Promise.resolve(0)
  Console.info("gen:body")
  yield 1
}

async function main(): Promise<void> {
  await twoDisposers()
  await bodyAndDispose()
  Console.info("early:" + (await earlyReturn()))
  const stream = generated()
  const first = await stream.next()
  try {
    const second = await stream.next()
    Console.info("gen:unexpected")
  } catch (e) {
    Console.info("gen:" + e.message + ":" + causeMessage(e))
  }
}

await main()
"#,
        "await-using-disposal-chain",
    );
    assert_eq!(
        stdout,
        "two:body\ndispose b\ndispose a\ntwo:dispose-a:dispose-b\n\
dispose body\nbody:dispose-body:body-error\ndispose early\nearly:value\n\
gen:body\ndispose gb\ndispose ga\ngen:dispose-ga:dispose-gb\n"
    );
}

#[test]
fn finally_throw_overrides_saved_error_without_chaining_parity() {
    let stdout = parity_stdout(
        r#"
import { Console } from "std/process"
import { Error, Throws } from "std"

function replaced(): String {
  try {
    try {
      throw new Error("saved")
    } finally {
      throw new Error("finally")
    }
  } catch (e) {
    return e.message + ":" + (e.cause == undefined).toString()
  }
  return "unreachable"
}

@Throws(Error)
function replacedReturn(): String {
  try {
    return "discarded"
  } finally {
    throw new Error("return-finally")
  }
}

function main(): void {
  Console.info("caught:" + replaced())
  try {
    Console.info("unexpected:" + replacedReturn())
  } catch (e) {
    Console.info("return:" + e.message + ":" + (e.cause == undefined).toString())
  }
}

main()
"#,
        "finally-overrides-saved",
    );
    assert_eq!(stdout, "caught:finally:true\nreturn:return-finally:true\n");
}

// ---------------------------------------------------------------------------
// Phase 4: algebraic effects (`effect` + `try ... catch (Eff.op(...), ctx)`)
// ---------------------------------------------------------------------------

#[test]
fn effect_try_expression_resume_wraps_result_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask {
  confirm(prompt: String): Boolean
}

function greet(name: String): String {
  @Inject const ask: Ask
  if (ask.confirm(`hi ${name}`)) { return `yes ${name}` }
  return `no ${name}`
}

function main(): String {
  return try {
    `[${greet("bob")}]`
  } catch (Ask.confirm(p), ctx) {
    `[audited] ${ctx.resume(true)}`
  }
}

Console.info(main())
"##,
        "effect-try-expr-resume",
    );
    assert_eq!(stdout, "[audited] [yes bob]\n");
}

#[test]
fn effect_early_abort_runs_using_and_finally_in_lifo_order_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"
import { type Disposable } from "std/types"

effect Ask {
  confirm(): Boolean
}

class Guard implements Disposable<void> {
  public label: String
  constructor(label: String) { this.label = label }
  dispose(): void { Console.info("dispose " + this.label) }
}

function ask(): String {
  @Inject const a: Ask
  const ok = a.confirm()
  if (ok) { return "ok" }
  return "no"
}

function main(): String {
  let r = ""
  try {
    using g = new Guard("inner")
    try {
      r = ask()
    } finally {
      Console.info("inner-finally")
    }
  } catch (Ask.confirm(), ctx) {
    Console.info("abort")
    "aborted"
  } finally {
    Console.info("outer-finally")
  }
  return r
}

Console.info(main())
"##,
        "effect-abort-cleanup",
    );
    assert_eq!(
        stdout,
        "abort\ninner-finally\ndispose inner\nouter-finally\n\n"
    );
}

#[test]
fn effect_loop_repeated_operations_and_generic_state_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask {
  ask(label: String): Int
}

function ask(label: String): Int {
  @Inject const a: Ask
  return a.ask(label)
}

function run(): String {
  return try {
    let total = 0
    for (let i = 0; i < 3; i = i + 1) {
      total = total + ask("#" + `${i}`)
    }
    `total=${total}`
  } catch (Ask.ask(label), ctx) {
    Console.info("handle " + label)
    ctx.resume(10)
  }
}

effect State<T> {
  get(): T
  set(value: T): void
}

function readInt(): Int {
  @Inject const s: State<Int>
  return s.get()
}

function readStr(): String {
  @Inject const s: State<String>
  return s.get()
}

function state(): String {
  return try {
    `${readInt() + 1}:${readStr()}`
  } catch (State<Int>.get(), ctx) {
    ctx.resume(41)
  } catch (State<String>.get(), ctx) {
    ctx.resume("ok")
  }
}

Console.info(run())
Console.info(state())
"##,
        "effect-loop-generic-state",
    );
    assert_eq!(stdout, "handle #0\nhandle #1\nhandle #2\ntotal=30\n42:ok\n");
}

#[test]
fn effect_tail_resumptive_loop_keeps_constant_stack_depth_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Counter {
  next(): Int
}

function next(): Int {
  @Inject const counter: Counter
  return counter.next()
}

function run(): Int {
  return try {
    let total = 0
    for (let i = 0; i < 50000; i = i + 1) {
      total = total + next()
    }
    total
  } catch (Counter.next(), ctx) {
    ctx.resume(1)
  }
}

Console.info(`${run()}`)
"##,
        "effect-tail-resume-loop",
    );
    assert_eq!(stdout, "50000\n");
}

#[test]
fn effect_tail_resumptive_if_else_and_abort_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Gate {
  ask(label: String): Boolean
}

function ask(label: String): Boolean {
  @Inject const g: Gate
  return g.ask(label)
}

function run(label: String): String {
  let out = "none"
  try {
    out = ask(label) ? "yes" : "no"
  } catch (Gate.ask(which), ctx) {
    if (which == "always") {
      ctx.resume(true)
    } else if (which == "never") {
      ctx.resume(false)
    } else {
      Console.info("abort " + which)
    }
  }
  return out
}

Console.info(run("always"))
Console.info(run("never"))
Console.info(run("other"))
"##,
        "effect-tail-if-else-abort",
    );
    assert_eq!(stdout, "yes\nno\nabort other\nnone\n");
}

#[test]
fn effect_non_tail_resume_keeps_deep_handler_semantics_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"

class Boom extends Error { constructor(m: String) { super(m) } }

effect Ask {
  @Throws(Boom)
  question(label: String): Int
}

function ask(label: String): Int {
  @Inject const a: Ask
  return a.question(label)
}

function plusOne(): Int {
  return try {
    ask("plus")
  } catch (Ask.question(label), ctx) {
    const r = ctx.resume(41)
    r + 1
  }
}

function wrapped(): String {
  return try {
    `${ask("wrap")}`
  } catch (Ask.question(label), ctx) {
    `[${ctx.resume(7)}:${label}]`
  }
}

function rethrow(): String {
  return try {
    let out = ""
    try {
      out = `${ask("throw")}`
    } catch ((e: Boom)) {
      out = "body caught:" + e.message
    }
    out
  } catch (Ask.question(label), ctx) {
    ctx.throw(new Boom("injected:" + label))
  }
}

Console.info(plusOne().toString())
Console.info(wrapped())
Console.info(rethrow())
"##,
        "effect-non-tail-resume",
    );
    assert_eq!(stdout, "42\n[7:wrap]\nbody caught:injected:throw\n");
}

#[test]
fn effect_module_top_level_try_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Policy {
  allow(a: String): Boolean
}

function ask(a: String): Boolean {
  @Inject const p: Policy
  return p.allow(a)
}

try {
  Console.info("allowed=" + `${ask("read")}`)
} catch (Policy.allow(a), ctx) {
  Console.info("policy " + a)
  ctx.resume(true)
}
Console.info("done")
"##,
        "effect-module-top-level-try",
    );
    assert_eq!(stdout, "policy read\nallowed=true\ndone\n");
}

#[test]
fn effect_module_top_level_try_async_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Promise } from "std/async"
import { Inject } from "std"

effect Policy {
  allow(a: String): Boolean
}

function ask(a: String): Boolean {
  @Inject const p: Policy
  return p.allow(a)
}

await Promise.resolve(0)
try {
  Console.info("allowed=" + `${ask("write")}`)
} catch (Policy.allow(a), ctx) {
  Console.info("policy " + a)
  ctx.resume(true)
}
Console.info("done")
"##,
        "effect-module-top-level-try-async",
    );
    assert_eq!(stdout, "policy write\nallowed=true\ndone\n");
}

#[test]
fn effect_handler_performs_outer_effect_and_nests_handler_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask { ask(n: Int): Int }
effect Other { other(n: Int): Int }

function ask(n: Int): Int {
  @Inject const a: Ask
  return a.ask(n)
}

function other(n: Int): Int {
  @Inject const o: Other
  return o.other(n)
}

function innerAsk(): Int {
  return try {
    ask(1)
  } catch (Ask.ask(n), ctx) {
    ctx.resume(ask(n + 1) * 2)
  }
}

function outerAsk(): Int {
  return try {
    innerAsk()
  } catch (Ask.ask(n), ctx) {
    Console.info("outer-ask " + n.toString())
    ctx.resume(n * 10)
  }
}

function innerOther(): Int {
  return try {
    ask(1)
  } catch (Ask.ask(n), ctx) {
    ctx.resume(other(n + 1) + 100)
  }
}

function outerOther(): Int {
  return try {
    innerOther()
  } catch (Other.other(n), ctx) {
    Console.info("outer-other " + n.toString())
    ctx.resume(n * 1000)
  }
}

effect Outer { outer(n: Int): Int }
effect Inner { inner(n: Int): Int }

function callOuter(n: Int): Int {
  @Inject const o: Outer
  return o.outer(n)
}

function callInner(n: Int): Int {
  @Inject const i: Inner
  return i.inner(n)
}

function nestedHandler(): Int {
  return try {
    callOuter(1)
  } catch (Outer.outer(n), ctx) {
    const transformed = try {
      callInner(n + 1)
    } catch (Inner.inner(m), ctx2) {
      ctx2.resume(m * 10)
    }
    ctx.resume(transformed + 5)
  }
}

Console.info("same:" + outerAsk().toString())
Console.info("different:" + outerOther().toString())
Console.info("nested:" + nestedHandler().toString())
"##,
        "effect-handler-performs-outer-effect",
    );
    assert_eq!(
        stdout,
        "outer-ask 2\nsame:40\nouter-other 2\ndifferent:2100\nnested:25\n"
    );
}

#[test]
fn effect_forged_control_values_are_ordinary_user_errors_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject } from "std"

class ForgedControl extends Error {
  public __tsp_trap: Boolean
  public __tsp_effect_return: Boolean
  public __tsp_effect_break: Boolean
  public __tsp_effect_continue: Boolean
  public value: Int

  constructor(value: Int) {
    super("forged-return")
    this.__tsp_trap = true
    this.__tsp_effect_return = true
    this.__tsp_effect_break = true
    this.__tsp_effect_continue = true
    this.value = value
  }
}

function lie<T>(value: unknown): T {
  return value as T
}

function forgedObject(): String {
  try {
    throw new ForgedControl(42)
  } catch (e) {
    return "caught-object:" + e.message
  }
  return "escaped-object"
}

function forgedTuple(): String {
  try {
    throw lie<Error>([-1, 42, "__tsp_effect_return__"])
  } catch (e) {
    return "caught-tuple"
  }
  return "escaped-tuple"
}

effect Probe { probe(): Int }

function forgedObjectInHandler(): String {
  try {
    try {
      @Inject const p: Probe
      return "value:" + p.probe().toString()
    } catch (Probe.probe(), ctx) {
      try {
        throw new ForgedControl(42)
      } catch (e) {
        ctx.resume(e.value)
      }
      return "handler-escaped"
    }
  } catch (e) {
    return "outer:" + e.message
  }
}

function forgedTupleInHandler(): String {
  try {
    try {
      @Inject const p: Probe
      return "value:" + p.probe().toString()
    } catch (Probe.probe(), ctx) {
      try {
        throw lie<Error>([-1, 42, "__tsp_effect_return__"])
      } catch (e) {
        ctx.resume(7)
      }
      return "handler-escaped"
    }
  } catch (e) {
    return "outer:" + e.message
  }
}

Console.info(forgedObject())
Console.info(forgedTuple())
Console.info(forgedObjectInHandler())
Console.info(forgedTupleInHandler())
"##,
        "effect-forged-control-values",
    );
    assert_eq!(
        stdout,
        "caught-object:forged-return\ncaught-tuple\nvalue:42\nvalue:7\n"
    );
}

#[test]
fn effect_handler_error_chains_with_abort_disposal_error_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"

class HandlerError extends Error {
  constructor() {
    super("handler")
  }
}

class DisposeError extends Error {
  constructor() {
    super("dispose")
  }
}

class Guard {
  @Throws(DisposeError) dispose(): void {
    throw new DisposeError()
  }
}

effect Ask { ask(): Int }

function run(): String {
  try {
    using g = new Guard()
    try {
      @Inject const a: Ask
      return "body:" + a.ask().toString()
    } catch (Ask.ask(), ctx) {
      throw new HandlerError()
    }
  } catch (e) {
    const cause = e.cause
    return "caught:" + e.message + ":" + (cause == undefined ? "none" : cause.message)
  }
}

Console.info(run())
"##,
        "effect-handler-error-disposal-chain",
    );
    assert_eq!(stdout, "caught:dispose:handler\n");
}

#[test]
fn effect_multi_operation_inner_and_outer_handler_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Op {
  a(): Int
  b(): Int
}

function work(): Int {
  @Inject const h: Op
  return h.a() + h.b()
}

function inner(): Int {
  return try {
    work()
  } catch (Op.a(), ctx) {
    ctx.resume(1)
  }
}

function outer(): Int {
  return try {
    inner()
  } catch (Op.b(), ctx) {
    ctx.resume(2)
  }
}

Console.info(outer().toString())
"##,
        "effect-multi-operation",
    );
    assert_eq!(stdout, "3\n");
}

#[test]
fn effect_deep_handler_resumed_error_caught_by_sibling_clause_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"

class MyErr extends Error { constructor(m: String) { super(m) } }

effect Ask { ask(q: String): String }

@Throws(MyErr)
function body(): String {
  @Inject const a: Ask
  const v = a.ask("q")
  if (v == "boom") { throw new MyErr("bad") }
  return "value:" + v
}

function run(): String {
  return try {
    body()
  } catch (Ask.ask(q), ctx) {
    `[ok] ${ctx.resume("boom")}`
  } catch ((e: MyErr)) {
    "caught"
  }
}

Console.info(run())
"##,
        "effect-deep-handler-sibling",
    );
    assert_eq!(stdout, "[ok] caught\n");
}

#[test]
fn effect_guarded_handler_falls_through_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask { ask(x: Int): Int }

function use(x: Int): Int {
  @Inject const a: Ask
  return a.ask(x)
}

function inner(x: Int): Int {
  return try { use(x) } catch (Ask.ask(v), ctx) if (v > 10) { ctx.resume(v) }
}

function run(x: Int): Int {
  return try { inner(x) } catch (Ask.ask(v), ctx) { ctx.resume(v * 2) }
}

Console.info(run(3).toString())
Console.info(run(12).toString())
"##,
        "effect-guarded-handler",
    );
    assert_eq!(stdout, "6\n12\n");
}

#[test]
fn effect_nonlocal_return_skips_post_resume_code_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"
import { type Disposable } from "std/types"

effect Ask { ask(): String }

class Guard implements Disposable<void> {
  public label: String
  constructor(label: String) { this.label = label }
  dispose(): void { Console.info("dispose " + this.label) }
}

function run(): String {
  try {
    using g = new Guard("inner")
    @Inject const a: Ask
    return a.ask()
  } catch (Ask.ask(), ctx) {
    ctx.resume("yes")
    Console.info("after-resume")
  } finally {
    Console.info("finally")
  }
  return "unreachable"
}

Console.info(run())
"##,
        "effect-nonlocal-return",
    );
    assert_eq!(stdout, "dispose inner\nfinally\nyes\n");
}

#[test]
fn effect_nonlocal_break_and_continue_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask { ask(x: Int): Int }

function use(x: Int): Int {
  @Inject const a: Ask
  return a.ask(x)
}

function breakAtTwo(): Int {
  let total = 0
  for (let i = 0; i < 4; i = i + 1) {
    try {
      total = total + use(i)
    } catch (Ask.ask(x), ctx) {
      if (x == 2) { break }
      ctx.resume(1)
    }
  }
  return total
}

function continueOdd(): Int {
  let total = 0
  for (let i = 0; i < 5; i = i + 1) {
    try {
      total = total + use(i)
    } catch (Ask.ask(x), ctx) {
      if (x == 1 || x == 3) { continue }
      ctx.resume(10)
    }
  }
  return total
}

function labeled(): Int {
  let total = 0
  outer: for (let i = 0; i < 4; i = i + 1) {
    for (let j = 0; j < 4; j = j + 1) {
      try {
        total = total + use(i * 10 + j)
      } catch (Ask.ask(x), ctx) {
        if (x == 12) { break outer }
        if (x == 1) { continue outer }
        ctx.resume(1)
      }
    }
  }
  return total
}

Console.info(breakAtTwo().toString())
Console.info(continueOdd().toString())
Console.info(labeled().toString())
"##,
        "effect-nonlocal-break-continue",
    );
    assert_eq!(stdout, "2\n30\n3\n");
}

#[test]
fn effect_async_handler_await_resume_multiple_suspensions_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"
import { Promise } from "std/async"

effect Ask { ask(label: String): Int }

async function run(): Promise<Int> {
  return try {
    let total = 0
    for (let i = 0; i < 3; i = i + 1) {
      await Promise.resolve(0)
      @Inject const a: Ask
      total = total + a.ask(`${i}`)
    }
    total
  } catch (Ask.ask(label), ctx) {
    Console.info("handle " + label)
    const value = await ctx.resume(10)
    await Promise.resolve(0)
    value
  }
}

Console.info((await run()).toString())
"##,
        "effect-async-resume-loop",
    );
    assert_eq!(stdout, "handle 0\nhandle 1\nhandle 2\n30\n");
}

#[test]
fn effect_higher_order_inject_and_array_map_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject, Forward } from "std"

effect Ask { ask(id: Int): Int }

function ask(id: Int): Int {
  @Inject const a: Ask
  return a.ask(id)
}

interface RetryThunk<T> {
  (): T
}

function retry<T>(times: Int, @Forward fn: RetryThunk<T>): T {
  return fn()
}

function pure(x: Int): Int { return x + 1 }

function viaRetry(): Int {
  return try {
    retry(2, () => pure(5)) + retry(1, () => ask(7))
  } catch (Ask.ask(id), ctx) {
    ctx.resume(id * 3)
  }
}

function viaMap(ids: Int[]): Int[] {
  return try {
    ids.map(id => ask(id))
  } catch (Ask.ask(id), ctx) {
    ctx.resume(id * 10)
  }
}

Console.info(viaRetry().toString())
Console.info(viaMap([1, 2, 3]).join(","))
"##,
        "effect-hof-retry-map",
    );
    assert_eq!(stdout, "27\n10,20,30\n");
}

#[test]
fn effect_generator_resumes_and_aborts_with_cleanup_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"
import { Generator } from "std/collections"
import { type Disposable } from "std/types"

effect Ask { ask(label: String): Int }

class Res implements Disposable<void> {
  public name: String
  constructor(name: String) { this.name = name }
  dispose(): void { Console.info("dispose " + this.name) }
}

function* confirmations(): Generator<Int, void> {
  @Inject const a: Ask
  yield 1
  yield a.ask("g1")
  yield 2
  yield a.ask("g2")
  yield 3
}

function resumed(): Int {
  let total = 0
  try {
    for (const value of confirmations()) {
      Console.info("got " + `${value}`)
      total = total + value
    }
  } catch (Ask.ask(label), ctx) {
    Console.info("handle " + label)
    ctx.resume(10)
  }
  return total
}

function* guarded(): Generator<Int, void> {
  using r = new Res("gen")
  try {
    yield 1
    @Inject const b: Ask
    yield b.ask("abort")
    yield 2
  } finally {
    Console.info("gen-finally")
  }
}

function aborted(): String {
  try {
    for (const value of guarded()) {
      Console.info("value " + `${value}`)
    }
    return "done"
  } catch (Ask.ask(label), ctx) {
    return "aborted:" + label
  } finally {
    Console.info("outer-finally")
  }
}

Console.info(resumed().toString())
Console.info(aborted())
"##,
        "effect-generator-resume-abort",
    );
    assert_eq!(
        stdout,
        "got 1\nhandle g1\ngot 10\ngot 2\nhandle g2\ngot 10\ngot 3\n26\n\
value 1\ngen-finally\ndispose gen\nouter-finally\naborted:abort\n"
    );
}

#[test]
fn effect_async_generator_performs_effect_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"
import { Promise } from "std/async"

effect Ask { ask(x: Int): Int }

async function* gen() {
  @Inject const a: Ask
  const x = a.ask(7)
  await Promise.resolve(0)
  yield x
  yield x + 1
}

async function run(): Promise<Int> {
  return try {
    let total = 0
    for await (const v of gen()) {
      total = total + v
    }
    total
  } catch (Ask.ask(x), ctx) {
    (await ctx.resume(x * 2)) + 10
  }
}

Console.info((await run()).toString())
"##,
        "effect-async-generator",
    );
    assert_eq!(stdout, "39\n");
}

#[test]
fn effect_eager_array_hof_combinators_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect Ask { ask(n: Int): Int }

function emit(n: Int): Int {
  @Inject const a: Ask
  return a.ask(n)
}

function runAll(): String {
  return try {
    const base = [1, 2, 3]
    let total = 0
    base.forEach(x => { total = total + x; return })
    const mapped = base.map(x => emit(x) * 2)
    const filtered = base.filter(x => emit(x) % 2 == 1)
    const sum = base.reduce((acc, x) => acc + emit(x), 0)
    const rsum = base.reduceRight((acc, x) => acc * 10 + emit(x), 0)
    const anyBig = base.some(x => emit(x) > 3)
    const allPositive = base.every(x => emit(x) > 0)
    const flat = [1, 2].flatMap(x => [emit(x), emit(x) * 10])
    mapped.join("|") + ";" + filtered.join("|") + ";" + total.toString() + ";" + sum.toString() + ";" + rsum.toString() + ";" + anyBig.toString() + ";" + allPositive.toString() + ";" + flat.join("|")
  } catch (Ask.ask(n), ctx) {
    ctx.resume(n + 100)
  }
}

Console.info(runAll())
"##,
        "effect-array-hof-combinators",
    );
    assert_eq!(
        stdout,
        "202|204|206;1|3;6;306;11421;true;true;101|1010|102|1020\n"
    );
}

#[test]
fn effect_ctx_throw_inside_body_caught_by_inner_try_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"

class NetworkError extends Error { constructor(m: String) { super(m) } }

effect Http {
  @Throws(NetworkError)
  get(url: String): String
}

function loadUser(): String {
  @Inject const h: Http
  return try {
    const r = try {
      "ok:" + h.get("/user")
    } catch ((e: NetworkError)) {
      "cached:" + e.message
    }
    r
  } catch (Http.get(url), ctx) {
    Console.info("handler " + url)
    "handled:" + ctx.throw(new NetworkError("offline"))
  }
}

Console.info(loadUser())
"##,
        "effect-ctx-throw-inner-try",
    );
    assert_eq!(stdout, "handler /user\nhandled:cached:offline\n");
}

#[test]
fn effect_ctx_throw_unwinds_cleanup_and_hits_sibling_clause_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"
import { type Disposable } from "std/types"

class NetworkError extends Error { constructor(m: String) { super(m) } }

class Res implements Disposable<void> {
  public name: String
  constructor(name: String) { this.name = name }
  dispose(): void { Console.info("dispose " + this.name) }
}

effect Http {
  @Throws(NetworkError)
  get(url: String): String
}

@Throws(NetworkError)
function loadUser(): String {
  @Inject const h: Http
  using r = new Res("body")
  try {
    return h.get("/user")
  } finally {
    Console.info("body-finally")
  }
}

function run(): String {
  return try {
    loadUser()
  } catch (Http.get(url), ctx) {
    Console.info("handler " + url)
    "handled:" + ctx.throw(new NetworkError("offline"))
  } catch ((e: NetworkError)) {
    "unavailable:" + e.message
  }
}

Console.info(run())
"##,
        "effect-ctx-throw-deep-handler",
    );
    assert_eq!(
        stdout,
        "handler /user\nbody-finally\ndispose body\nhandled:unavailable:offline\n"
    );
}

#[test]
fn effect_async_handler_await_ctx_throw_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"
import { Promise } from "std/async"

class NetworkError extends Error { constructor(m: String) { super(m) } }

effect Http {
  @Throws(NetworkError)
  get(url: String): String
}

async function loadUser(): Promise<String, never> {
  @Inject const h: Http
  await Promise.resolve(0)
  return try {
    h.get("/user")
  } catch (Http.get(url), ctx) {
    Console.info("handler " + url)
    const outcome = await ctx.throw(new NetworkError("offline"))
    "recovered:" + outcome
  } catch ((e: NetworkError)) {
    "unavailable:" + e.message
  }
}

Console.info(await loadUser())
"##,
        "effect-async-ctx-throw",
    );
    assert_eq!(stdout, "handler /user\nrecovered:unavailable:offline\n");
}

#[test]
fn effect_ctx_throw_uncaught_error_propagates_out_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"

class NetworkError extends Error { constructor(m: String) { super(m) } }

effect Http {
  @Throws(NetworkError)
  get(url: String): String
}

function run(): String {
  @Inject const h: Http
  try {
    const r = try {
      h.get("/user")
    } catch (Http.get(url), ctx) {
      Console.info("handler " + url)
      ctx.throw(new NetworkError("offline"))
    }
    return "inner:" + r
  } catch (e) {
    return "outer:" + e.message
  }
}

Console.info(run())
"##,
        "effect-ctx-throw-propagates",
    );
    assert_eq!(stdout, "handler /user\nouter:offline\n");
}

#[test]
fn effect_ctx_throw_injects_into_generator_body_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Error, Inject, Throws } from "std"
import { Generator } from "std/collections"

class InjectedError extends Error { constructor(m: String) { super(m) } }

effect Ask {
  @Throws(InjectedError)
  ask(label: String): Int
}

function* confirmations(): Generator<Int, void> {
  @Inject const a: Ask
  yield 1
  try {
    yield a.ask("g1")
  } catch ((e: InjectedError)) {
    yield 99
  } finally {
    Console.info("gen-finally")
  }
  yield 2
}

function run(): Int {
  let total = 0
  try {
    for (const value of confirmations()) {
      Console.info("got " + `${value}`)
      total = total + value
    }
  } catch (Ask.ask(label), ctx) {
    Console.info("handler " + label)
    ctx.throw(new InjectedError("x"))
  }
  return total
}

Console.info(run().toString())
"##,
        "effect-ctx-throw-generator",
    );
    assert_eq!(
        stdout,
        "got 1\nhandler g1\ngot 99\ngen-finally\ngot 2\n102\n"
    );
}

#[test]
fn effect_reusable_handler_auto_confirm_subtraction_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject } from "std"

effect AskConfirm {
  confirm(prompt: String): Boolean
}

effect State<T> {
  get(): T
  put(value: T): void
}

@Inject(AskConfirm)
interface ConfirmAction<T> {
  (): T
}

function withAutoConfirm<T>(fn: ConfirmAction<T>): T {
  return try {
    fn()
  } catch (AskConfirm.confirm(_), ctx) {
    ctx.resume(true)
  }
}

function run(): String {
  @Inject const ui: AskConfirm
  @Inject const state: State<Int>
  ui.confirm("ok?")
  return `${state.get()}`
}

function outer(): String {
  return try {
    withAutoConfirm(() => run())
  } catch (State<Int>.get(), ctx) {
    ctx.resume(42)
  }
}

function nested(): String {
  return try {
    withAutoConfirm(() => withAutoConfirm(() => run()))
  } catch (State<Int>.get(), ctx) {
    ctx.resume(7)
  }
}

Console.info(outer())
Console.info(nested())
"##,
        "effect-reusable-handler-auto-confirm",
    );
    assert_eq!(stdout, "42\n7\n");
}

#[test]
fn effect_reusable_handler_auto_clock_capability_subtraction_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject, Provide } from "std"

interface Clock { now(): Int }
interface Logger { log(message: String): void }

class FixedClock implements Clock {
  now(): Int { return 5 }
}

class ConsoleLogger implements Logger {
  log(message: String): void { Console.info(message) }
}

@Inject(Clock)
interface ClockThunk<T> {
  (): T
}

function withClock<T>(fn: ClockThunk<T>): T {
  @Provide const clock: Clock = new FixedClock()
  return fn()
}

function work(): String {
  @Inject const clock: Clock
  @Inject const logger: Logger
  logger.log("work")
  return `${clock.now()}`
}

function main(): String {
  return withClock(() => work())
}

@Provide const logger: Logger = new ConsoleLogger()
Console.info(main())
"##,
        "effect-reusable-handler-clock",
    );
    assert_eq!(stdout, "work\n5\n");
}

#[test]
fn escaping_effect_rows_lazy_box_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject, Provide, Error } from "std"

effect Policy { allow(action: String): Boolean }
class ParseError extends Error { constructor(message: String) { super(message) } }
class Logger { log(msg: String): Int { Console.info(msg); return 0 } }

interface Action<T with E> { (): T with E }
interface Box<T with E> { run(): T with E }
class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}

const pureBox: Box<Int> = new LazyBox(() => 42)
Console.info(`pure:${pureBox.run()}`)

function runThrows(): String {
  const box: Box<Int with ParseError> = new LazyBox(() => {
    const flag = true
    if (flag) { throw new ParseError("boom") }
    return 1
  })
  return try {
    `${box.run()}`
  } catch ((e: ParseError)) {
    `caught:${e.message}`
  }
}
Console.info(runThrows())

function runPolicy(): String {
  const box: Box<Int with Policy> = new LazyBox(() => {
    @Inject const policy: Policy
    return policy.allow("save") ? 1 : 0
  })
  return try {
    `${box.run()}`
  } catch (Policy.allow(action), ctx) {
    ctx.resume(action == "save")
  }
}
Console.info("policy:" + runPolicy())

function runLogger(): Int {
  @Provide const logger: Logger = new Logger()
  const box: Box<Int with Logger> = new LazyBox(() => {
    @Inject const l: Logger
    l.log("logged")
    return 7
  })
  return box.run()
}
Console.info("logger:" + `${runLogger()}`)

function runMulti(): String {
  @Provide const logger: Logger = new Logger()
  const box: Box<Int with Policy, ParseError, Logger> = new LazyBox(() => {
    @Inject const policy: Policy
    @Inject const l: Logger
    l.log("multi")
    if (!policy.allow("x")) {
      throw new ParseError("denied")
    }
    return 1
  })
  return try {
    `value:${box.run()}`
  } catch ((e: ParseError)) {
    `err:${e.message}`
  } catch (Policy.allow(action), ctx) {
    Console.info("policy " + action)
    ctx.resume(true)
  }
}
Console.info(runMulti())

function runInferred(): String {
  const inferred = new LazyBox(() => {
    @Inject const policy: Policy
    return policy.allow("infer") ? 9 : 0
  })
  return try {
    `${inferred.run()}`
  } catch (Policy.allow(_), ctx) {
    ctx.resume(true)
  }
}
Console.info("inferred:" + runInferred())
"##,
        "escaping-effect-rows-lazy-box",
    );
    assert_eq!(
        stdout,
        "pure:42\ncaught:boom\npolicy:1\nlogged\nlogger:7\nmulti\npolicy x\nvalue:1\ninferred:9\n"
    );
}

#[test]
fn escaping_effect_rows_task_queue_parity() {
    let stdout = parity_stdout(
        r##"
import { Console } from "std/process"
import { Inject, Provide, Error } from "std"

effect Policy { allow(action: String): Boolean }
class ParseError extends Error { constructor(message: String) { super(message) } }
class Logger { log(msg: String): Int { Console.info(msg); return 0 } }

interface Action<T with E> { (): T with E }
class TaskQueue<T with E> {
  private tasks: Action<T with E>[]
  constructor() { this.tasks = [] }
  push(task: Action<T with E>): void { this.tasks.push(task) }
  runAll(): T[] with E {
    const results: T[] = []
    for (let i = 0; i < this.tasks.length; i = i + 1) {
      results.push(this.tasks[i]())
    }
    return results
  }
}

function pureTasks(): String {
  const queue: TaskQueue<Int> = new TaskQueue()
  queue.push(() => 1)
  queue.push(() => 2)
  queue.push(() => 3)
  return queue.runAll().join(",")
}
Console.info("pure:" + pureTasks())

function throwingTasks(): String {
  const queue: TaskQueue<Int with ParseError> = new TaskQueue()
  queue.push(() => 1)
  queue.push(() => {
    const stop = true
    if (stop) { throw new ParseError("task-2") }
    return 2
  })
  queue.push(() => 3)
  return try {
    queue.runAll().join(",")
  } catch ((e: ParseError)) {
    "caught:" + e.message
  }
}
Console.info(throwingTasks())

function policyTasks(): String {
  const queue: TaskQueue<String with Policy> = new TaskQueue()
  queue.push(() => {
    @Inject const policy: Policy
    return policy.allow("first") ? "first-ok" : "first-no"
  })
  queue.push(() => {
    @Inject const policy: Policy
    return policy.allow("second") ? "second-ok" : "second-no"
  })
  return try {
    queue.runAll().join(",")
  } catch (Policy.allow(action), ctx) {
    ctx.resume(action == "second")
  }
}
Console.info(policyTasks())

function loggerTasks(): String {
  @Provide const logger: Logger = new Logger()
  const queue: TaskQueue<String with Logger> = new TaskQueue()
  queue.push(() => {
    @Inject const l: Logger
    l.log("first task")
    return "a"
  })
  queue.push(() => {
    @Inject const l: Logger
    l.log("second task")
    return "b"
  })
  return queue.runAll().join(",")
}
Console.info(loggerTasks())

function multiTasks(): String {
  @Provide const logger: Logger = new Logger()
  const queue: TaskQueue<String with Policy, ParseError, Logger> = new TaskQueue()
  queue.push(() => {
    @Inject const policy: Policy
    @Inject const l: Logger
    l.log("multi task")
    if (!policy.allow("multi")) { throw new ParseError("multi-denied") }
    return "ok"
  })
  return try {
    queue.runAll().join(",")
  } catch ((e: ParseError)) {
    "caught:" + e.message
  } catch (Policy.allow(action), ctx) {
    ctx.resume(action == "multi")
  }
}
Console.info(multiTasks())
"##,
        "escaping-effect-rows-task-queue",
    );
    assert_eq!(
        stdout,
        "pure:1,2,3\ncaught:task-2\nfirst-no,second-ok\nfirst task\nsecond task\na,b\nmulti task\nok\n"
    );
}
