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

fn assert_validate_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Validate
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected validate diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

fn assert_non_exhaustive_containing(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some("non-exhaustive-match")
                && diagnostic.diagnostic.message.contains(expected)
        }),
        "expected a non-exhaustive match containing `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn requires_exhaustive_number_matches() {
    assert_code(
        r#"
function choose(value: Number): Number {
  return match (value) {
    0 => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn requires_exhaustive_string_matches() {
    assert_code(
        r#"
function choose(value: String): Number {
  return match (value) {
    "zero" => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn requires_exhaustive_unknown_matches() {
    assert_code(
        r#"
function choose(value: unknown): Number {
  return match (value) {
    0 => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn accepts_catch_all_arms_for_number_string_and_unknown_matches() {
    resolve_ok(
        r#"
function number(value: Number): Number {
  return match (value) {
    _ => 0,
  }
}

function text(value: String): Number {
  return match (value) {
    _ => 0,
  }
}

function anything(value: unknown): Number {
  return match (value) {
    _ => 0,
  }
}
"#,
    );
}

#[test]
fn guards_never_establish_exhaustiveness() {
    assert_code(
        r#"
function choose(value: Number, ready: Boolean): Number {
  return match (value) {
    _ if (ready) => 0,
  }
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn reports_unreachable_arms_after_an_unguarded_catch_all() {
    assert_validate_code(
        r#"
function choose(value: Number): Number {
  return match (value) {
    _ => 0,
    1 => 1,
  }
}
"#,
        "unreachable-match-arm",
    );
}

#[test]
fn reports_redundant_tagged_enum_payload_patterns() {
    assert_validate_code(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function choose(value: Maybe): Number {
  return match (value) {
    Maybe.Some(true) => 1,
    Maybe.Some(false) => 2,
    Maybe.None() => 0,
    Maybe.Some(true) => 3,
  }
}
"#,
        "duplicate-match-pattern",
    );
}

#[test]
fn guarded_boolean_payload_patterns_do_not_cover_the_payload_domain() {
    assert_non_exhaustive_containing(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function choose(value: Maybe, ready: Boolean): Number {
  return match (value) {
    Maybe.Some(flag) if (ready) => 1,
    Maybe.None() => 0,
  }
}
"#,
        "Some(true | false)",
    );
}

#[test]
fn checks_nested_tagged_enum_payload_domains() {
    resolve_ok(
        r#"
enum Inner {
  A = 0,
  B,
}

enum Outer {
  Wrapped(value: Inner),
  Empty(),
}

function choose(value: Outer): Number {
  return match (value) {
    Outer.Wrapped(Inner.A) => 1,
    Outer.Wrapped(Inner.B) => 2,
    Outer.Empty() => 0,
  }
}
"#,
    );

    assert_non_exhaustive_containing(
        r#"
enum Inner {
  A = 0,
  B,
}

enum Outer {
  Wrapped(value: Inner),
  Empty(),
}

function choose(value: Outer): Number {
  return match (value) {
    Outer.Wrapped(Inner.A) => 1,
    Outer.Empty() => 0,
  }
}
"#,
        "Outer.Wrapped(B)",
    );
}
