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

fn assert_non_exhaustive(source: &str, missing: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some("non-exhaustive-match")
                && diagnostic.diagnostic.message.contains(missing)
        }),
        "expected a non-exhaustive match missing `{missing}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_runtime_enum_and_boolean_matches() {
    resolve_ok(
        r#"
import { Error } from "std"

enum Direction { Up = 0, Down = 1 }

function number(direction: Direction): Number {
  return match (direction) {
    Direction.Up => 1,
    Direction.Down => 2,
  }
}

function choose(flag: Boolean): Number {
  return match (flag) {
    true => 1,
    false => 2,
  }
}

enum Result<T, E> { Ok(value: T), Err(error: E) }

function unwrapOr(result: Result<Number, Error>, fallback: Number): Number {
  return match (result) {
    Result.Ok(value) => value,
    Result.Err(error) => fallback,
  }
}
"#,
    );

    assert_non_exhaustive(
        r#"
enum Direction { Up = 0, Down = 1 }

function number(direction: Direction): Number {
  return match (direction) {
    Direction.Up => 1,
  }
}
"#,
        "Direction.Down",
    );
    assert_non_exhaustive(
        r#"
function choose(flag: Boolean): Number {
  return match (flag) {
    true => 1,
  }
}
"#,
        "`false`",
    );
    assert_non_exhaustive(
        r#"
import { Error } from "std"

enum Result<T, E> { Ok(value: T), Err(error: E) }

function unwrapOr(result: Result<Number, Error>): Number {
  return match (result) {
    Result.Ok(value) => value,
  }
}
"#,
        "Result.Err",
    );
}

#[test]
fn guarded_arms_do_not_prove_exhaustiveness() {
    assert_non_exhaustive(
        r#"
enum Direction { Up = 0, Down = 1 }

function number(direction: Direction, enabled: Boolean): Number {
  return match (direction) {
    Direction.Up if (enabled) => 1,
    Direction.Down => 2,
  }
}
"#,
        "Direction.Up",
    );

    resolve_ok(
        r#"
enum Direction { Up = 0, Down = 1 }

function number(direction: Direction): Number {
  return match (direction) {
    Direction.Up => 1,
    _ => 2,
  }
}
"#,
    );
}

#[test]
fn checks_type_level_enum_and_boolean_matches() {
    resolve_ok(
        r#"
enum Direction { Up = 0, Down = 1 }

interface DirectionType {
  return match (Direction) {
    Direction.Up => Number,
    Direction.Down => String,
  }
}

interface BooleanType {
  return match (Boolean) {
    true => Number,
    false => String,
  }
}
"#,
    );

    assert_non_exhaustive(
        r#"
enum Direction { Up = 0, Down = 1 }

interface DirectionType {
  return match (Direction) {
    Direction.Up => Number,
  }
}
"#,
        "Direction.Down",
    );
    assert_non_exhaustive(
        r#"
interface BooleanType {
  return match (Boolean) {
    true => Number,
  }
}
"#,
        "`false`",
    );
}

#[test]
fn keeps_unknown_pattern_coverage_conservative() {
    resolve_ok(
        r#"
enum Direction { Up = 0, Down = 1 }

function number(direction: Direction): Number {
  return match (direction) {
    0 => 1,
    1 => 2,
  }
}
"#,
    );
}

#[test]
fn checks_finite_tagged_enum_payload_coverage() {
    assert_non_exhaustive(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function number(value: Maybe): Number {
  return match (value) {
    Maybe.Some(true) => 1,
    Maybe.None() => 0,
  }
}
"#,
        "Maybe.Some(false)",
    );

    resolve_ok(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function number(value: Maybe): Number {
  return match (value) {
    Maybe.Some(true) => 1,
    Maybe.Some(false) => 2,
    Maybe.None() => 0,
  }
}
"#,
    );
}
