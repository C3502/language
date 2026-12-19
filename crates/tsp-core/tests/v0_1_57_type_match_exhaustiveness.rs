use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn requires_a_wildcard_for_open_type_parameter_matches() {
    assert_code(
        r#"
type Select<T> {
  return match (T) {
    Int => T,
  }
}
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
type Select<T> {
  return match (T) {
    Int => T,
    _ => T,
  }
}

type NumberSelection = Select<Int>
type BooleanSelection = Select<Boolean>
type DirectionSelection = Select<Direction>

enum Direction { Up = 0, Down = 1 }

const number: NumberSelection = 1
const boolean: BooleanSelection = true
const direction: DirectionSelection = Direction.Up
"#,
    );
}

#[test]
fn rechecks_boolean_enum_and_union_instantiations() {
    resolve_ok(
        r#"

import { Array } from "std/collections"

type BooleanSelection<T> {
  return match (T) {
    true => Int,
    false => String,
    _ => never,
  }
}

enum Direction { Up = 0, Down = 1 }

type DirectionSelection<T> {
  return match (T) {
    Direction.Up => Int,
    Direction.Down => String,
    _ => never,
  }
}

type UnionSelection<T> {
  return match (T) {
    Int => String,
    String => Int,
    _ => never,
  }
}

type BooleanResult = BooleanSelection<Boolean>
type DirectionResult = DirectionSelection<Direction>
type UnionResult = UnionSelection<Int | String>

const boolean: BooleanResult = 1
const unionNumber: UnionResult = "number"
const unionString: UnionResult = 1
"#,
    );
}

#[test]
fn treats_ordinary_tuple_transparent_and_array_domains_as_open() {
    assert_code(
        r#"
type Ordinary {
  return match (Int) {
    Int => Int,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
type Tuple {
  return match ([Int]) {
    [Int] => Int,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
type Both<A, B> = A & B

type IntersectionMatch {
  return match (Both<Int, Int>) {
    Int => String,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
import { Array } from "std/collections"

type ArrayMatch {
  return match (Array<Int>) {
    Array<Int> => Int,
  }
}
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
import { Array } from "std/collections"

type Both<A, B> = A & B

type Ordinary {
  return match (Int) {
    Int => Int,
    _ => never,
  }
}

type Tuple {
  return match ([Int]) {
    [Int] => Int,
    _ => never,
  }
}

type IntersectionMatch {
  return match (Both<Int, Int>) {
    Int => String,
    _ => never,
  }
}

type ArrayMatch {
  return match (Array<Int>) {
    Array<Int> => Int,
    _ => never,
  }
}
"#,
    );
}

#[test]
fn rejects_non_exhaustive_concrete_enum_and_never_does_not_hide_it() {
    assert_code(
        r#"
enum Direction { Up = 0, Down = 1 }

type DirectionResult {
  return match (Direction) {
    Direction.Up => Int,
  }
}

type Result = DirectionResult
const value: Result = 1
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
type NeverResult {
  return match (never) {}
}
"#,
    );
}

#[test]
fn constrained_infer_is_not_a_catch_all_pattern() {
    resolve_ok(
        r#"
import { Array } from "std/collections"

type ExtractNumber<T> {
  return match (T) {
    Array<infer Item extends Int> => Item,
    _ => never,
  }
}

type NumberArrayResult = ExtractNumber<Array<Int>>
type StringArrayResult = ExtractNumber<Array<String>>
"#,
    );
}

const INHERITED_TYPE_PATTERNS: &str = r#"
interface Parent<Key, Value> {
  readonly key: Key
  readonly value: Value
}

interface Reversed<Value, Key> extends Parent<Key, Value> {}
interface StringKey<Value> extends Reversed<Value, String> {}

type ParentArguments<T> {
  return match (T) {
    Parent<infer Key, infer Value> => [Key, Value],
    _ => never,
  }
}
"#;

#[test]
fn infers_reordered_parent_arguments_in_type_patterns() {
    resolve_ok(&format!(
        r#"{INHERITED_TYPE_PATTERNS}
const mapped: ParentArguments<Reversed<Int, String>> = ["key", 1]
"#,
    ));
}

#[test]
fn infers_parent_arguments_through_multiple_inheritance_steps() {
    resolve_ok(&format!(
        r#"{INHERITED_TYPE_PATTERNS}
const mapped: ParentArguments<StringKey<Int>> = ["key", 1]
"#,
    ));
}

#[test]
fn rejects_values_matching_child_argument_order_instead_of_parent_order() {
    assert_code(
        &format!(
            r#"{INHERITED_TYPE_PATTERNS}
const wrong: ParentArguments<Reversed<Int, String>> = [1, "key"]
"#,
        ),
        "initializer-type-mismatch",
    );
}
