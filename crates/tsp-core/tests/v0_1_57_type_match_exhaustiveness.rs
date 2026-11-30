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
interface Select<T> {
  return match (T) {
    Number => T,
  }
}
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
interface Select<T> {
  return match (T) {
    Number => T,
    _ => T,
  }
}

type NumberSelection = Select<Number>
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
import { Union } from "std"
import { Array } from "std/collections"

interface BooleanSelection<T> {
  return match (T) {
    true => Number,
    false => String,
    _ => never,
  }
}

enum Direction { Up = 0, Down = 1 }

interface DirectionSelection<T> {
  return match (T) {
    Direction.Up => Number,
    Direction.Down => String,
    _ => never,
  }
}

interface UnionSelection<T> {
  return match (T) {
    Number => String,
    String => Number,
    _ => never,
  }
}

type BooleanResult = BooleanSelection<Boolean>
type DirectionResult = DirectionSelection<Direction>
type UnionResult = UnionSelection<Union<Number, String>>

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
interface Ordinary {
  return match (Number) {
    Number => Number,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
interface Tuple {
  return match ([Number]) {
    [Number] => Number,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
import { Transparent } from "std"

@Transparent
interface Both<A, B> extends A, B {}

interface TransparentMatch {
  return match (Both<Number, Number>) {
    Number => String,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
import { Array } from "std/collections"

interface ArrayMatch {
  return match (Array<Number>) {
    Array<Number> => Number,
  }
}
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
import { Array } from "std/collections"
import { Transparent } from "std"

@Transparent
interface Both<A, B> extends A, B {}

interface Ordinary {
  return match (Number) {
    Number => Number,
    _ => never,
  }
}

interface Tuple {
  return match ([Number]) {
    [Number] => Number,
    _ => never,
  }
}

interface TransparentMatch {
  return match (Both<Number, Number>) {
    Number => String,
    _ => never,
  }
}

interface ArrayMatch {
  return match (Array<Number>) {
    Array<Number> => Number,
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

interface DirectionResult {
  return match (Direction) {
    Direction.Up => Number,
  }
}

type Result = DirectionResult
const value: Result = 1
"#,
        "non-exhaustive-match",
    );

    resolve_ok(
        r#"
interface NeverResult {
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

interface ExtractNumber<T> {
  return match (T) {
    Array<infer Item extends Number> => Item,
    _ => never,
  }
}

type NumberArrayResult = ExtractNumber<Array<Number>>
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

interface ParentArguments<T> {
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
const mapped: ParentArguments<Reversed<Number, String>> = ["key", 1]
"#,
    ));
}

#[test]
fn infers_parent_arguments_through_multiple_inheritance_steps() {
    resolve_ok(&format!(
        r#"{INHERITED_TYPE_PATTERNS}
const mapped: ParentArguments<StringKey<Number>> = ["key", 1]
"#,
    ));
}

#[test]
fn rejects_values_matching_child_argument_order_instead_of_parent_order() {
    assert_code(
        &format!(
            r#"{INHERITED_TYPE_PATTERNS}
const wrong: ParentArguments<Reversed<Number, String>> = [1, "key"]
"#,
        ),
        "initializer-type-mismatch",
    );
}
