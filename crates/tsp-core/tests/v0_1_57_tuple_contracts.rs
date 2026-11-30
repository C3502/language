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

fn assert_resolve_codes(source: &str, expected: &[&str]) {
    let diagnostics = check(source).diagnostics;
    let actual = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| diagnostic.code())
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{source}\n{diagnostics:?}");
}

fn assert_non_exhaustive(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some("non-exhaustive-match")
        }),
        "expected a non-exhaustive tuple match for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn tuples_have_fixed_length_and_no_length_changing_mutators() {
    assert_resolve_codes(
        r#"
function mutate(tuple: [Number, Number]): void {
  tuple.length = 1
  tuple.push(3)
  tuple.pop()
  tuple.shift()
  tuple.unshift(0)
  tuple.splice(0, 1)
  tuple.length += 1
  tuple["length"]++
  const length: Number = tuple.length
  tuple[0] = 3
}
"#,
        &[
            "readonly-assignment",
            "member-not-found",
            "member-not-found",
            "member-not-found",
            "member-not-found",
            "member-not-found",
            "readonly-assignment",
            "readonly-assignment",
        ],
    );
}

#[test]
fn tuple_bracket_members_keep_fixed_length_contracts() {
    assert_resolve_codes(
        r#"
function mutate(tuple: [Number]): void {
  const length: Number = tuple["length"]
  tuple["length"] = 2
  tuple["push"](3)
}
"#,
        &["readonly-assignment", "member-not-found"],
    );
}

#[test]
fn readonly_tuples_reject_member_and_index_writes() {
    assert_resolve_codes(
        r#"
function mutate(tuple: readonly [Number]): void {
  tuple.length = 1
  tuple.push(3)
  tuple[0] = 2
}
"#,
        &[
            "readonly-assignment",
            "member-not-found",
            "operator-protocol",
        ],
    );
}

#[test]
fn tuple_literal_and_or_patterns_cover_finite_product_domains() {
    resolve_ok(
        r#"
import { Union } from "std"

function exact(value: [1, "a"]): Number {
  return match (value) {
    [1, "a"] => 1,
  }
}

function finite(value: [Union<1, 2>, Union<"a", "b">]): Number {
  return match (value) {
    [1, "a"] => 1,
    [1, "b"] => 2,
    [2, "a"] => 3,
    [2, "b"] => 4,
  }
}

function alternatives(value: [Union<1, 2>, Union<"a", "b">]): Number {
  return match (value) {
    [(1 || 2), ("a" || "b")] => 1,
  }
}

function booleans(value: [Boolean, Union<1, 2>]): Number {
  return match (value) {
    [true, 1] => 1,
    [true, 2] => 2,
    [false, _] => 3,
  }
}

function catchAll(value: [Number, String]): Number {
  return match (value) {
    [_, _] => 1,
  }
}

function typePatterns(value: [Number, String]): Number {
  return match (value) {
    [(number: Number), (text: String)] => 1,
  }
}

function primitiveUnion(value: [Union<Number, String>, Boolean]): Number {
  return match (value) {
    [(number: Number), true] => 1,
    [(number: Number), false] => 2,
    [(text: String), _] => 3,
  }
}
"#,
    );
}

#[test]
fn tuple_literal_patterns_do_not_disable_open_product_exhaustiveness() {
    assert_non_exhaustive(
        r#"
function open(value: [Number, String]): Number {
  return match (value) {
    [1, "a"] => 1,
  }
}
"#,
    );
}

#[test]
fn finite_tuple_products_report_missing_literal_combinations() {
    assert_non_exhaustive(
        r#"
import { Union } from "std"

function missing(value: [Union<1, 2>, Union<"a", "b">]): Number {
  return match (value) {
    [1, "a"] => 1,
    [1, "b"] => 2,
    [2, "a"] => 3,
  }
}
"#,
    );
}
