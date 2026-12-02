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

#[test]
fn open_runtime_subjects_require_proven_coverage() {
    for (subject, pattern) in [
        ("value", "(n: Number)"),
        ("value: unknown", "(n: Number)"),
        ("value: T", "(n: Number)"),
        ("value: Base", "(child: Child)"),
        ("value: Box<T>", "(box: Box<Number>)"),
        ("value: Number[]", "[item]"),
    ] {
        let source = format!(
            "class Base {{}} class Child extends Base {{}} class Box<T> {{}}\n\
             function f<T>({subject}): Number {{ return match (value) {{ {pattern} => 0 }} }}"
        );
        assert_non_exhaustive(&source, "exhaustive");
    }

    resolve_ok(
        r#"
class Base {}
class Box<T> {}
function widened<T>(value: Box<T>): Number { return match (value) { (x: Object) => 0 } }
function same(value: Base): Number { return match (value) { (x: Base) => 0 } }
function generic<T>(value: Box<T>): Number { return match (value) { (x: Box<T>) => 0 } }
function bound(value): Number { return match (value) { rest => 0 } }
function array(value: Number[]): Number { return match (value) { [...rest] => 0 } }
"#,
    );
    assert_non_exhaustive(
        "class Pair<A,B> {} function swap<A,B>(v: Pair<A,B>): Number { return match(v) { (p: Pair<B,A>) => 0 } }",
        "exhaustive",
    );
}

#[test]
fn recursive_patterns_require_the_right_tag_and_all_its_fields() {
    let declarations =
        "enum Inner { Item(flag: Boolean) } enum Outer { Wrap(inner: Inner), Empty() }";
    let source = |arms: &str| {
        format!(
        "{declarations}\nfunction f(value: Outer): Number {{ return match (value) {{ {arms} }} }}"
    )
    };
    assert_non_exhaustive(&source("Outer.Wrap(_) => 1"), "Outer.Empty");
    assert_non_exhaustive(
        &source("Outer.Wrap(Inner.Item(true)) => 1, Outer.Empty() => 0"),
        "false",
    );
    resolve_ok(&source(
        "Outer.Wrap(Inner.Item(true)) => 1, Outer.Wrap(Inner.Item(false)) => 2, Outer.Empty() => 0",
    ));
    assert_non_exhaustive(
        "function f(flag: Boolean): Number { return match (flag) { [_] => 1 } }",
        "false",
    );
}

#[test]
fn typed_coverage_respects_guards_and_arm_order() {
    let source = |arms: &str| {
        format!(
        "class Box {{}}\nfunction f(value: Box, ready: Boolean): Number {{ return match (value) {{ {arms} }} }}"
    )
    };
    assert_non_exhaustive(&source("(box: Box) if (ready) => 0"), "Box");
    resolve_ok(&source("(box: Box) if (ready) => 0, rest => 1"));
    let diagnostics = check(&source("(box: Box) => 0, _ if (ready) => 1")).diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code(), "unreachable-match-arm");
}

#[test]
fn array_lengths_and_nested_tuple_patterns_keep_their_structure() {
    resolve_ok("function f(items: Number[]): Number { return match (items) { [] => 0, [_, ...rest] => 1 } }");
    assert_non_exhaustive(
        "function f(items: Number[]): Number { return match (items) { [] => 0 } }",
        "exhaustive",
    );
    assert_non_exhaustive("enum Item { Data(flag: Boolean) } function f(pair: [Item]): Number { return match (pair) { [Item.Data(true)] => 1 } }", "false");
    resolve_ok("enum Item { Data(flag: Boolean) } function f(pair: [Item]): Number { return match (pair) { [Item.Data(true)] => 1, [Item.Data(false)] => 0 } }");
}
