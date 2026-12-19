use tsp::CheckPhase;

fn error_codes(source: &str) -> Vec<String> {
    tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .filter_map(|diagnostic| diagnostic.diagnostic.code)
        .collect()
}

fn resolve_codes(source: &str) -> Vec<String> {
    tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .filter_map(|diagnostic| diagnostic.diagnostic.code)
        .collect()
}

fn check_ok(source: &str) {
    let diagnostics = tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .collect::<Vec<_>>();
    assert!(
        diagnostics.is_empty(),
        "expected source to pass, diagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn rejects_duplicate_and_unreachable_match_arms() {
    let codes = error_codes("const value = match (input) { 1 => 1, 1 => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    check_ok("const value = match (input) { 1 => 1, 1.0 => 2, _ => 0 }");

    let codes = error_codes("const value = match (input) { (1 || 1) => 1, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { Result.None() => 0, Result.None() => 1, _ => 2 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { _ => 0, 1 => 1 }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));

    let codes = error_codes("const value = match (input) { binding => binding, _ => 0 }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));
}

#[test]
fn guarded_arms_do_not_make_later_arms_unreachable() {
    check_ok("const value = match (input) { 1 if (ready) => 1, 1 => 2, _ => 0 }");
    check_ok("const value = match (input) { _ if (ready) => 0, 1 => 1, _ => 2 }");
    check_ok(
        "const value = match (input) { (first: Int) if (ready) => first, (second: Int) => second, _ => 0 }",
    );
    check_ok(
        "const value = match (input) { [first, ...rest] if (ready) => 1, [1, 2] => 2, _ => 0 }",
    );
}

#[test]
fn rejects_duplicate_and_unreachable_type_match_arms() {
    let codes =
        error_codes("type Result<T> { return match (T) { 1 => Int, 1 => String, _ => never } }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("type Result<T> { return match (T) { _ => T, Int => never } }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));

    check_ok(
        "type Result<T> { return match (T) { _ if (T instanceof Int) => T, Int => never, _ => T } }",
    );
}

#[test]
fn rejects_duplicate_runtime_type_patterns_and_covers_runtime_literals() {
    let codes = error_codes(
        "const value = match (input) { (first: Int) => first, (second: Int) => second, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { (first: (Int)) => first, (second: Int) => second, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { (first: Array<Int>) => first, (second: Array<Int>) => second, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { ((first: Int) || (first: String)) => first, (second: Int) => second, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { ((1 || 2)) => 1, 2 => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    for literal in ["1", "1_000"] {
        let source = format!(
            "const value = match (input) {{ (first: Int) => first, {literal} => 1, _ => 0 }}"
        );
        let codes = error_codes(&source);
        assert!(
            codes.iter().any(|code| code == "duplicate-match-pattern"),
            "expected Int to cover {literal}: {codes:?}"
        );
    }

    let source = "const value = match (input) { (first: Float) => first, 1.0 => 1.0, _ => 0.0 }";
    let codes = error_codes(source);
    assert!(
        codes.iter().any(|code| code == "duplicate-match-pattern"),
        "expected Float to cover 1.0: {codes:?}"
    );

    for literal in ["NaN", "Infinity", "-Infinity"] {
        let source = format!(
            "function classify(input: Float): Float {{ return match (input) {{ (first: Float) => first, {literal} => 1.0, _ => 0.0 }} }}"
        );
        let codes = resolve_codes(&source);
        assert!(
            codes.iter().any(|code| code == "unreachable-match-arm"),
            "expected Float to cover {literal}: {codes:?}"
        );
    }

    for (literal_type, literal) in [("1", "1"), ("1.0", "1.0")] {
        let source = format!(
            "const value = match (input) {{ (first: {literal_type}) => first, {literal} => 1, _ => 0 }}"
        );
        let codes = error_codes(&source);
        assert!(
            codes.iter().any(|code| code == "duplicate-match-pattern"),
            "expected literal type {literal_type} to cover {literal}: {codes:?}"
        );
    }

    let codes = error_codes(
        r#"const value = match (input) { (text: String) => text, "value" => "value", _ => "" }"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    for literal in ["true", "false"] {
        let source = format!(
            "const value = match (input) {{ (flag: Boolean) => flag, {literal} => {literal}, _ => false }}"
        );
        let codes = error_codes(&source);
        assert!(
            codes.iter().any(|code| code == "duplicate-match-pattern"),
            "expected Boolean to cover {literal}: {codes:?}"
        );
    }

    let codes =
        error_codes("const value = match (input) { (value: Int) => value, 1 => 1, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { (value: Float) => value, 1.0 => 1.0, _ => 0.0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Direction {
  Up = 0,
  Down,
}

const value = match (input) {
  (direction: Direction) => direction,
  Direction.Up => 1,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  (maybe: Maybe) => maybe,
  Maybe.Some(1) => 1,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  (maybe: Maybe.Some) => maybe,
  Maybe.Some(1) => 1,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    check_ok(
        "const value = match (input) { 1 => 1, (first: Int) => first, (second: String) => second, _ => 0 }",
    );
    check_ok(
        r#"const value = match (input) { "value" => "value", (text: String) => text, _ => "" }"#,
    );
    check_ok("const value = match (input) { true => true, (flag: Boolean) => flag, _ => false }");
    check_ok(
        r#"
enum Direction {
  Up = 0,
  Down,
}

const value = match (input) {
  Direction.Up => 1,
  (direction: Direction) => direction,
  _ => 0,
}
"#,
    );
    check_ok(
        "const value = match (input) { (first: Int) => first, null => 0, undefined => 0, _ => 0 }",
    );
    check_ok("const value = match (input) { (first: unknown) => first, 1 => 1, _ => 0 }");
    check_ok("const value = match (input) { (first: Open) => first, 1 => 1, _ => 0 }");
}

#[test]
fn array_patterns_use_element_length_and_rest_containment() {
    let codes =
        error_codes("const value = match (input) { [first, second] => 1, [1, 2] => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { [first, ...rest] => 1, [1, 2, 3] => 2, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { [...rest] => 1, [] => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes =
        error_codes("const value = match (input) { [...rest] => 1, [1, 2, 3] => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { [...(rest: Int[])] => 1, [1, 2, 3] => 2, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { [...(rest: Int)] => 1, [1, 2, 3] => 2, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { [first, ...(rest: Int[])] => 1, [1, 2, 3] => 2, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes =
        error_codes("const value = match (input) { [_, _] => 1, [true, false] => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { [...[first, second]] => 1, [true, false] => 2, _ => 0 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    check_ok("const value = match (input) { [...(rest: String[])] => 1, [1] => 2, _ => 0 }");
    check_ok(r#"const value = match (input) { [...(rest: Int[])] => 1, [1, "a"] => 2, _ => 0 }"#);
    check_ok(
        "const value = match (input) { [...(first: unknown)] => 1, [...(second: unknown)] => 2, _ => 0 }",
    );
    check_ok(
        "const value = match (input) { [...(first: Open)] => 1, [...(second: Open)] => 2, _ => 0 }",
    );
    check_ok("const value = match (input) { [1, 2] => 1, [first, second] => 2, _ => 0 }");
    check_ok("const value = match (input) { [1] => 1, [first, second] => 2, _ => 0 }");
    check_ok("const value = match (input) { [first] => 1, [1, ...rest] => 2, _ => 0 }");
    check_ok("const value = match (input) { [1, 2] => 1, [1, 2, ...rest] => 2, _ => 0 }");
}

#[test]
fn enum_payload_patterns_use_payload_containment() {
    let codes = error_codes(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  Maybe.Some(_) => 1,
  Maybe.Some(1) => 2,
  Maybe.None() => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  Maybe.None => 1,
  Maybe.None() => 2,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  Maybe.Some((candidate: Int)) => 1,
  Maybe.Some((other: Int)) => 2,
  Maybe.None() => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    check_ok(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  Maybe.Some(1) => 1,
  Maybe.Some(_) => 2,
  Maybe.None() => 0,
}
"#,
    );
}

#[test]
fn nested_patterns_use_recursive_containment() {
    let codes = error_codes(
        r#"
enum Inner {
  A = 0,
  B,
}

enum Outer {
  Wrapped(value: Inner),
  Empty(),
}

const value = match (input) {
  Outer.Wrapped(Inner.A) => 1,
  Outer.Wrapped(Inner.A) => 2,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Inner {
  A = 0,
  B,
}

enum Outer {
  Wrapped(value: Inner),
  Empty(),
}

const value = match (input) {
  [Outer.Wrapped(_)] => 1,
  [Outer.Wrapped(Inner.A)] => 2,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        r#"
enum Inner {
  A = 0,
  B,
}

enum Outer {
  Wrapped(value: [Inner, Inner]),
  Empty(),
}

const value = match (input) {
  Outer.Wrapped([_, _]) => 1,
  Outer.Wrapped([Inner.A, Inner.B]) => 2,
  _ => 0,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));
}

#[test]
fn keeps_open_or_unknown_patterns_conservative() {
    check_ok("const value = match (input) { (first: Open) => first, 1 => 1, _ => 0 }");
    check_ok("const value = match (input) { [first, ...rest] => 1, _ => 0 }");
    check_ok(
        r#"
enum Maybe {
  Some(value: Int),
  None(),
}

const value = match (input) {
  Maybe.Some(1) => 1,
  Maybe.Some(_) => 2,
  Maybe.None() => 0,
}
"#,
    );
}

#[test]
fn rejects_unknown_enum_members_in_runtime_and_type_matches() {
    let codes = resolve_codes(
        r#"
enum Direction {
  Up = 0,
  Down = 1,
}

const value = match (direction) {
  Direction.Missing => 0,
  _ => 1,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "unknown-enum-member"));

    let codes = resolve_codes(
        r#"
enum Direction {
  Up = 0,
  Down = 1,
}

type Result {
  return match (Direction) {
    Direction.Missing => Int,
    _ => String,
  }
}
"#,
    );
    assert!(codes.iter().any(|code| code == "unknown-enum-member"));
}
