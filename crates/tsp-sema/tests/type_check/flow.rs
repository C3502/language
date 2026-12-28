use super::common::*;

#[test]
fn flow_narrows_instanceof_in_if_and_else() {
    check_clean(
        r#"
class C {}
function f(x: C | Int): Int {
  if (x instanceof C) { let y: C = x; return 0; }
  else { let z: Int = x; return z; }
}
"#,
    );
    check_with_error(
        r#"
class C {}
function f(x: C | Int): Int {
  if (x instanceof C) { let y: C = x; return 0; }
  else { let bad: C = x; return 0; }
}
"#,
        "E3055",
    );
}

#[test]
fn flow_narrows_nullish_and_negation() {
    check_clean(
        r#"
function f(x: Int | null, u: Int | undefined): Int {
  if (x != null) { let a: Int = x; }
  if (!(x == null)) { let b: Int = x; }
  if (u != undefined) { let c: Int = u; }
  if (x == null) { return 0; }
  let d: Int = x;
  return d;
}
"#,
    );
}

#[test]
fn flow_narrows_boolean_compounds_and_ternary() {
    check_clean(
        r#"
class C { length: Int = 1; }
function f(x: C | null): Int {
  if (x != null && x instanceof C) { let a: C = x; return a.length; }
  const y: Int = x != null ? x.length : 0;
  if (x == null || x instanceof C) { return 1; }
  return y;
}
"#,
    );
}

#[test]
fn flow_invalidates_narrowing_after_assignment() {
    check_clean(
        r#"
class C {}
function f(x: C | Int): C {
  if (x instanceof C) {
    x = 1;
    let a: C | Int = x;
    return new C();
  }
  return new C();
}
"#,
    );
}

#[test]
fn flow_narrows_match_scrutinee_and_or_patterns() {
    check_clean(
        r#"
function f(x: Int | String): Int {
  match (x) {
    (n: Int) => { let y: Int = x; return y; },
    (s: String) => { let z: String = x; return 0; }
  }
  return 0;
}
function g(x: Int | String): Int {
  match (x) {
    ((n: Int) || (s: String)) => { if (x instanceof Int) { return 1; } return 0; }
  }
  return 0;
}
"#,
    );
}

#[test]
fn flow_checks_rhs_of_and_under_left_narrowing() {
    check_clean(
        r#"
function f(x: String | null): Int {
  if (x != null && x.length > 0) { return x.length; }
  return 0;
}
"#,
    );
}

#[test]
fn flow_or_else_excludes_both_alternatives() {
    check_clean(
        r#"
class C {}
function f(x: C | Int | null): Int {
  if (x == null || x instanceof C) { return 1; }
  let n: Int = x;
  return n;
}
"#,
    );
}
