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
    _ => 0,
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
    (value: String) => 2,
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
