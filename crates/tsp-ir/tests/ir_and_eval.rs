//! End-to-end integration tests for the Core IR lowering pass and the unified
//! evaluator.
//!
//! Each test analyzes real TSP source, lowers it once into `CoreProgram`, and
//! then either inspects the desugared structure or executes the lowered IR.

use std::fs;
use std::process::Command;

use tsp_ir::{
    eval_named, format_program, lower_program, CoreProgram, EvalCapabilities, EvalError, Evaluator,
    RuntimeValue,
};
use tsp_sema::SemanticModel;

fn model_of(source: &str) -> SemanticModel {
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "unexpected semantic errors: {:?}",
        model.diagnostics()
    );
    model
}

fn lower_ok(source: &str) -> CoreProgram {
    let model = model_of(source);
    let program = lower_program(&model);
    assert!(program
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity != tsp_diagnostics::Severity::Error));
    program
}

fn eval_compile_time(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>) -> RuntimeValue {
    eval_named(program, name, args, EvalCapabilities::compile_time())
        .unwrap_or_else(|error| panic!("evaluation of `{name}` failed: {error}"))
}

fn int(value: i64) -> RuntimeValue {
    RuntimeValue::Int(value)
}

fn string(value: &str) -> RuntimeValue {
    RuntimeValue::String(value.to_string())
}

fn expect_int(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>, expected: i64) {
    let actual = eval_compile_time(program, name, args);
    assert_eq!(
        actual,
        int(expected),
        "function `{name}` returned {actual:?}"
    );
}

fn expect_string(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>, expected: &str) {
    let actual = eval_compile_time(program, name, args);
    assert_eq!(
        actual,
        string(expected),
        "function `{name}` returned {actual:?}"
    );
}

fn expect_trap(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>) -> String {
    match eval_named(program, name, args, EvalCapabilities::compile_time()) {
        Err(EvalError::Trap(message)) => message,
        other => panic!("expected Trap from `{name}`, got {other:?}"),
    }
}

// ----------------------------------------------------------------------
// 1. Overloads
// ----------------------------------------------------------------------

#[test]
fn overloaded_functions_get_distinct_handles_mangled_names_and_bodies() {
    let program = lower_ok(
        r#"
function format(value: Int): String {
  return "int:" + value.toString();
}
function format(value: String): String {
  return "str:" + value;
}
function run(): String {
  return format(7) + "|" + format("x");
}
"#,
    );

    let overloads: Vec<_> = program
        .functions
        .iter()
        .filter(|function| function.name == "format")
        .collect();
    assert_eq!(overloads.len(), 2);
    assert_ne!(overloads[0].id, overloads[1].id);
    let mut mangled: Vec<_> = overloads
        .iter()
        .map(|function| function.mangled_name.as_str())
        .collect();
    mangled.sort_unstable();
    assert_eq!(mangled, vec!["format$0", "format$1"]);

    expect_string(&program, "format$0", vec![int(7)], "int:7");
    expect_string(&program, "format$1", vec![string("x")], "str:x");
    expect_string(&program, "run", vec![], "int:7|str:x");
}

// ----------------------------------------------------------------------
// 2. Operator protocols
// ----------------------------------------------------------------------

#[test]
fn addition_protocol_lowers_to_method_call_and_executes() {
    let program = lower_ok(
        r#"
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

function sum(): Int {
  const a = Vec2(1, 2);
  const b = Vec2(3, 4);
  const c = a + b;
  return c.x * 10 + c.y;
}
"#,
    );

    let dump = format_program(&program);
    assert!(
        dump.contains("method add"),
        "operator protocol was not lowered to CallMethod(add):\n{dump}"
    );
    expect_int(&program, "sum", vec![], 46);
}

// ----------------------------------------------------------------------
// 3. Integer and float arithmetic
// ----------------------------------------------------------------------

#[test]
fn integer_division_truncates_and_overflow_or_zero_division_traps() {
    let program = lower_ok(
        r#"
function half(): Int { return 7 / 2; }
function negativeHalf(): Int { return -7 / 2; }
function remainder(): Int { return 7 % 2; }
function overflow(): Int { return 9223372036854775807 + 1; }
function dividedByZero(): Int { return 1 / 0; }
function minDivMinusOne(): Int {
  const minimum = -9223372036854775807 - 1;
  return minimum / -1;
}
"#,
    );

    expect_int(&program, "half", vec![], 3);
    expect_int(&program, "negativeHalf", vec![], -3);
    expect_int(&program, "remainder", vec![], 1);
    assert!(expect_trap(&program, "overflow", vec![]).contains("overflow"));
    assert!(expect_trap(&program, "dividedByZero", vec![]).contains("division"));
    assert!(expect_trap(&program, "minDivMinusOne", vec![]).contains("overflow"));
}

#[test]
fn float_arithmetic_uses_ieee_754_values() {
    let program = lower_ok(
        r#"
function sum(): Float { return 1.5 + 2.25; }
function quotient(): Float { return 1.0 / 4.0; }
function product(): Float { return 2.5 * 4.0; }
function nanValue(): Float { return 0.0 / 0.0; }
function infinityValue(): Float { return 1.0 / 0.0; }
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "sum", vec![]),
        RuntimeValue::Float(3.75)
    );
    assert_eq!(
        eval_compile_time(&program, "quotient", vec![]),
        RuntimeValue::Float(0.25)
    );
    assert_eq!(
        eval_compile_time(&program, "product", vec![]),
        RuntimeValue::Float(10.0)
    );
    match eval_compile_time(&program, "nanValue", vec![]) {
        RuntimeValue::Float(value) => assert!(value.is_nan()),
        other => panic!("expected NaN float, got {other:?}"),
    }
    assert_eq!(
        eval_compile_time(&program, "infinityValue", vec![]),
        RuntimeValue::Float(f64::INFINITY)
    );
}

// ----------------------------------------------------------------------
// 4. Match desugaring
// ----------------------------------------------------------------------

#[test]
fn match_desugars_tagged_enums_unions_or_patterns_guards_and_tail_delivery() {
    let program = lower_ok(
        r#"
enum Option { Some(Int), None() }

function unwrap(option: Option): Int {
  return match (option) {
    Option.Some(value) => value + 1,
    Option.None() => -1
  };
}

function kind(value: Int | String | null): String {
  return match (value) {
    (n: Int) => "int:" + n.toString(),
    (s: String) => "string:" + s,
    null => "null"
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

function delivered(value: Int): Int {
  return match (value) {
    1 => {
      const doubled = value * 2;
      doubled + 1
    },
    _ => {
      yield 77;
    }
  };
}
"#,
    );

    expect_int(
        &program,
        "unwrap",
        vec![RuntimeValue::Enum {
            enum_id: tsp_ir::EnumId(0),
            variant: 0,
            payload: vec![int(41)],
        }],
        42,
    );
    expect_int(
        &program,
        "unwrap",
        vec![RuntimeValue::Enum {
            enum_id: tsp_ir::EnumId(0),
            variant: 1,
            payload: vec![],
        }],
        -1,
    );
    expect_string(&program, "kind", vec![int(-4)], "int:-4");
    expect_string(&program, "kind", vec![string("hi")], "string:hi");
    expect_string(&program, "kind", vec![RuntimeValue::Null], "null");
    expect_int(&program, "small", vec![int(1)], 10);
    expect_int(&program, "small", vec![int(2)], 10);
    expect_int(&program, "small", vec![int(3)], 20);
    expect_int(&program, "guarded", vec![int(11)], 12);
    expect_int(&program, "guarded", vec![int(5)], 0);
    expect_int(&program, "delivered", vec![int(1)], 3);
    expect_int(&program, "delivered", vec![int(5)], 77);
}

#[test]
fn match_constructs_tagged_enums_inside_lowered_expressions() {
    let program = lower_ok(
        r#"
enum Option { Some(Int), None() }

function roundTrip(option: Option): Int {
  return 1 + match (option) {
    Option.Some(inner) => inner,
    Option.None() => 0
  };
}
"#,
    );
    expect_int(
        &program,
        "roundTrip",
        vec![RuntimeValue::Enum {
            enum_id: tsp_ir::EnumId(0),
            variant: 0,
            payload: vec![int(41)],
        }],
        42,
    );
    let dump = format_program(&program);
    assert!(dump.contains("enum_tag"), "{dump}");
    assert!(dump.contains("enum_field"), "{dump}");
}

// ----------------------------------------------------------------------
// 5. `using` disposal
// ----------------------------------------------------------------------

#[test]
fn using_disposal_runs_in_lifo_order_including_early_return() {
    let program = lower_ok(
        r#"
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

function earlyExit(): String {
  using first = new Resource("x");
  using second = new Resource("y");
  return "early";
}
"#,
    );

    expect_string(&program, "scoped", vec![], "done");
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::compile_time());
    assert_eq!(
        evaluator.call_function_by_name("scoped", vec![]).unwrap(),
        string("done")
    );
    assert_eq!(evaluator.get_global("log").unwrap(), string("ba"));
    assert_eq!(
        evaluator
            .call_function_by_name("earlyExit", vec![])
            .unwrap(),
        string("early")
    );
    assert_eq!(evaluator.get_global("log").unwrap(), string("bayx"));
}

// ----------------------------------------------------------------------
// 6. Trailing closures and captures
// ----------------------------------------------------------------------

#[test]
fn trailing_closure_captures_outer_binding() {
    let program = lower_ok(
        r#"
interface Thunk {
  (): Int;
}

function apply(value: Int, thunk: Thunk): Int {
  return value + thunk();
}

function run(): Int {
  const x = 5;
  return apply(10) { x + 1 };
}

function arrowCapture(): Int {
  const x = 7;
  const thunk: Thunk = () => x + 1;
  return thunk();
}
"#,
    );

    expect_int(&program, "run", vec![], 16);
    expect_int(&program, "arrowCapture", vec![], 8);
    let dump = format_program(&program);
    assert!(dump.contains("closure fn#"), "{dump}");
    assert!(dump.contains("captures="), "{dump}");
}

// ----------------------------------------------------------------------
// 7. Interface default methods
// ----------------------------------------------------------------------

#[test]
fn interface_default_method_is_materialized_and_called() {
    let program = lower_ok(
        r#"
interface Greeter {
  default greeting(): String { return "hello"; }
  name(): String;
}

class Person implements Greeter {
  name(): String { return "Ada"; }
}

function greet(): String {
  const person = Person();
  return person.greeting() + " " + person.name();
}
"#,
    );

    let class = program
        .classes
        .iter()
        .find(|class| class.name == "Person")
        .expect("Person class");
    assert!(
        class
            .default_methods
            .iter()
            .any(|method| method.name == "greeting"),
        "default method was not materialized on Person"
    );
    expect_string(&program, "greet", vec![], "hello Ada");
}

// ----------------------------------------------------------------------
// 8. Capability isolation and step budgets
// ----------------------------------------------------------------------

#[test]
fn capabilities_gate_loops_and_mutation_and_step_budget_stops_infinite_loops() {
    let program = lower_ok(
        r#"
function pure(): Int {
  return 1 + 2;
}

function sum(n: Int): Int {
  let total = 0;
  for (let i = 0; i < n; i++) {
    total += i;
  }
  return total;
}

function spin(): Int {
  while (true) {
  }
  return 0;
}
"#,
    );

    let denied = eval_named(
        &program,
        "sum",
        vec![int(10)],
        EvalCapabilities::constant_only(),
    );
    assert!(
        matches!(denied, Err(EvalError::CapabilityDenied(_))),
        "expected CapabilityDenied, got {denied:?}"
    );
    assert_eq!(
        eval_named(&program, "pure", vec![], EvalCapabilities::constant_only()).unwrap(),
        int(3)
    );
    expect_int(&program, "sum", vec![int(10)], 45);

    let limited = EvalCapabilities::compile_time().with_max_steps(500);
    let spun = eval_named(&program, "spin", vec![], limited);
    assert!(
        matches!(spun, Err(EvalError::StepLimitExceeded)),
        "expected StepLimitExceeded, got {spun:?}"
    );
}

// ----------------------------------------------------------------------
// 9. Printer and CLI
// ----------------------------------------------------------------------

#[test]
fn format_program_renders_readable_structure() {
    let program = lower_ok(
        r#"
interface Adder {
  default addOne(value: Int): Int { return value + 1; }
}

class Counter implements Adder {
  value: Int = 0;
  constructor(value: Int) { this.value = value; }
  bump(): Int {
    this.value = this.value + 1;
    return this.value;
  }
}

enum Mode { Fast, Slow }

function format(value: Int): String { return value.toString(); }
function format(value: String): String { return value; }

function main(): Int {
  const counter = Counter(4);
  let total = 0;
  for (let i = 0; i < 3; i++) {
    total += counter.addOne(i);
  }
  return total;
}
"#,
    );

    let dump = format_program(&program);
    assert!(dump.contains("CoreProgram entry=module#"), "{dump}");
    assert!(dump.contains("module #"), "{dump}");
    assert!(dump.contains("default addOne"), "{dump}");
    assert!(dump.contains("function fn#"), "{dump}");
    assert!(dump.contains("format$0"), "{dump}");
    assert!(dump.contains("format$1"), "{dump}");
    assert!(dump.contains("loop loop#"), "{dump}");
    assert!(dump.contains("int_add"), "{dump}");
    assert!(dump.contains("block {"), "{dump}");
    assert!(dump.contains("enum #0 Mode"), "{dump}");
    expect_int(&program, "main", vec![], 6);
}

#[test]
fn tsp_cli_ir_prints_core_ir_for_a_valid_file() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let temp = std::env::temp_dir().join(format!("tsp-ir-cli-{}.tsp", std::process::id()));
    fs::write(
        &temp,
        r#"
function divide(a: Int, b: Int): Int {
  return a / b;
}
"#,
    )
    .unwrap();

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(["run", "-q", "-p", "tsp-cli", "--", "ir"])
        .arg(&temp)
        .output()
        .expect("failed to execute cargo run for tsp-cli");
    let _ = fs::remove_file(&temp);

    assert!(
        output.status.success(),
        "tsp ir failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("CoreProgram entry=module#"), "{stdout}");
    assert!(stdout.contains("function fn#0 divide"), "{stdout}");
    assert!(stdout.contains("int_div"), "{stdout}");
}
