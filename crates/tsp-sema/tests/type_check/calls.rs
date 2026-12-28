use super::common::*;

// ----------------------------------------------------------------------
// Overload resolution and implicit calls
// ----------------------------------------------------------------------

#[test]
fn function_overloads_resolve_statically() {
    let output = check_clean(
        r#"
function pick(value: Int): Int { return value; }
function pick(value: String): String { return value; }
const chosenInt = pick(1);
const chosenString = pick("text");
"#,
    );
    let pick = entry_symbol(&output, "pick");
    assert_nominal_type(&output, "chosenInt", output.world.well_known().int);
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::Function {
                symbol: pick,
                overload_index: 0,
            }
        ),
        "missing Int overload resolution"
    );
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::Function {
                symbol: pick,
                overload_index: 1,
            }
        ),
        "missing String overload resolution"
    );
}

#[test]
fn generic_functions_infer_from_arguments() {
    let output = check_clean(
        r#"
function identity<T>(value: T): T { return value; }
const inferred = identity("hello");
const explicit = identity<Int>(1);
"#,
    );
    assert_nominal_type(&output, "inferred", output.world.well_known().string);
    assert_nominal_type(&output, "explicit", output.world.well_known().int);
}

#[test]
fn default_and_rest_parameters_are_supported() {
    let output = check_clean(
        r#"
function add(base: Int, delta: Int = 1): Int { return base + delta; }
function sum(base: Int, ...values: Int[]): Int { return base; }
const one = add(1);
const two = add(1, 2);
const rest = sum(1, 2, 3, 4);
"#,
    );
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "one", int);
    assert_nominal_type(&output, "two", int);
    assert_nominal_type(&output, "rest", int);
}

#[test]
fn fixed_length_literal_spreads_enforce_argument_arity() {
    check_with_error(
        r#"
function need(a: Int, b: Int): Int { return b; }
const tooFew = need(...[1]);
"#,
        "E3058",
    );
    check_with_error(
        r#"
function need(a: Int, b: Int): Int { return b; }
const tooMany = need(...[1, 2, 3]);
"#,
        "E3058",
    );
    check_clean(
        r#"
function need(a: Int, b: Int): Int { return b; }
function optional(a: Int, b: Int = 1): Int { return b; }
function rest(a: Int, ...values: Int[]): Int { return values.length; }
const exact = need(...[1, 2]);
const defaulted = optional(...[1]);
const extended = rest(1, ...[2, 3]);
"#,
    );
}

#[test]
fn overload_ranking_and_ambiguity() {
    // Non-generic beats generic and a fixed parameter beats a rest parameter.
    let output = check_clean(
        r#"
function ranked(x: Int): Int { return x; }
function ranked<T>(x: T): T { return x; }
function restOnly(...xs: Int[]): Int { return 0; }
function restOnly(x: Int): Int { return x; }
const rankedResult = ranked(1);
const restResult = restOnly(1);
"#,
    );
    let ranked = entry_symbol(&output, "ranked");
    let rest_only = entry_symbol(&output, "restOnly");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Function {
            symbol: ranked,
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Function {
            symbol: rest_only,
            overload_index: 1,
        }
    ));

    // Neither overload's parameter list is assignable to the other, so the
    // call is ambiguous.
    check_with_error(
        r#"
function ambiguous(a: Int, b: Int | String): Int { return a; }
function ambiguous(a: Int | String, b: Int): Int { return b; }
const value = ambiguous(1, 2);
"#,
        "E3053",
    );
}

#[test]
fn duplicate_function_overload_signatures_are_reported() {
    check_with_error(
        r#"
function duplicate(value: Int): Int { return value; }
function duplicate(value: Int): String { return "x"; }
"#,
        "E3013",
    );
}

#[test]
fn method_and_constructor_overloads_resolve() {
    let output = check_clean(
        r#"
class Calculator {
  constructor() {}
  constructor(seed: Int) {}
  add(value: Int): Int { return value; }
  add(value: String): String { return value; }
}
let calculator = Calculator();
let seeded = new Calculator(1);
const intResult = calculator.add(1);
const stringResult = calculator.add("x");
"#,
    );
    let calculator_symbol = entry_symbol(&output, "Calculator");
    assert_nominal_type(&output, "calculator", Some(calculator_symbol));
    assert_nominal_type(&output, "seeded", Some(calculator_symbol));
    assert_nominal_type(&output, "intResult", output.world.well_known().int);
    assert_nominal_type(&output, "stringResult", output.world.well_known().string);
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Method {
            owner: calculator_symbol,
            name: "add".to_string(),
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Method {
            owner: calculator_symbol,
            name: "add".to_string(),
            overload_index: 1,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Constructor {
            class_symbol: calculator_symbol,
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Constructor {
            class_symbol: calculator_symbol,
            overload_index: 1,
        }
    ));
}

#[test]
fn call_new_is_equivalent_to_direct_constructor_call() {
    let output = check_clean(
        r#"
class Point {
  x: Int = 0;
  constructor(x: Int) { this.x = x; }
}
const first = Point(1);
const second = new Point(2);
"#,
    );
    let point = entry_symbol(&output, "Point");
    assert_nominal_type(&output, "first", Some(point));
    assert_nominal_type(&output, "second", Some(point));
    assert_eq!(
        resolved_call_count(
            &output,
            &ResolvedCall::Constructor {
                class_symbol: point,
                overload_index: 0,
            }
        ),
        2
    );
}

#[test]
fn callable_interface_values_are_callable() {
    let output = check_clean(
        r#"
interface Mapper {
  (value: Int): String;
}
function apply(mapper: Mapper, value: Int): String {
  return mapper(value);
}
const result = apply((value) => "x", 1);
"#,
    );
    assert_nominal_type(&output, "result", output.world.well_known().string);
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::CallableValue
    ));
}

// ----------------------------------------------------------------------
// Trailing closures
// ----------------------------------------------------------------------

#[test]
fn trailing_closure_supplies_final_callback() {
    let output = check_clean(
        r#"
interface Thunk {
  (): Int;
}
function evaluate(thunk: Thunk): Int { return thunk(); }
function withArgument(value: Int, thunk: Thunk): Int { return value + thunk(); }
const constant = evaluate { 42 };
const mapped = withArgument(1) { 2 };
"#,
    );
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "constant", int);
    assert_nominal_type(&output, "mapped", int);
}

#[test]
fn trailing_closure_implicit_return_and_explicit_return_agree() {
    check_clean(
        r#"
interface Thunk {
  (): String;
}
function evaluate(thunk: Thunk): String { return thunk(); }
const implicit = evaluate { "implicit" };
const explicit = evaluate { return "explicit"; };
"#,
    );
}

#[test]
fn await_inside_trailing_closure_is_rejected() {
    check_with_error(
        r#"
import type { Promise } from "std/async";
import type { Error } from "std";
async function load(): Promise<Int, Error> { return 1; }
interface Thunk {
  (): Int;
}
function evaluate(thunk: Thunk): Int { return thunk(); }
const value = evaluate { await load() };
"#,
        "E3042",
    );
}

#[test]
fn missing_argument_in_non_trailing_call_is_reported() {
    check_with_error(
        r#"
function need(value: Int): Int { return value; }
const bad = need();
"#,
        "E3058",
    );
}
