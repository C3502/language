//! Regression tests for the Round-2 evaluator and middle-end fixes.
//!
//! Covers panic elimination (integer/array/string bounds), private builtin
//! state separation, UTF-16 string semantics, top-level `std/math` dispatch,
//! `i64::MIN` literals, collection constructor parity, and scaled collection
//! and program indexing.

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
    assert!(
        program
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != tsp_diagnostics::Severity::Error),
        "unexpected lowering diagnostics: {:?}",
        program.diagnostics
    );
    program
}

fn eval_compile_time(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>) -> RuntimeValue {
    eval_named(program, name, args, EvalCapabilities::compile_time())
        .unwrap_or_else(|error| panic!("evaluation of `{name}` failed: {error}"))
}

fn expect_trap(program: &CoreProgram, name: &str, args: Vec<RuntimeValue>) -> String {
    match eval_named(program, name, args, EvalCapabilities::compile_time()) {
        Err(EvalError::Trap(message)) => message,
        other => panic!("expected Trap from `{name}`, got {other:?}"),
    }
}

fn span() -> Span {
    Span::new(SourceId(0), 0, 0)
}

fn const_expr(constant: CoreConst) -> CoreExpr {
    CoreExpr {
        kind: CoreExprKind::Const(constant),
        ty: TypeId::UNKNOWN,
        span: span(),
    }
}

fn int_expr(value: i64) -> CoreExpr {
    const_expr(CoreConst::Int(value))
}

fn float_expr(value: f64) -> CoreExpr {
    const_expr(CoreConst::float(value))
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

fn eval_expr(program: &CoreProgram, expr: &CoreExpr) -> Result<RuntimeValue, EvalError> {
    let mut evaluator = Evaluator::with_capabilities(program, EvalCapabilities::compile_time());
    evaluator.eval_expr_in_module(program.entry, expr)
}

fn expect_builtin_trap(program: &CoreProgram, expr: &CoreExpr) -> String {
    match eval_expr(program, expr) {
        Err(EvalError::Trap(message)) => message,
        other => panic!("expected Trap, got {other:?}"),
    }
}

fn expect_float_value(value: &RuntimeValue) -> f64 {
    match value {
        RuntimeValue::Float(value) => *value,
        other => panic!("expected Float, got {other:?}"),
    }
}

// ----------------------------------------------------------------------
// P0-1: evaluator panics in `absolute` and `clamp`
// ----------------------------------------------------------------------

#[test]
fn absolute_min_int_traps_and_clamp_validates_bounds() {
    let program = lower_ok(
        r#"
import { absolute, clamp } from "std/math"

export function absMin(): Int {
  return absolute(Int.getMinValue())
}

export function clampInt(value: Int, min: Int, max: Int): Int {
  return clamp(value, min, max)
}

export function clampFloat(value: Float, min: Float, max: Float): Float {
  return clamp(value, min, max)
}
"#,
    );

    // `absolute(Int.getMinValue())` must trap rather than panic.
    let message = expect_trap(&program, "absMin", vec![]);
    assert!(message.contains("overflows"), "{message}");

    // Direct builtin dispatch has the same contract.
    let message = expect_builtin_trap(
        &program,
        &builtin_call("std/math", "absolute", vec![int_expr(i64::MIN)]),
    );
    assert!(message.contains("overflows"), "{message}");

    // Invalid `clamp` bounds trap for Int and Float instead of panicking.
    let message = expect_trap(
        &program,
        "clampInt",
        vec![
            RuntimeValue::Int(5),
            RuntimeValue::Int(10),
            RuntimeValue::Int(1),
        ],
    );
    assert!(
        message.contains("minimum is greater than maximum"),
        "{message}"
    );

    let message = expect_trap(
        &program,
        "clampFloat",
        vec![
            RuntimeValue::Float(5.0),
            RuntimeValue::Float(10.0),
            RuntimeValue::Float(1.0),
        ],
    );
    assert!(
        message.contains("minimum is greater than maximum"),
        "{message}"
    );

    // NaN propagates through Float clamp.
    let clamped = eval_compile_time(
        &program,
        "clampFloat",
        vec![
            RuntimeValue::Float(f64::NAN),
            RuntimeValue::Float(0.0),
            RuntimeValue::Float(1.0),
        ],
    );
    assert!(expect_float_value(&clamped).is_nan(), "{clamped:?}");

    assert_eq!(
        eval_compile_time(
            &program,
            "clampInt",
            vec![
                RuntimeValue::Int(5),
                RuntimeValue::Int(0),
                RuntimeValue::Int(10),
            ],
        ),
        RuntimeValue::Int(5)
    );
}

// ----------------------------------------------------------------------
// P0-2: `Array(length)` and `String.repeat` bounds
// ----------------------------------------------------------------------

#[test]
fn array_constructor_enforces_length_bounds() {
    let program = lower_ok("function marker(): Int { return 1; }");

    let message = expect_builtin_trap(&program, &builtin_call("std", "Array", vec![int_expr(-1)]));
    assert!(message.contains("negative array length"), "{message}");

    let message = expect_builtin_trap(
        &program,
        &builtin_call("std", "Array", vec![int_expr(1_000_001)]),
    );
    assert!(message.contains("exceeds"), "{message}");

    let array = eval_expr(&program, &builtin_call("std", "Array", vec![int_expr(3)]))
        .expect("small Array(length) allocation");
    match array {
        RuntimeValue::Array(items) => assert_eq!(items.borrow().len(), 3),
        other => panic!("expected an array, got {other:?}"),
    }
}

#[test]
fn string_repeat_rejects_negative_and_oversized_results() {
    let program = lower_ok(
        r#"
export function repeatNegative(): String {
  const text: String = "ab";
  return text.repeat(-1)
}

export function repeatOversized(): String {
  const text: String = "ab";
  return text.repeat(9_000_000)
}
"#,
    );

    let message = expect_trap(&program, "repeatNegative", vec![]);
    assert!(message.contains("cannot be negative"), "{message}");

    let message = expect_trap(&program, "repeatOversized", vec![]);
    assert!(message.contains("exceeds"), "{message}");
}

// ----------------------------------------------------------------------
// P1-4: UTF-16 code-unit string semantics
// ----------------------------------------------------------------------

#[test]
fn string_methods_use_utf16_code_units() {
    let program = lower_ok(
        r#"
export function emojiLength(): Int {
  const text: String = "a😀b";
  return text.length
}

export function emojiIndexOf(): Int {
  const text: String = "a😀b";
  return text.indexOf("b")
}

export function emojiSlice(): String {
  const text: String = "a😀b";
  return text.slice(1, 3)
}

export function negativeSlice(): String {
  const text: String = "abc";
  return text.slice(-2)
}

export function negativeSliceRange(): String {
  const text: String = "abc";
  return text.slice(-2, -1)
}

export function splitCodeUnits(): Int {
  const text: String = "a😀b";
  return text.split("").length
}

export function indexOfFromCodeUnit(): Int {
  const text: String = "a😀b😀";
  return text.indexOf("😀", 2)
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "emojiLength", vec![]),
        RuntimeValue::Int(4)
    );
    assert_eq!(
        eval_compile_time(&program, "emojiIndexOf", vec![]),
        RuntimeValue::Int(3)
    );
    assert_eq!(
        eval_compile_time(&program, "emojiSlice", vec![]),
        RuntimeValue::String("😀".to_string())
    );
    assert_eq!(
        eval_compile_time(&program, "negativeSlice", vec![]),
        RuntimeValue::String("bc".to_string())
    );
    assert_eq!(
        eval_compile_time(&program, "negativeSliceRange", vec![]),
        RuntimeValue::String("b".to_string())
    );
    assert_eq!(
        eval_compile_time(&program, "splitCodeUnits", vec![]),
        RuntimeValue::Int(4)
    );
    assert_eq!(
        eval_compile_time(&program, "indexOfFromCodeUnit", vec![]),
        RuntimeValue::Int(4)
    );
}

// ----------------------------------------------------------------------
// P1-1: runtime private state cannot be hijacked by user fields
// ----------------------------------------------------------------------

#[test]
fn user_fields_cannot_hijack_builtin_dispatch() {
    let program = lower_ok(
        r#"
class Impostor {
  __builtin: String = "Math";
  __builtin_module: String = "std/math";
  __class_ref: Int = 3;
  __iterator_source: Int = 9;
  __iterator_index: Int = 4;
  __iterator_done: Boolean = true;

  sign(): Int {
    return 42;
  }

  iterator(): Int {
    return 7;
  }

  toString(): String {
    return "user";
  }
}

export function run(): String {
  const value = new Impostor();
  return value.sign().toString() + ":" + value.iterator().toString() + ":" + value.toString();
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "run", vec![]),
        RuntimeValue::String("42:7:user".to_string())
    );
}

// ----------------------------------------------------------------------
// P1-3: `-9223372036854775808` lowers to `i64::MIN`
// ----------------------------------------------------------------------

#[test]
fn min_int_literal_and_pattern_lower_without_diagnostics() {
    let program = lower_ok(
        r#"
export function minLiteral(): Int {
  return -9223372036854775808
}

export function isMin(value: Int): Boolean {
  return match (value) {
    -9223372036854775808 => true,
    _ => false
  }
}

enum Bound {
  Min = -9223372036854775808,
  Zero = 0
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "minLiteral", vec![]),
        RuntimeValue::Int(i64::MIN)
    );
    assert_eq!(
        eval_compile_time(&program, "isMin", vec![RuntimeValue::Int(i64::MIN)]),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        eval_compile_time(&program, "isMin", vec![RuntimeValue::Int(0)]),
        RuntimeValue::Bool(false)
    );

    let bound = program
        .enums
        .iter()
        .find(|enumeration| enumeration.name == "Bound")
        .expect("Bound enum lowered");
    assert!(
        matches!(
            bound.variants[0].const_value,
            Some(CoreConst::Int(i64::MIN))
        ),
        "unexpected enum constant: {:?}",
        bound.variants[0].const_value
    );
}

// ----------------------------------------------------------------------
// P1-5: top-level `std/math` dispatch, NaN propagation, signed zero
// ----------------------------------------------------------------------

#[test]
fn std_math_top_level_dispatch_and_nan_signed_zero() {
    let program = lower_ok(
        r#"
import {
  getPi,
  getEulerNumber,
  absolute,
  sign,
  minimum,
  maximum,
  clamp
} from "std/math"

export function pi(): Float {
  return getPi()
}

export function euler(): Float {
  return getEulerNumber()
}

export function absInt(value: Int): Int {
  return absolute(value)
}

export function absFloat(value: Float): Float {
  return absolute(value)
}

export function signFloat(value: Float): Float {
  return sign(value)
}

export function minFloat(a: Float, b: Float): Float {
  return minimum(a, b)
}

export function maxFloat(a: Float, b: Float): Float {
  return maximum(a, b)
}

export function minInt(a: Int, b: Int): Int {
  return minimum(a, b)
}

export function maxInt(a: Int, b: Int): Int {
  return maximum(a, b)
}

export function clampFloat(value: Float): Float {
  return clamp(value, 0.0, 1.0)
}
"#,
    );

    let pi = expect_float_value(&eval_compile_time(&program, "pi", vec![]));
    assert!((pi - std::f64::consts::PI).abs() < 1e-12, "{pi}");
    let euler = expect_float_value(&eval_compile_time(&program, "euler", vec![]));
    assert!((euler - std::f64::consts::E).abs() < 1e-12, "{euler}");

    assert_eq!(
        eval_compile_time(&program, "absInt", vec![RuntimeValue::Int(-5)]),
        RuntimeValue::Int(5)
    );
    assert_eq!(
        eval_compile_time(&program, "absFloat", vec![RuntimeValue::Float(-2.5)]),
        RuntimeValue::Float(2.5)
    );
    assert_eq!(
        eval_compile_time(
            &program,
            "minInt",
            vec![RuntimeValue::Int(3), RuntimeValue::Int(-5)]
        ),
        RuntimeValue::Int(-5)
    );
    assert_eq!(
        eval_compile_time(
            &program,
            "maxInt",
            vec![RuntimeValue::Int(3), RuntimeValue::Int(-5)]
        ),
        RuntimeValue::Int(3)
    );

    let signed_zero = expect_float_value(&eval_compile_time(
        &program,
        "signFloat",
        vec![RuntimeValue::Float(-0.0)],
    ));
    assert!(
        signed_zero == 0.0 && signed_zero.is_sign_negative(),
        "sign(-0.0) should preserve -0.0, got {signed_zero}"
    );

    let min_nan = expect_float_value(&eval_compile_time(
        &program,
        "minFloat",
        vec![RuntimeValue::Float(1.0), RuntimeValue::Float(f64::NAN)],
    ));
    assert!(min_nan.is_nan(), "minimum should propagate NaN: {min_nan}");
    let max_nan = expect_float_value(&eval_compile_time(
        &program,
        "maxFloat",
        vec![RuntimeValue::Float(1.0), RuntimeValue::Float(f64::NAN)],
    ));
    assert!(max_nan.is_nan(), "maximum should propagate NaN: {max_nan}");

    let clamped = expect_float_value(&eval_compile_time(
        &program,
        "clampFloat",
        vec![RuntimeValue::Float(2.0)],
    ));
    assert_eq!(clamped, 1.0);

    // Imports of `std/math` constants/functions must dispatch without any `Math.` receiver.
    let minimum_empty = expect_float_value(
        &eval_expr(&program, &builtin_call("std/math", "minimum", vec![])).expect("minimum()"),
    );
    assert_eq!(minimum_empty, f64::INFINITY);
    let maximum_empty = expect_float_value(
        &eval_expr(&program, &builtin_call("std/math", "maximum", vec![])).expect("maximum()"),
    );
    assert_eq!(maximum_empty, f64::NEG_INFINITY);

    let min_zero = expect_float_value(
        &eval_expr(
            &program,
            &builtin_call(
                "std/math",
                "minimum",
                vec![float_expr(0.0), float_expr(-0.0)],
            ),
        )
        .expect("minimum signed zero"),
    );
    assert!(min_zero == 0.0 && min_zero.is_sign_negative(), "{min_zero}");
    let max_zero = expect_float_value(
        &eval_expr(
            &program,
            &builtin_call(
                "std/math",
                "maximum",
                vec![float_expr(-0.0), float_expr(0.0)],
            ),
        )
        .expect("maximum signed zero"),
    );
    assert!(max_zero == 0.0 && max_zero.is_sign_positive(), "{max_zero}");
}

#[test]
fn std_math_covers_every_exported_function_and_constant() {
    let program = lower_ok("export function anchor(): Int { return 0 }");
    let eval_math = |name: &str, args: Vec<CoreExpr>| -> RuntimeValue {
        eval_expr(&program, &builtin_call("std/math", name, args))
            .unwrap_or_else(|error| panic!("std/math `{name}` failed: {error}"))
    };
    let unary: &[(&str, f64, f64)] = &[
        ("ceiling", 0.5, 1.0),
        ("floor", 0.5, 0.0),
        ("round", 0.5, 1.0),
        ("truncate", -1.5, -1.0),
        ("squareRoot", 9.0, 3.0),
        ("cubeRoot", 27.0, 3.0),
        ("exponential", 0.0, 1.0),
        ("exponentialMinusOne", 0.0, 0.0),
        ("naturalLogarithm", 1.0, 0.0),
        ("naturalLogarithmOnePlus", 0.0, 0.0),
        ("logarithm2", 8.0, 3.0),
        ("logarithm10", 1000.0, 3.0),
        ("sine", 0.0, 0.0),
        ("cosine", 0.0, 1.0),
        ("tangent", 0.0, 0.0),
        ("arcSine", 0.0, 0.0),
        ("arcCosine", 1.0, 0.0),
        ("arcTangent", 0.0, 0.0),
        ("hyperbolicSine", 0.0, 0.0),
        ("hyperbolicCosine", 0.0, 1.0),
        ("hyperbolicTangent", 0.0, 0.0),
        ("inverseHyperbolicSine", 0.0, 0.0),
        ("inverseHyperbolicCosine", 1.0, 0.0),
        ("inverseHyperbolicTangent", 0.0, 0.0),
    ];
    for (name, input, expected) in unary {
        let value = expect_float_value(&eval_math(name, vec![float_expr(*input)]));
        assert!(
            (value - expected).abs() < 1e-12,
            "{name}({input}) = {value}"
        );
    }

    let binary: &[(&str, f64, f64, f64)] = &[
        ("power", 2.0, 10.0, 1024.0),
        ("hypotenuse", 3.0, 4.0, 5.0),
        ("arcTangent2", 1.0, 1.0, std::f64::consts::FRAC_PI_4),
    ];
    for (name, first, second, expected) in binary {
        let value = expect_float_value(&eval_math(
            name,
            vec![float_expr(*first), float_expr(*second)],
        ));
        assert!((value - expected).abs() < 1e-12, "{name} = {value}");
    }

    let constants: &[(&str, f64)] = &[
        ("getPi", std::f64::consts::PI),
        ("getEulerNumber", std::f64::consts::E),
        ("getE", std::f64::consts::E),
        ("getNaturalLogarithmOf2", std::f64::consts::LN_2),
        ("getNaturalLogarithmOf10", std::f64::consts::LN_10),
        ("getLogarithm2OfE", std::f64::consts::LOG2_E),
        ("getLogarithm10OfE", std::f64::consts::LOG10_E),
        ("getSquareRootOf2", std::f64::consts::SQRT_2),
        ("getSquareRootOfHalf", std::f64::consts::FRAC_1_SQRT_2),
    ];
    for (name, expected) in constants {
        let value = expect_float_value(&eval_math(name, vec![]));
        assert!((value - expected).abs() < 1e-12, "{name} = {value}");
    }

    let array = builtin_call(
        "std",
        "Array",
        vec![float_expr(0.1), float_expr(0.2), float_expr(0.3)],
    );
    let precise = expect_float_value(&eval_math("sumPrecise", vec![array]));
    assert!((precise - 0.6).abs() < 1e-15, "sumPrecise = {precise}");

    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::macro_runtime());
    let random = evaluator
        .eval_expr_in_module(program.entry, &builtin_call("std/math", "random", vec![]))
        .expect("random()");
    let random = expect_float_value(&random);
    assert!((0.0..=1.0).contains(&random), "random() = {random}");
}

// ----------------------------------------------------------------------
// P1-8: collection constructors reject null and keep first key position
// ----------------------------------------------------------------------

#[test]
fn map_set_constructors_reject_null() {
    let program = lower_ok("function marker(): Int { return 1; }");
    let null = const_expr(CoreConst::Null);

    let message = expect_builtin_trap(
        &program,
        &builtin_call("std/collections", "Set", vec![null.clone()]),
    );
    assert!(message.contains("does not accept null"), "{message}");

    let message = expect_builtin_trap(
        &program,
        &builtin_call("std/collections", "Map", vec![null]),
    );
    assert!(message.contains("does not accept null"), "{message}");
}

#[test]
fn map_constructor_duplicate_keys_replace_first_position_value() {
    let program = lower_ok(
        r#"
import { Map } from "std/collections"

export function duplicateOrder(): String {
  const m = new Map<String, Int>([["a", 1], ["b", 2], ["a", 3]]);
  let out = "";
  for (const key of m.keys()) {
    out = out + key;
  }
  return out + ":" + (m.get("a") ?? 0).toString() + ":" + m.size.toString();
}
"#,
    );

    assert_eq!(
        eval_compile_time(&program, "duplicateOrder", vec![]),
        RuntimeValue::String("ab:3:2".to_string())
    );
}

// ----------------------------------------------------------------------
// P2-1: hash-indexed collections preserve order and SameValueZero keys
// ----------------------------------------------------------------------

#[test]
fn hash_indexed_collections_preserve_order_across_churn() {
    let program = lower_ok(
        r#"
import { Map, Set } from "std/collections"

export function setChurn(): Int {
  const s = new Set<Int>();
  for (let i = 0; i < 200; i = i + 1) {
    s.add(i);
  }
  for (let i = 0; i < 200; i = i + 2) {
    s.delete(i);
  }
  for (let i = 0; i < 200; i = i + 2) {
    s.add(i);
  }
  let total = 0;
  for (const value of s.values()) {
    total = total + value;
  }
  return s.size * 10000 + total;
}

export function mapOrderChurn(): Int {
  const m = new Map<Int, Int>();
  for (let i = 0; i < 50; i = i + 1) {
    m.set(i, i);
  }
  m.delete(0);
  m.set(0, 100);
  let first = -1;
  for (const key of m.keys()) {
    if (first < 0) {
      first = key;
    }
  }
  return first * 1000 + (m.get(0) ?? 0);
}

export function signedZeroKeys(): Int {
  const m = new Map<Float, Int>();
  m.set(-0.0, 1);
  const hit = m.get(0.0) ?? 0;
  m.set(0.0, 2);
  return m.size * 10 + (m.get(-0.0) ?? 0) + hit * 100;
}
"#,
    );

    // Sum of 0..199 is 19900; a fresh 200-member set with original order.
    assert_eq!(
        eval_compile_time(&program, "setChurn", vec![]),
        RuntimeValue::Int(200 * 10000 + 19_900)
    );
    // Reinserted key 0 moves to the end, so first key is 1.
    assert_eq!(
        eval_compile_time(&program, "mapOrderChurn", vec![]),
        RuntimeValue::Int(1100)
    );
    assert_eq!(
        eval_compile_time(&program, "signedZeroKeys", vec![]),
        RuntimeValue::Int(112)
    );
}

// ----------------------------------------------------------------------
// P2-2: indexed module/function/global lookups stay correct at scale
// ----------------------------------------------------------------------

#[test]
fn module_scaled_lookup_resolves_globals_and_functions() {
    let mut source = String::from("const answer: Int = 42;\n");
    for index in 0..200 {
        source.push_str(&format!(
            "export function helper{index}(): Int {{ return {index}; }}\n"
        ));
    }
    source.push_str("export function readAnswer(): Int { return answer; }\n");
    source.push_str("export function callLast(): Int { return helper199(); }\n");

    let program = lower_ok(&source);
    assert_eq!(
        eval_compile_time(&program, "readAnswer", vec![]),
        RuntimeValue::Int(42)
    );
    assert_eq!(
        eval_compile_time(&program, "callLast", vec![]),
        RuntimeValue::Int(199)
    );
}
