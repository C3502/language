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
fn checks_exhaustiveness_from_arbitrary_subject_expressions() {
    resolve_ok(
        r#"
enum Direction { Up = 0, Down = 1 }
enum Maybe { Some(value: Boolean), None() }

function next(direction: Direction): Direction {
  return Direction.Down
}

function open(value: Number): Number {
  return match (value + 1) {
    _ => 0,
  }
}

function boolean(flag: Boolean): Number {
  return match (!flag) {
    true => 1,
    false => 2,
  }
}

function direction(direction: Direction): Number {
  return match (next(direction)) {
    Direction.Up => 1,
    Direction.Down => 2,
  }
}

function payload(value: Maybe): Number {
  return match (value) {
    Maybe.Some(true) => 1,
    Maybe.Some(false) => 2,
    Maybe.None() => 0,
  }
}

function union(values: [Number, String], index: Number): Number {
  return match (values[index]) {
    (value: Number) => 1,
    (value: String) => 2,
  }
}

function guarded(value: Number, ready: Boolean): Number {
  return match (value) {
    _ if (ready) => 0,
    _ => 1,
  }
}
"#,
    );
}

#[test]
fn rejects_missing_cases_for_open_boolean_enum_and_union_expressions() {
    assert_code(
        r#"
function open(value: Number): Number {
  return match (value + 1) {
    0 => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
function boolean(flag: Boolean): Number {
  return match (!flag) {
    true => 1,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
enum Direction { Up = 0, Down = 1 }

function next(direction: Direction): Direction {
  return Direction.Down
}

function direction(direction: Direction): Number {
  return match (next(direction)) {
    Direction.Up => 1,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
function union(values: [Number, String], index: Number): Number {
  return match (values[index]) {
    (value: Number) => 1,
    "only one string" => 2,
  }
}
"#,
        "non-exhaustive-match",
    );
    assert_code(
        r#"
function guarded(value: Number, ready: Boolean): Number {
  return match (value) {
    _ if (ready) => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn covers_transparent_scalar_unions_with_type_patterns() {
    resolve_ok(
        r#"
import type { Union } from "std"

type Text = String
type Scalar = Union<Number, Union<String, Union<BigInt, Union<Symbol, Boolean>>>>

function classify(value: Scalar): Number {
  return match (value) {
    (number: Number) => 1,
    (text: Text) => 2,
    (integer: BigInt) => 3,
    (symbol: Symbol) => 4,
    (flag: Boolean) => 5,
  }
}
"#,
    );

    assert_code(
        r#"
import type { Union } from "std"

type Scalar = Union<Number, String>

function classify(value: Scalar, ready: Boolean): Number {
  return match (value) {
    (number: Number) => 1,
    (text: String) if (ready) => 2,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn excludes_covered_union_members_from_later_bindings_and_subject_reads() {
    resolve_ok(
        r#"
import type { Union } from "std"

type Scalar = Union<Number, Union<Boolean, String>>

function binding(value: Scalar): String {
  return match (value) {
    (number: Number) => String(number),
    (flag: Boolean) => String(flag),
    rest => rest,
  }
}

function subject(value: Scalar): void {
  match (value) {
    (number: Number) => 1,
    (flag: Boolean) => 2,
    _ => {
      const text: String = value
      text
    },
  }
}
"#,
    );
}

#[test]
fn retains_union_members_after_guarded_or_partial_patterns() {
    for pattern in ["(number: Number) if (ready)", "0"] {
        assert_code(
            &format!(
                r#"
function read(values: [Number, String], index: Number, ready: Boolean): String {{
  return match (values[index]) {{
    {pattern} => "first",
    rest => rest,
  }}
}}
"#,
            ),
            "return-type-mismatch",
        );
    }
}

#[test]
fn preserves_the_match_binding_when_a_guard_can_change_the_subject() {
    let source = r#"
import type { Union } from "std"

type Scalar = Union<Number, String>

function read(value: Scalar): String {
  const overwrite = (): Boolean => {
    value = 0
    return false
  }

  return match (value) {
    (number: Number) => String(number),
    (text: String) if (overwrite()) => text,
    rest => rest,
  }
}
"#;
    resolve_ok(source);
    assert_code(
        &source.replace("rest => rest", "_ => value"),
        "return-type-mismatch",
    );
}

#[test]
fn treats_never_and_normalized_unions_as_finite_or_empty_domains() {
    resolve_ok(
        r#"
enum Direction { Up = 0, Down = 1 }

function stop(): never {
  while (true) {}
}

function empty(): void {
  match (stop()) {}
}

function boolean(values: [Boolean, never], index: Number): Number {
  return match (values[index]) {
    true => 1,
    false => 2,
  }
}

function directions(values: [Direction, Direction], index: Number): Number {
  return match (values[index]) {
    Direction.Up => 1,
    Direction.Down => 2,
  }
}
"#,
    );
}
