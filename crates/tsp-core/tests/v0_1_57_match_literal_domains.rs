use tsp::{check, CheckPhase};

fn unreachable_messages(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .filter(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some("unreachable-match-arm"))
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

fn assert_domain_mismatch(source: &str, subject: &str) {
    let messages = unreachable_messages(source);
    assert_eq!(
        messages.len(),
        1,
        "expected one literal-domain diagnostic for subject `{subject}`:\n{source}\ngot {messages:?}"
    );
    assert!(
        messages[0].contains(&format!("subject type `{subject}`")),
        "expected diagnostic to mention subject `{subject}`, got {:?} for:\n{source}",
        messages[0]
    );
}

fn assert_no_domain_mismatch(source: &str) {
    let messages = unreachable_messages(source);
    assert!(
        messages.is_empty(),
        "expected no literal-domain diagnostic:\n{source}\ngot {messages:?}"
    );
}

#[test]
fn rejects_literal_patterns_outside_explicit_number_string_and_boolean_domains() {
    assert_domain_mismatch(
        r#"
function parse(value: Int): Int {
  return match (value) {
    "not a number" => 0,
    _ => 1,
  }
}
"#,
        "Int",
    );

    assert_domain_mismatch(
        r#"
function choose(flag: Boolean): Int {
  return match (flag) {
    1 => 1,
    _ => 0,
  }
}
"#,
        "Boolean",
    );

    assert_domain_mismatch(
        r#"
function choose(value: String): Int {
  return match (value) {
    true => 1,
    _ => 0,
  }
}
"#,
        "String",
    );
}

#[test]
fn rejects_literal_patterns_outside_constant_enum_domains() {
    assert_domain_mismatch(
        r#"
enum Direction {
  Up = 0,
  Down,
}

function choose(value: Direction): Int {
  return match (value) {
    "Up" => 1,
    _ => 0,
  }
}
"#,
        "Direction",
    );

    assert_domain_mismatch(
        r#"
enum Label {
  Primary = "primary",
  Secondary = "secondary",
}

function choose(value: Label): Int {
  return match (value) {
    1 => 1,
    _ => 0,
  }
}
"#,
        "Label",
    );
}

#[test]
fn tracks_function_arrow_variable_method_and_shadowed_subject_types() {
    assert_domain_mismatch(
        r#"
const parse = (value: Int): Int => match (value) {
  "not a number" => 0,
  _ => 1,
}
"#,
        "Int",
    );

    assert_domain_mismatch(
        r#"
function parse(): Int {
  const value: Boolean = false
  return match (value) {
    0 => 0,
    _ => 1,
  }
}
"#,
        "Boolean",
    );

    assert_domain_mismatch(
        r#"
class Parser {
  parse(value: Int): Int {
    return match (value) {
      "not a number" => 0,
      _ => 1,
    }
  }
}
"#,
        "Int",
    );

    assert_domain_mismatch(
        r#"
function parse(value: Int): Int {
  {
    const value: String = "shadowed"
    return match (value) {
      1 => 0,
      _ => 1,
    }
  }
}
"#,
        "String",
    );
}

#[test]
fn accepts_overlapping_literals_and_nested_enum_payload_literals() {
    assert_no_domain_mismatch(
        r#"
enum Direction {
  Up = 0,
  Down,
}

enum Label {
  Primary = "primary",
  Secondary = "secondary",
}

function number(value: Int): Int {
  return match (value) {
    1 => 1,
    NaN => 2,
    _ => 0,
  }
}

function text(value: String): Int {
  return match (value) {
    "value" => 1,
    _ => 0,
  }
}

function boolean(value: Boolean): Int {
  return match (value) {
    true => 1,
    false => 0,
  }
}

function direction(value: Direction): Int {
  return match (value) {
    Direction.Up => 1,
    0 => 2,
    _ => 0,
  }
}

function label(value: Label): Int {
  return match (value) {
    "primary" => 1,
    _ => 0,
  }
}
"#,
    );

    assert_no_domain_mismatch(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function choose(value: Maybe): Int {
  return match (value) {
    Maybe.Some(true) => 1,
    Maybe.Some(false) => 0,
    Maybe.None() => 2,
  }
}
"#,
    );
}

#[test]
fn keeps_unknown_union_open_guarded_and_dynamic_subjects_conservative() {
    assert_no_domain_mismatch(
        r#"


class Open {}

function unknownValue(value: unknown): Int {
  return match (value) {
    "value" => 1,
    _ => 0,
  }
}

function unionValue(value: Int | String): Int {
  return match (value) {
    "value" => 1,
    _ => 0,
  }
}

function openValue(value: Open): Int {
  return match (value) {
    "value" => 1,
    _ => 0,
  }
}

function optionalValue(value?: Int): Int {
  return match (value) {
    "value" => 1,
    _ => 0,
  }
}

function guarded(value: Int, ready: Boolean): Int {
  return match (value) {
    "not a number" if (ready) => 1,
    _ => 0,
  }
}

function dynamic(value: Int): Int {
  return match (value) {
    (candidate: String) => 1,
    _ => 0,
  }
}
"#,
    );
}
