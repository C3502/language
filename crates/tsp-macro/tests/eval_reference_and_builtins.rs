//! Focused evaluator tests for reference semantics, builtin stubs, and
//! promise rejection flow.

use tsp_diagnostics::{SourceId, Span};
use tsp_ir::{lower_program, CoreConst, CoreExpr, CoreExprKind, CoreProgram};
use tsp_macro::{eval_named, EvalCapabilities, EvalError, Evaluator, RuntimeValue};
use tsp_sema::ty::TypeId;
use tsp_sema::SemanticModel;

fn lower_ok(source: &str) -> CoreProgram {
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "unexpected semantic errors: {:?}",
        model.diagnostics()
    );
    let program = lower_program(&model);
    assert!(program
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity != tsp_diagnostics::Severity::Error));
    program
}

fn eval_compile_time(program: &CoreProgram, name: &str) -> RuntimeValue {
    eval_named(program, name, vec![], EvalCapabilities::compile_time())
        .unwrap_or_else(|error| panic!("evaluation of `{name}` failed: {error}"))
}

fn eval_runtime(
    program: &CoreProgram,
    name: &str,
    args: Vec<RuntimeValue>,
) -> Result<RuntimeValue, EvalError> {
    eval_named(program, name, args, EvalCapabilities::macro_runtime())
}

fn span() -> Span {
    Span::new(SourceId(0), 0, 0)
}

fn float_const(value: f64) -> CoreExpr {
    CoreExpr {
        kind: CoreExprKind::Const(CoreConst::float(value)),
        ty: TypeId::UNKNOWN,
        span: span(),
    }
}

fn builtin_call(module: &str, name: &str, args: Vec<CoreExpr>) -> CoreExpr {
    CoreExpr {
        kind: CoreExprKind::Call {
            callee: Box::new(CoreExpr {
                kind: CoreExprKind::StdBuiltin {
                    module: module.to_string(),
                    name: name.to_string(),
                },
                ty: TypeId::UNKNOWN,
                span: span(),
            }),
            args,
        },
        ty: TypeId::UNKNOWN,
        span: span(),
    }
}

// ----------------------------------------------------------------------
// Reference semantics
// ----------------------------------------------------------------------

#[test]
fn array_mutating_methods_update_every_alias_in_place() {
    let program = lower_ok(
        r#"
import { Array } from "std/collections"

function pushVisibleThroughAlias(): Int {
  const a: Array<Int> = [1]
  const b = a
  a.push(2)
  return b.length
}

function popVisibleThroughAlias(): Int {
  const a: Array<Int> = [1, 2, 3]
  const b = a
  const removed = a.pop() ?? 0
  return b.length * 10 + removed
}

function allMutatorsVisibleThroughAlias(): Int {
  const a: Array<Int> = [3, 1, 2]
  const b = a
  a.reverse()
  a.sort()
  const first = a.shift() ?? 0
  a.unshift(9)
  a.splice(1, 1)
  return b.length * 100 + b[0] * 10 + first
}

function identityEquality(): Boolean {
  const a: Array<Int> = [1]
  const b = a
  const c: Array<Int> = [1]
  return a === b && a !== c
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "pushVisibleThroughAlias"),
        RuntimeValue::Int(2)
    );
    assert_eq!(
        eval_compile_time(&program, "popVisibleThroughAlias"),
        RuntimeValue::Int(23)
    );
    assert_eq!(
        eval_compile_time(&program, "allMutatorsVisibleThroughAlias"),
        RuntimeValue::Int(291)
    );
    assert_eq!(
        eval_compile_time(&program, "identityEquality"),
        RuntimeValue::Bool(true)
    );
}

// ----------------------------------------------------------------------
// Builtin semantics
// ----------------------------------------------------------------------

#[test]
fn map_and_set_operations_work_in_the_evaluator() {
    let program = lower_ok(
        r#"
import { Map, Set } from "std/collections"

function mapLookupAfterOverwrite(): Int {
  const m = new Map<String, Int>()
  m.set("a", 1)
  m.set("b", 2)
  m.set("a", 3)
  return m.size * 10 + (m.get("a") ?? 0)
}

function mapDeleteAndHas(): Int {
  const m = new Map<String, Int>()
  m.set("a", 1)
  m.set("b", 2)
  const deleted = m.delete("a")
  const present = m.has("a")
  const missing = m.get("a") ?? 7
  return (deleted ? 100 : 0) + (present ? 10 : 0) + missing
}

function setDeduplicatesAndDeletes(): Int {
  const s = new Set<Int>()
  s.add(1)
  s.add(2)
  s.add(1)
  const before = s.size
  const deleted = s.delete(2)
  return before * 100 + (s.has(2) ? 10 : 0) + (deleted ? 1 : 0) + s.size
}

function nanKeysShareAnEntry(): Boolean {
  const m = new Map<Float, Int>()
  const nan = 0.0 / 0.0
  m.set(nan, 5)
  return m.has(0.0 / 0.0) && (m.get(0.0 / 0.0) ?? 0) == 5
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "mapLookupAfterOverwrite"),
        RuntimeValue::Int(23)
    );
    assert_eq!(
        eval_compile_time(&program, "mapDeleteAndHas"),
        RuntimeValue::Int(107)
    );
    assert_eq!(
        eval_compile_time(&program, "setDeduplicatesAndDeletes"),
        RuntimeValue::Int(202)
    );
    assert_eq!(
        eval_compile_time(&program, "nanKeysShareAnEntry"),
        RuntimeValue::Bool(true)
    );
}

#[test]
fn json_stringify_escapes_strings_and_serializes_json_values() {
    let program = lower_ok(
        r#"
import { Json, JsonValue } from "std/encoding"
import { Promise } from "std/async"
import { Error } from "std"

async function escaped(): Promise<String, Error> {
  const value = JsonValue.String("a\"b\\c\nd\te\x01")
  const text: String = await Json.stringify(value)
  return text
}

async function nested(): Promise<String, Error> {
  const value = JsonValue.Array([
    JsonValue.Number(1.5),
    JsonValue.Boolean(true),
    JsonValue.Null()
  ])
  const text: String = await Json.stringify(value)
  return text
}
"#,
    );

    match eval_runtime(&program, "escaped", vec![]).expect("escaped JSON evaluation") {
        RuntimeValue::PromiseResolved(value) => assert_eq!(
            *value,
            RuntimeValue::String(r#""a\"b\\c\nd\te\u0001""#.to_string())
        ),
        other => panic!("expected a fulfilled promise, got {other:?}"),
    }
    match eval_runtime(&program, "nested", vec![]).expect("nested JSON evaluation") {
        RuntimeValue::PromiseResolved(value) => {
            assert_eq!(*value, RuntimeValue::String("[1.5,true,null]".to_string()))
        }
        other => panic!("expected a fulfilled promise, got {other:?}"),
    }
}

#[test]
fn int_conversion_rejects_non_finite_and_out_of_range_floats() {
    let program = lower_ok("function marker(): Int { return 1; }");
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::compile_time());

    let convert = |evaluator: &mut Evaluator<'_>, value: f64| {
        let expr = builtin_call("std", "Int", vec![float_const(value)]);
        evaluator.eval_expr_in_module(program.entry, &expr)
    };

    match convert(&mut evaluator, f64::NAN) {
        Err(EvalError::Trap(message)) => assert!(message.contains("non-finite"), "{message}"),
        other => panic!("expected a trap for NaN, got {other:?}"),
    }
    match convert(&mut evaluator, f64::INFINITY) {
        Err(EvalError::Trap(message)) => assert!(message.contains("non-finite"), "{message}"),
        other => panic!("expected a trap for Infinity, got {other:?}"),
    }
    match convert(&mut evaluator, 1.0e30) {
        Err(EvalError::Trap(message)) => assert!(message.contains("out of Int range"), "{message}"),
        other => panic!("expected a trap for out-of-range floats, got {other:?}"),
    }
    assert_eq!(
        convert(&mut evaluator, -2.9).expect("truncating conversion"),
        RuntimeValue::Int(-2)
    );
}

#[test]
fn date_now_reads_real_epoch_milliseconds_and_requires_time_capability() {
    let program = lower_ok(
        r#"
import { Date } from "std/time"

function now(): Int {
  return Date.timestamp()
}
"#,
    );

    match eval_named(&program, "now", vec![], EvalCapabilities::compile_time()) {
        Err(EvalError::CapabilityDenied(feature)) => assert_eq!(feature, "time"),
        other => panic!("expected the time capability to be denied, got {other:?}"),
    }

    let now = eval_runtime(&program, "now", vec![]).expect("Date.timestamp with time capability");
    match now {
        RuntimeValue::Int(millis) => {
            assert!(
                millis > 1_600_000_000_000,
                "expected epoch millis, got {millis}"
            );
        }
        other => panic!("expected epoch milliseconds, got {other:?}"),
    }
}

// ----------------------------------------------------------------------
// Promise rejection and trap flow
// ----------------------------------------------------------------------

#[test]
fn awaited_typed_rejection_is_caught_with_the_original_reason() {
    let program = lower_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

async function caughtMessage(): Promise<String> {
  const failure = Error("boom")
  try {
    const value: Int = await Promise.reject<Int, Error>(failure)
    return value.toString()
  } catch (e) {
    return e.message
  }
}

async function caughtIdentity(): Promise<Boolean> {
  const failure = Error("boom")
  const pending: Promise<Int, Error> = Promise.reject(failure)
  try {
    const value: Int = await pending
    return false
  } catch (e) {
    return e === failure && e.message === "boom"
  }
}
"#,
    );

    match eval_runtime(&program, "caughtMessage", vec![]).expect("caught rejection") {
        RuntimeValue::PromiseResolved(value) => {
            assert_eq!(*value, RuntimeValue::String("boom".to_string()))
        }
        other => panic!("expected a fulfilled promise, got {other:?}"),
    }
    match eval_runtime(&program, "caughtIdentity", vec![]).expect("caught identity") {
        RuntimeValue::PromiseResolved(value) => assert_eq!(*value, RuntimeValue::Bool(true)),
        other => panic!("expected a fulfilled promise, got {other:?}"),
    }
}

#[test]
fn traps_are_not_catchable_by_try_catch() {
    let program = lower_ok(
        r#"
import { Promise } from "std/async"

async function asyncTrap(divisor: Int): Promise<Int> {
  try {
    return 10 / divisor
  } catch (e) {
    return 2
  }
}
"#,
    );

    match eval_runtime(&program, "asyncTrap", vec![RuntimeValue::Int(0)]) {
        Err(EvalError::Trap(message)) => assert!(message.contains("division"), "{message}"),
        other => panic!("expected an uncatchable trap, got {other:?}"),
    }
}

#[test]
fn evaluator_reuses_strict_numeric_parsing_and_json_codec() {
    let program = lower_ok(
        r#"
import { Json, JsonValue } from "std/encoding"
import { Error, Int, Float } from "std"
import { Promise } from "std/async"

async function roundtrip(): Promise<String, Error> {
  const integer = await Int.parse("\u00a0ff ", 16)
  const decimal = await Float.parse(" 1.25e-7 ")
  const source = await Json.parse("{\"items\":[null,true,\"\\n\"]}")
  return integer.toString(16) + " " + (await Json.stringify(JsonValue.Number(decimal))) + " " + (await Json.stringify(source))
}

async function rejectsMalformedNumber(): Promise<Boolean, Error> {
  try {
    await Float.parse("inf")
    return false
  } catch (error) {
    return true
  }
}
"#,
    );
    assert_eq!(
        eval_runtime(&program, "roundtrip", vec![]).unwrap(),
        RuntimeValue::PromiseResolved(Box::new(RuntimeValue::String(
            r#"ff 1.25e-7 {"items":[null,true,"\n"]}"#.to_string()
        )))
    );
    assert_eq!(
        eval_runtime(&program, "rejectsMalformedNumber", vec![]).unwrap(),
        RuntimeValue::PromiseResolved(Box::new(RuntimeValue::Bool(true)))
    );
}
