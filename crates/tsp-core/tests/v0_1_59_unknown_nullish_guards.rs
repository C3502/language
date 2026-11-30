use tsp::{check, CheckPhase};

fn assert_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    let actual = result
        .diagnostics
        .iter()
        .map(|entry| (entry.phase, entry.code()))
        .collect::<Vec<_>>();
    let expected = expected
        .iter()
        .map(|code| (CheckPhase::Resolve, *code))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{source}\n{:#?}", result.diagnostics);
}

#[test]
fn rejects_unknown_receivers_including_optional_access_and_writes() {
    for expression in [
        "x.missing",
        "x[0]",
        "x(1)",
        "x?.missing",
        "x?.[0]",
        "x?.(1)",
        "x.missing = 1",
        "x[0] = 1",
        "source().missing",
        "box.value(1)",
    ] {
        assert_codes(
            &format!(
                "type Input = unknown\nclass Box {{ value: Input = 1 }}\n\
                 declare function source(): Input\n\
                 function read(x: Input, box: Box): void {{ {expression} }}"
            ),
            &["unknown-access"],
        );
    }
}

#[test]
fn narrows_each_branch_and_preserves_the_other_nullish_member() {
    assert_codes(
        r#"
import type { Nullish } from "std"
class Box { n: Number = 1 }
function read(b?: Box): Number {
  if (b !== undefined) { return b.n }
  return 0
}
function reversed(b: Nullish<Box>): Number {
  if ((null) == b || undefined === b) { return 0 }
  return b.n
}
function partial(b: Nullish<Box>): void {
  if (b != null) { b.n }
  if (b != undefined) { b.n }
  if (b !== undefined && b !== null) { b.n }
}
function equality(b?: Box): void {
  if (b === undefined) { const absent: undefined = b }
  else { b.n }
  b.n
}
"#,
        &["nullish-access"; 3],
    );
}

#[test]
fn narrows_literal_unions_and_boolean_conditions_in_each_branch() {
    assert_codes(
        r#"
import { Union } from "std"

function literals(value: Union<"a", "b">): void {
  if (value == "a") {
    const a: "a" = value
  } else {
    const b: "b" = value
  }
  if (value != "a") {
    const b: "b" = value
  } else {
    const a: "a" = value
  }
}

function booleans(value: Boolean): void {
  if (value) {
    const present: true = value
  } else {
    const absent: false = value
  }
  if (!value) {
    const absent: false = value
  } else {
    const present: true = value
  }
  if (value === false) {
    const absent: false = value
  } else {
    const present: true = value
  }
}
"#,
        &[],
    );
}

#[test]
fn assignments_use_the_declared_type_and_invalidate_only_the_written_binding() {
    assert_codes(
        r#"
class Box { n: Number = 1 }
function mutate(flag: Boolean, b?: Box): void {
  if (b === undefined) { return }
  { let b: Number = 1; b = 2 }
  b.n
  if (flag) { b = undefined }
  else { b.n }
  b.n
}
function destructure(b?: Box): void {
  if (b !== undefined) {
    const replacement: [undefined] = [undefined];
    [b] = replacement
    b.n
  }
}
function rhs(b?: Box): void {
  if (b !== undefined) {
    b = b.n
  }
}
"#,
        &[
            "nullish-access",
            "nullish-access",
            "assignment-type-mismatch",
        ],
    );
}

#[test]
fn guards_work_for_indices_calls_and_short_circuit_reads() {
    assert_codes(
        r#"
interface Predicate { (): Boolean }
function first(items?: Number[]): Number {
  return items === undefined ? 0 : items[0]
}
function pick(value?: Number): Number {
  return value === undefined ? 0 : value
}
function test(predicate?: Predicate): Boolean {
  return predicate !== undefined && predicate()
}
function optional(x: unknown): void {
  if (x !== null && x !== undefined) { x.missing }
}
"#,
        &["unknown-access"],
    );
}

#[test]
fn instanceof_exposes_only_members_of_the_guarded_type() {
    assert_codes(
        "class C { n: Number = 1 }; function f(x: unknown): Number { if (x instanceof C) { return x.n }; return 0 }",
        &[],
    );
    assert_codes(
        "class C { n: Number = 1 }; function f(x: unknown) { if (!(x instanceof C)) { x.n } }",
        &["unknown-access"],
    );
}

#[test]
fn definite_optional_writes_reach_only_their_continuing_paths() {
    for body in [
        "c = new C(); return c.n",
        "if (c === undefined) { c = new C() }; return c.n",
        "while (c === undefined) { c = new C() }; return c.n",
    ] {
        assert_codes(
            &format!("class C {{ n: Number = 1 }}; function f(c?: C): Number {{ {body} }}"),
            &[],
        );
    }
    for body in [
        "if (flag) { c = new C() }; return c.n",
        "while (c === undefined) { if (flag) { break }; c = new C() }; return c.n",
    ] {
        assert_codes(
            &format!("class C {{ n: Number = 1 }}; function f(flag: Boolean, c?: C): Number {{ {body} }}"),
            &["nullish-access"],
        );
    }
}

#[test]
fn immediate_arrow_writes_invalidate_only_the_captured_binding() {
    for (call, codes) in [
        ("(() => { c = undefined })()", &["nullish-access"][..]),
        (
            "(() => { (() => { c = undefined })() })()",
            &["nullish-access"][..],
        ),
        ("(() => { return 1 })()", &[][..]),
        (
            "(() => { let c: undefined = undefined; c = undefined })()",
            &[][..],
        ),
        ("const deferred = () => { c = undefined }", &[][..]),
        (
            "(() => { const deferred = () => { c = undefined } })()",
            &[][..],
        ),
    ] {
        assert_codes(
            &format!("class C {{ n = 1 }}; function f(c?: C) {{ if(c !== undefined) {{ {call}; c.n }} }}"),
            codes,
        );
    }
}
