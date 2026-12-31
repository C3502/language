//! End-to-end integration tests for the Core IR lowering pass and the unified
//! evaluator.
//!
//! Each test analyzes real TSP source, lowers it once into `CoreProgram`, and
//! then either inspects the desugared structure or executes the lowered IR.

use std::fs;
use std::process::Command;

use tsp_ir::{format_program, lower_program, CoreProgram};
use tsp_macro::{eval_named, EvalCapabilities, EvalError, Evaluator, MacroHost, RuntimeValue};
use tsp_sema::{ArchitectureTarget, CompilationTarget, PlatformTarget, SemanticModel};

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

#[test]
fn inherited_method_overload_calls_lower_and_dispatch_by_argument_type() {
    let program = lower_ok(
        r#"
class Base {
  foo(x: Int): String { return "int:" + x.toString(); }
  foo(x: String): String { return "str:" + x; }
}

class Sub extends Base {
  foo(x: Int): String { return "sub:" + x.toString(); }
}
function run(): String {
  return Sub().foo(1) + "|" + Sub().foo("ok");
}
"#,
    );
    expect_string(&program, "run", vec![], "sub:1|str:ok");
}

#[test]
fn construct_signature_variables_allocate_for_both_call_spellings() {
    let program = lower_ok(
        r#"
class C {
  value: Int = 0;
  constructor(value: Int) { this.value = value + 10; }
}
interface Ctor { new (value: Int): C }
function from_parameter(ctor: Ctor, value: Int): Int {
  return ctor(value).value;
}
function run(): String {
  const alias: Ctor = C;
  const ordinary = alias(1).value;
  const explicit = new alias(2).value;
  return ordinary.toString() + "," + explicit.toString() + "," +
    from_parameter(C, 3).toString();
}
"#,
    );
    expect_string(&program, "run", vec![], "11,12,13");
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
fn failed_module_initialization_returns_the_same_trap_on_repeated_access() {
    let program = lower_ok(
        r#"
const bad: Int = 1 / 0;
"#,
    );
    let mut evaluator = Evaluator::new(&program);
    for _ in 0..2 {
        match evaluator.run_module_init(program.entry) {
            Err(EvalError::Trap(message)) => assert_eq!(message, "division by zero"),
            other => panic!("expected division-by-zero Trap, got {other:?}"),
        }
    }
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

#[test]
fn numeric_instance_methods_cover_conversions_arithmetic_and_traps() {
    let program = lower_ok(
        r#"
function integerMethods(): String {
  const value: Int = 255;
  const other: Int = 10;
  return value.toString(16) + "|" +
    value.toFloat().toString() + "|" +
    value.add(other).toString() + "|" +
    value.subtract(other).toString() + "|" +
    value.multiply(other).toString() + "|" +
    value.divide(other).toString() + "|" +
    value.remainder(other).toString();
}

function floatMethods(): String {
  const value: Float = 7.5;
  const other: Float = 2.0;
  return value.toString() + "|" +
    value.add(other).toString() + "|" +
    value.subtract(other).toString() + "|" +
    value.multiply(other).toString() + "|" +
    value.divide(other).toString() + "|" +
    value.remainder(other).toString();
}

function invalidIntRadix(): String {
  const value: Int = 1;
  return value.toString(1);
}

function invalidFloatRadix(): String {
  const value: Float = 1.5;
  return value.toString(37);
}

function integerDivideByZero(): Int {
  const value: Int = 1;
  return value.divide(0);
}

function integerOverflow(): Int {
  const value: Int = 9223372036854775807;
  return value.add(1);
}
"#,
    );

    expect_string(
        &program,
        "integerMethods",
        vec![],
        "ff|255|265|245|2550|25|5",
    );
    expect_string(&program, "floatMethods", vec![], "7.5|9.5|5.5|15|3.75|1.5");
    assert!(expect_trap(&program, "invalidIntRadix", vec![]).contains("radix"));
    assert!(expect_trap(&program, "invalidFloatRadix", vec![]).contains("radix"));
    assert!(expect_trap(&program, "integerDivideByZero", vec![]).contains("division"));
    assert!(expect_trap(&program, "integerOverflow", vec![]).contains("overflow"));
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
  greeting(): String { return "hello"; }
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
  addOne(value: Int): Int { return value + 1; }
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

// ----------------------------------------------------------------------
// 10. Core IR macros, quote lowering, and std/ast macro host
// ----------------------------------------------------------------------

fn macro_target(platform: PlatformTarget, architecture: ArchitectureTarget) -> CompilationTarget {
    let mut target = CompilationTarget::host();
    target.platform = platform;
    target.architecture = architecture;
    target
}

#[test]
fn quote_lowering_produces_quote_fragments_and_handles_spread() {
    let program = lower_ok(
        r#"
import type { QuoteExpression } from "std/ast";

function fragment(name: String): QuoteExpression {
  return quote { function ${name}(): Int };
}

function body(value: Int): QuoteExpression {
  return quote { return ${value} };
}

function nested(name: String, value: Int): QuoteExpression {
  return quote { function ${name}(): Int { return ${value} } };
}

function spread(items: String[]): QuoteExpression {
  return quote { ${...items} };
}
"#,
    );

    let fragment = eval_compile_time(&program, "fragment", vec![string("foo")]);
    assert!(fragment.get_field("text").is_none());
    let text = fragment.ast_node().unwrap().render();
    assert_eq!(text.trim(), "function foo(): Int");

    let body = eval_compile_time(&program, "body", vec![int(1)]);
    let body_text = body.ast_node().unwrap().render();
    assert!(body_text.contains("return"), "{body_text}");
    assert!(body_text.contains('1'), "{body_text}");

    let nested = eval_compile_time(&program, "nested", vec![string("foo"), int(1)]);
    assert!(nested.ast_node().unwrap().render().contains("foo"));

    let spread = eval_compile_time(
        &program,
        "spread",
        vec![RuntimeValue::array(vec![
            string("const a = 1;"),
            string("const b = 2;"),
        ])],
    );
    assert_eq!(
        spread.ast_node().unwrap().render().trim(),
        "const a = 1;\nconst b = 2;"
    );
}

#[test]
fn identifier_diagnostic_and_macro_context_report_produce_real_diagnostics() {
    let program = lower_ok(
        r#"
import { Diagnostic, DiagnosticSeverity, Identifier, useMacroContext } from "std/ast";

macro check(): String {
  const identifier = Identifier.create("foo").setName("bar");
  const diagnostic = Diagnostic.create("initial", DiagnosticSeverity.Warning, "W001")
    .setMessage("updated");
  useMacroContext().report(diagnostic);
  useMacroContext().report(Diagnostic.create("plain", DiagnosticSeverity.Info));
  return identifier.toString();
}

macro identCheck(): String {
  const identifier = Identifier.create("foo").setName("baz");
  return identifier.getName();
}
"#,
    );

    let call_span = tsp_diagnostics::Span::new(tsp_diagnostics::SourceId(3), 10, 20);
    let target = MacroHost::new(
        macro_target(PlatformTarget::MacOS, ArchitectureTarget::ARM64),
        call_span,
    );
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::compile_time());
    evaluator.set_macro_host(Some(target));
    assert_eq!(
        evaluator
            .call_function_by_name("macro_check", vec![])
            .expect("check should evaluate"),
        string("bar")
    );

    let diagnostics = evaluator.take_macro_diagnostics();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].severity, tsp_diagnostics::Severity::Warning);
    assert_eq!(diagnostics[0].message, "updated");
    assert_eq!(diagnostics[0].code.as_deref(), Some("W001"));
    assert_eq!(diagnostics[0].labels[0].span, call_span);
    assert_eq!(diagnostics[1].severity, tsp_diagnostics::Severity::Info);
    assert_eq!(diagnostics[1].message, "plain");
    assert_eq!(diagnostics[1].code, None);
    assert_eq!(diagnostics[1].labels[0].span, call_span);
    assert!(evaluator.take_macro_diagnostics().is_empty());

    assert_eq!(
        evaluator
            .call_function_by_name("macro_identCheck", vec![])
            .expect("macro body should evaluate"),
        string("baz")
    );
}

#[test]
fn macro_context_exposes_target_enums_and_constants() {
    let program = lower_ok(
        r#"
import { DiagnosticSeverity, useMacroContext } from "std/ast";
import { PlatformTarget, ArchitectureTarget } from "std";

macro platform(): PlatformTarget {
  return useMacroContext().getPlatformTarget();
}

macro architecture(): ArchitectureTarget {
  return useMacroContext().getArchitectureTarget();
}

function macosConstant(): PlatformTarget {
  return PlatformTarget.MacOS;
}

function warningConstant(): DiagnosticSeverity {
  return DiagnosticSeverity.Warning;
}

macro macroConstant(): PlatformTarget {
  return PlatformTarget.MacOS;
}
"#,
    );

    let call_span = tsp_diagnostics::Span::new(tsp_diagnostics::SourceId(0), 4, 12);
    let target = MacroHost::new(
        macro_target(PlatformTarget::Linux, ArchitectureTarget::RISCV64),
        call_span,
    );
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::compile_time());
    assert!(evaluator.macro_host().is_none());
    match evaluator.call_function_by_name("macro_platform", vec![]) {
        Err(EvalError::Trap(message)) => assert_eq!(
            message,
            "useMacroContext() is only available during macro expansion"
        ),
        other => panic!("expected trap without macro host, got {other:?}"),
    }

    evaluator.set_macro_host(Some(target));
    assert_eq!(
        evaluator
            .call_function_by_name("macro_platform", vec![])
            .expect("platform should evaluate"),
        int(2)
    );
    assert_eq!(
        evaluator
            .call_function_by_name("macro_architecture", vec![])
            .expect("architecture should evaluate"),
        int(4)
    );
    assert_eq!(
        evaluator
            .call_function_by_name("macosConstant", vec![])
            .expect("PlatformTarget.MacOS should evaluate"),
        int(1)
    );
    assert_eq!(
        evaluator
            .call_function_by_name("warningConstant", vec![])
            .expect("DiagnosticSeverity.Warning should evaluate"),
        int(2)
    );
    assert_eq!(
        evaluator
            .call_function_by_name("macro_macroConstant", vec![])
            .expect("macro bodies should resolve enum constants"),
        int(1)
    );

    let host = evaluator
        .macro_host()
        .expect("macro host should be installed");
    assert_eq!(host.platform_target(), 2);
    assert_eq!(host.platform_target_name(), "linux");
    assert_eq!(host.architecture_target(), 4);
    assert_eq!(host.architecture_target_name(), "riscv64");
}

// ----------------------------------------------------------------------
// 13. `using` / `await using` lowering shapes (P0-3)
// ----------------------------------------------------------------------

const RESOURCE_PRELUDE: &str = r#"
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
"#;

#[test]
fn using_disposes_when_it_is_the_last_statement_of_a_block() {
    let program = lower_ok(&format!(
        "{RESOURCE_PRELUDE}\n{}",
        r#"
function lastStatement(): void {
  using only = new Resource("a");
}

function nestedLast(): void {
  using first = new Resource("b");
  using second = new Resource("c");
}

function runLast(): String {
  lastStatement();
  return log;
}

function runNested(): String {
  nestedLast();
  return log;
}
"#
    ));

    expect_string(&program, "runLast", vec![], "a");
    expect_string(&program, "runNested", vec![], "cb");
}

#[test]
fn for_using_initializer_disposes_after_the_loop_exits() {
    let program = lower_ok(&format!(
        "{RESOURCE_PRELUDE}\n{}",
        r#"
function loopInit(): String {
  for (using init = new Resource("i"); false; ) {
  }
  return log;
}

function loopInitBreak(): String {
  for (using init = new Resource("j"); true; ) {
    break;
  }
  return log;
}
"#
    ));

    expect_string(&program, "loopInit", vec![], "i");
    expect_string(&program, "loopInitBreak", vec![], "j");
}

#[test]
fn for_of_using_binding_disposes_every_iteration_and_on_break() {
    let program = lower_ok(&format!(
        "{RESOURCE_PRELUDE}\n{}",
        r#"
function eachIteration(): String {
  const items = [new Resource("1"), new Resource("2")];
  for (using item of items) {
    log = log + ".";
  }
  return log;
}

function breakIteration(): String {
  const items = [new Resource("x"), new Resource("y")];
  for (using item of items) {
    log = log + "!";
    break;
  }
  return log;
}
"#
    ));

    expect_string(&program, "eachIteration", vec![], ".1.2");
    expect_string(&program, "breakIteration", vec![], "!x");
}

#[test]
fn await_using_loop_bindings_await_disposal_and_early_iterator_exit() {
    let program = lower_ok(&format!(
        "{RESOURCE_PRELUDE}\n{}",
        r#"
import { Promise } from "std/async";
import type { Iterable, Iterator } from "std/collections";
import { IteratorResult } from "std/collections";

class Cursor implements Iterator<Int, undefined> {
  index: Int = 0;

  dispose(): void {
    log = log + "d";
  }

  next(): IteratorResult<Int, undefined> {
    if (this.index < 2) {
      this.index = this.index + 1;
      return IteratorResult.Yield(this.index);
    }
    return IteratorResult.Done(undefined);
  }
}

class Source implements Iterable<Int, undefined> {
  iterator(): Cursor {
    return new Cursor();
  }
}

class AsyncResource {
  name: String;

  constructor(name: String) {
    this.name = name;
  }

  async dispose(): Promise<void> {
    log = log + this.name;
  }
}

async function earlyIteratorExit(): Promise<Int> {
  const source = new Source();
  for await (const item of source) {
    if (item == 1) {
      break;
    }
  }
  return 1;
}

async function earlyIteratorDisposeLog(): Promise<String> {
  const source = new Source();
  for await (const item of source) {
    if (item == 1) {
      break;
    }
  }
  return log;
}

async function awaitUsingIteration(): Promise<String> {
  const items = [new AsyncResource("p"), new AsyncResource("q")];
  for (await using item of items) {
    log = log + ".";
  }
  return log;
}

async function forAwaitUsingIteration(): Promise<String> {
  const items = [new AsyncResource("m")];
  for await (await using item of items) {
    log = log + "-";
  }
  return log;
}

async function forAwaitUsingSyncResource(): Promise<String> {
  const items = [new Resource("s")];
  for await (using item of items) {
    log = log + ":";
  }
  return log;
}
"#
    ));

    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::macro_runtime());
    assert_eq!(
        evaluator
            .call_function_by_name("earlyIteratorExit", vec![])
            .expect("for await early exit"),
        RuntimeValue::PromiseResolved(Box::new(int(1)))
    );
    assert_eq!(
        evaluator.get_global("log").expect("log global"),
        string("d"),
        "for await...of must await cursor disposal on early exit"
    );
    assert_eq!(
        evaluator
            .call_function_by_name("earlyIteratorDisposeLog", vec![])
            .expect("second early exit"),
        RuntimeValue::PromiseResolved(Box::new(string("dd")))
    );
    assert_eq!(
        evaluator
            .call_function_by_name("awaitUsingIteration", vec![])
            .expect("await using iteration"),
        RuntimeValue::PromiseResolved(Box::new(string("dd.p.q")))
    );
    assert_eq!(
        evaluator
            .call_function_by_name("forAwaitUsingIteration", vec![])
            .expect("for await + await using"),
        RuntimeValue::PromiseResolved(Box::new(string("dd.p.q-m")))
    );
    assert_eq!(
        evaluator
            .call_function_by_name("forAwaitUsingSyncResource", vec![])
            .expect("for await + using"),
        RuntimeValue::PromiseResolved(Box::new(string("dd.p.q-m:s")))
    );
}

// ----------------------------------------------------------------------
// 14. Dynamic `import()` and `typeof import(...)` lowering (P0-2)
// ----------------------------------------------------------------------

#[test]
fn dynamic_import_reports_an_explicit_core_ir_diagnostic() {
    let fs = tsp_sema::MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
const loaded = import("./lib");
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
export const value: Int = 7;
"#,
        );
    let model = tsp_sema::SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(
        !model.has_errors(),
        "semantic analysis should resolve dynamic import: {:?}",
        model.diagnostics()
    );
    let program = lower_program(&model);
    let diagnostic = program
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E5004"))
        .unwrap_or_else(|| {
            panic!(
                "expected an explicit E5004 diagnostic, got {:?}",
                program.diagnostics
            )
        });
    assert!(
        diagnostic.message.contains("dynamic `import(\"./lib\")`"),
        "unexpected diagnostic message: {}",
        diagnostic.message
    );
    assert!(
        diagnostic.labels.iter().any(|label| {
            label
                .message
                .as_deref()
                .is_some_and(|message| message.contains("unsupported dynamic import"))
        }),
        "expected the unsupported-dynamic-import label, got {:?}",
        diagnostic.labels
    );
}

#[test]
fn dynamic_import_of_a_missing_module_reports_unresolved_module() {
    let model = tsp_sema::SemanticModel::analyze_file(
        "main.tsp",
        r#"
const loaded = import("./missing");
"#,
    );
    assert!(model.has_errors());
    let program = lower_program(&model);
    let diagnostic = program
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E5004"))
        .unwrap_or_else(|| {
            panic!(
                "expected E5004 for unresolved dynamic import, got {:?}",
                program.diagnostics
            )
        });
    assert!(
        diagnostic
            .message
            .contains("cannot resolve module `./missing`"),
        "unexpected diagnostic message: {}",
        diagnostic.message
    );
}

#[test]
fn typeof_import_lowers_without_core_ir_diagnostics() {
    let fs = tsp_sema::MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
type Lib = typeof import("./lib");

function read(lib: Lib): Int {
  return lib.value;
}
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
export const value: Int = 7;
"#,
        );
    let model = tsp_sema::SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(
        !model.has_errors(),
        "semantic analysis should resolve `typeof import`: {:?}",
        model.diagnostics()
    );
    let program = lower_program(&model);
    assert!(
        program
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != tsp_diagnostics::Severity::Error),
        "unexpected lowering diagnostics: {:?}",
        program.diagnostics
    );
}

// ----------------------------------------------------------------------
// 15. Tail-expression semicolon semantics in IR (P1-1)
// ----------------------------------------------------------------------

#[test]
fn arrow_block_tail_value_respects_explicit_semicolon() {
    let source = r#"
interface IntThunk {
  (): Int;
}

interface VoidThunk {
  (): void;
}

function arrowTail(): Int {
  const thunk: IntThunk = (): Int => { 1 };
  return thunk();
}

function arrowDiscard(): Int {
  const thunk: VoidThunk = (): void => { 1; };
  if (thunk() == undefined) {
    return 1;
  }
  return 0;
}

function trailingTail(): Int {
  const evaluate = (thunk: IntThunk): Int => thunk();
  return evaluate { 7 };
}
"#;
    let program = lower_ok(source);
    expect_int(&program, "arrowTail", vec![], 1);
    expect_int(&program, "arrowDiscard", vec![], 1);
    expect_int(&program, "trailingTail", vec![], 7);
}

#[test]
fn unicode_terminators_do_not_change_ir_tail_classification() {
    let source = "interface IntThunk {\n  (): Int;\n}\n\
         interface VoidThunk {\n  (): void;\n}\n\
         function unicodeTail(): Int {\n  const thunk: IntThunk = (): Int => {\u{2028}\u{00A0}1\u{00A0}\u{2029}};\n  return thunk();\n}\n\
         function unicodeDiscard(): Int {\n  const thunk: VoidThunk = (): void => {\u{2028}\u{00A0}1;\u{00A0}\u{2029}};\n  if (thunk() == undefined) {\n    return 1;\n  }\n  return 0;\n}\n\
         function nbspTail(): Int {\n  const thunk: IntThunk = (): Int => {\u{00A0}5};\n  return thunk();\n}\n";
    let program = lower_ok(source);
    expect_int(&program, "unicodeTail", vec![], 1);
    expect_int(&program, "unicodeDiscard", vec![], 1);
    expect_int(&program, "nbspTail", vec![], 5);
}

// ----------------------------------------------------------------------
// 16. Malformed numeric literals in IR lowering (E5006)
// ----------------------------------------------------------------------

#[test]
fn malformed_numeric_literals_emit_e5006_instead_of_silently_becoming_zero() {
    let model = tsp_sema::SemanticModel::analyze_file(
        "main.tsp",
        r#"
function pick(value: Int): Int {
  const badInt = 0x1g;
  const badFloat = 1.2e;
  return match (value) {
    0x2h => 1,
    1 => 2,
    _ => 0
  };
}
"#,
    );
    let program = lower_program(&model);
    let malformed: Vec<_> = program
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E5006"))
        .collect();
    assert!(
        malformed.len() >= 3,
        "expected E5006 for each malformed int, float and pattern literal, got {:?}",
        program.diagnostics
    );
    assert!(
        malformed
            .iter()
            .any(|diagnostic| diagnostic.message.contains("`0x1g`")),
        "expected the malformed integer literal text in a diagnostic, got {:?}",
        malformed
    );
    assert!(
        malformed
            .iter()
            .any(|diagnostic| diagnostic.message.contains("`1.2e`")),
        "expected the malformed float literal text in a diagnostic, got {:?}",
        malformed
    );
}
