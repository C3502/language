use super::common::*;

// ----------------------------------------------------------------------
// Operator protocols
// ----------------------------------------------------------------------

#[test]
fn addition_protocol_dispatches_and_records_resolved_call() {
    let output = check_clean(
        r#"
import type { Addition } from "std/operator";
class Vec2 implements Addition<Vec2, Vec2> {
  x: Int = 0;
  y: Int = 0;
  add(operand: Vec2): Vec2 { return this; }
}
let a = Vec2();
let b = Vec2();
const sum = a + b;
"#,
    );
    let vec2 = entry_symbol(&output, "Vec2");
    assert_nominal_type(&output, "sum", Some(vec2));
    let addition = std_module_symbol(&output, "std/operator", "Addition");
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::OperatorProtocol {
                protocol: addition,
                method: "add".to_string(),
            }
        ),
        "missing Addition protocol resolution"
    );
}

#[test]
fn comparable_protocol_returns_boolean() {
    let output = check_clean(
        r#"
import type { Comparable } from "std/operator";
import { Ordering } from "std/operator";
class Score implements Comparable<Score> {
  value: Int = 0;
  compareTo(operand: Score): Ordering { return Ordering.Equal; }
}
let a = Score();
let b = Score();
const less = a < b;
"#,
    );
    assert_nominal_type(&output, "less", output.world.well_known().boolean);
    let comparable = std_module_symbol(&output, "std/operator", "Comparable");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::OperatorProtocol {
            protocol: comparable,
            method: "compareTo".to_string(),
        }
    ));
}

// ----------------------------------------------------------------------
// Casts, instanceof, tuples, and index access
// ----------------------------------------------------------------------

#[test]
fn as_rejects_statically_impossible_casts() {
    check_with_error(
        r#"
const bad = 1 as String;
"#,
        "E3041",
    );
    check_clean(
        r#"
let value: Int | String = 1;
const asInt = value as Int;
const asString = 1 as Int | String;
"#,
    );
}

#[test]
fn instanceof_returns_boolean() {
    let output = check_clean(
        r#"
class Animal {}
class Dog extends Animal {}
let dog = Dog();
const isAnimal = dog instanceof Animal;
"#,
    );
    assert_nominal_type(&output, "isAnimal", output.world.well_known().boolean);
}

#[test]
fn tuple_constant_index_checks_bounds() {
    check_with_error(
        r#"
const tuple: [Int, String] = [1, "a"];
const element = tuple[2];
"#,
        "E3045",
    );
    let output = check_clean(
        r#"
const tuple: [Int, String] = [1, "a"];
const first = tuple[0];
const second = tuple[1];
"#,
    );
    assert_nominal_type(&output, "first", output.world.well_known().int);
    assert_nominal_type(&output, "second", output.world.well_known().string);
}

#[test]
fn array_and_string_index_require_int_and_return_element_types() {
    let output = check_clean(
        r#"
import type { Array } from "std/collections";
let values: Array<String> = ["a", "b"];
let index: Int = 0;
const element = values[index];
let text: String = "abc";
const codeUnit = text[index];
"#,
    );
    assert_nominal_type(&output, "element", output.world.well_known().string);
    assert_nominal_type(&output, "codeUnit", output.world.well_known().string);

    check_with_error(
        r#"
import type { Array } from "std/collections";
let values: Array<Int> = [1, 2];
let index: String = "0";
const element = values[index];
"#,
        "E3043",
    );
}

#[test]
fn custom_index_readable_protocol_resolves_index_access() {
    let output = check_clean(
        r#"
import type { IndexReadable } from "std/operator";
class Box implements IndexReadable<Int, String> {
  get(index: Int): String { return "value"; }
}
let box = Box();
const value = box[0];
"#,
    );
    assert_nominal_type(&output, "value", output.world.well_known().string);
    let protocol = std_module_symbol(&output, "std/operator", "IndexReadable");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::OperatorProtocol {
            protocol,
            method: "get".to_string(),
        }
    ));
}
