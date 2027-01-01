use tsp_diagnostics::render_all;
use tsp_sema::check_file;

fn has_code(source: &str, code: &str) -> bool {
    let result = check_file("/entry.tsp", source);
    result
        .all_diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some(code))
}

fn assert_clean(source: &str) {
    let result = check_file("/entry.tsp", source);
    let diagnostics = result.all_diagnostics();
    assert!(
        diagnostics.is_empty(),
        "{}\nSOURCE:\n{source}",
        render_all(&diagnostics, &result.analysis.sources)
    );
}

#[test]
fn forward_unannotated_function_calls_infer_return_types() {
    let source = r#"
const s: String = bucket(1);
function bucket(score: Int) {
  return match (score) {
    (0 || 1) => "low",
    (2 || 3) => "mid",
    _ => "high"
  };
}
"#;
    assert_clean(source);
    assert!(has_code(
        &source.replace("const s: String", "const n: Int"),
        "E3055"
    ));
    assert_clean(
        r#"
function outer(): String {
  const s: String = bucket(1);
  return s;
}
function bucket(score: Int) { return "low"; }
"#,
    );
}

#[test]
fn mutually_recursive_unannotated_functions_are_cycle_safe() {
    assert_clean(
        r#"
function a(n: Int) { return b(n); }
function b(n: Int) { return a(n); }
"#,
    );
}

#[test]
fn this_is_not_a_wildcard_nominal_type() {
    assert!(
        has_code("function f(x: this): String { return x; }", "E3055")
            || has_code("function f(x: this): String { return x; }", "E3055")
    );
    assert!(has_code(
        "function g(x: String): this { return x; }",
        "E3055"
    ));

    assert_clean(
        r#"
class Base {
  chain(): this { return this; }
}
class Derived extends Base {
  chain(): this { return super.chain(); }
}
"#,
    );
}

#[test]
fn this_defaults_are_instantiated_per_nominal() {
    assert_clean(
        r#"
import type { Comparable } from "std/operator";
let value: Int = 1;
function accept(value: Comparable<Int>): void {}
accept(value);
"#,
    );
    assert!(has_code(
        r#"
import type { Comparable } from "std/operator";
let value: Int = 1;
function accept(value: Comparable<String>): void {}
accept(value);
"#,
        "E3055"
    ));

    assert_clean(
        r#"
import type { Comparable } from "std/operator";
import { Ordering } from "std/operator";
class Score implements Comparable {
  compareTo(other: Score): Ordering { return Ordering.Equal; }
}
const score: Comparable<Score> = Score();
"#,
    );
    assert!(has_code(
        r#"
import type { Comparable } from "std/operator";
import { Ordering } from "std/operator";
class Score implements Comparable {
  compareTo(other: Score): Ordering { return Ordering.Equal; }
}
const score: Comparable<Int> = Score();
"#,
        "E3055"
    ));
}

#[test]
fn polymorphic_this_is_bound_at_the_concrete_implementation() {
    assert_clean(
        r#"
import type { Hashable } from "std/types";
class HashById implements Hashable {
  equals(operand: HashById): Boolean { return true; }
  hashCode(): Int { return 0; }
}
"#,
    );

    let bad_hash = r#"
import type { Hashable } from "std/types";
class BadHash implements Hashable {
  equals(operand: String): Boolean { return true; }
  hashCode(): Int { return 0; }
}
"#;
    assert!(
        has_code(bad_hash, "E3010") || has_code(bad_hash, "E3014"),
        "BadHash must not satisfy Hashable"
    );

    assert_clean(
        r#"
import type { Comparable } from "std/operator";
let value: Int = 1;
function acceptsInt(value: Comparable<Int>): void {}
acceptsInt(value);
"#,
    );
    assert!(has_code(
        r#"
import type { Comparable } from "std/operator";
let value: Int = 1;
function acceptsString(value: Comparable<String>): void {}
acceptsString(value);
"#,
        "E3055"
    ));
}

#[test]
fn or_pattern_bindings_are_unioned() {
    assert!(
        has_code(
            r#"
function f(value: Int | String): Int {
  return match (value) {
    ((x: Int) || (x: String)) => x.length
  };
}
"#,
            "E3043"
        ) || has_code(
            r#"
function f(value: Int | String): Int {
  return match (value) {
    ((x: Int) || (x: String)) => x.length
  };
}
"#,
            "E3043"
        )
    );
    assert_clean(
        r#"
function f(value: Int | String): Int {
  return match (value) {
    ((x: Int) || (x: Int)) => x + 1
  };
}
"#,
    );
}

#[test]
fn explicit_derived_constructors_must_establish_super_before_this() {
    assert!(has_code(
        "class Base { constructor() {} } class Bad extends Base { constructor() {} }",
        "E3073"
    ));
    assert!(has_code(
        "class Base { constructor() {} } class Bad extends Base { constructor() { return; } }",
        "E3073"
    ));
    assert!(has_code(
        "class Base { constructor() {} } class Bad extends Base { constructor() { this; super(); } }",
        "E3074"
    ));
    assert!(has_code(
        "class Base { constructor() {} } class Bad extends Base { constructor() { super(); super(); } }",
        "E3074"
    ));
    assert_clean(
        "class Base { constructor() {} } class Good extends Base { constructor(flag: Boolean) { if (flag) { super(); } else { super(); } } }",
    );
    assert_clean("class Base { constructor() {} } class Implicit extends Base {}");
}

#[test]
fn generic_callable_bodies_resolve_their_type_parameters() {
    assert_clean(
        r#"
function identity<T>(value: T): T { return identity<T>(value); }
class Box {
  method<T>(value: T): T { return this.method<T>(value); }
}
const arrow = <T>(value: T): T => value;
"#,
    );
}

#[test]
fn never_match_is_vacuously_exhaustive() {
    assert_clean(
        r#"
        function impossible(): never { return impossible(); }
const result = match (impossible()) {
  1 => 1
};
"#,
    );
}

#[test]
fn optional_chain_access_is_not_writable() {
    for source in ["c?.x = 1;", "c?.x++;", "(c?.x) = 1;", "xs?.[0] = 2;"] {
        assert!(
            has_code(source, "E3046"),
            "expected lvalue error for {source}"
        );
    }
}

#[test]
fn super_method_this_uses_the_derived_receiver() {
    let source = r#"
class Base {
  takes(other: this): Boolean { return true; }
}
class Derived extends Base {
  f(other: Base): Boolean { return super.takes(other); }
}
"#;
    assert!(has_code(source, "E3055"));
    assert_clean(
        r#"
class Base {
  takes(other: this): Boolean { return true; }
}
class Derived extends Base {
  f(): Boolean { return super.takes(this); }
}
"#,
    );
}

#[test]
fn array_destructuring_assignment_checks_nested_lvalues() {
    assert_clean(
        r#"
import type { Array } from "std/collections";
function f(rows: Array<Int>): Int {
  let a: Int;
  let b: Int;
  [a, b] = rows;
  return a + b;
}
"#,
    );
    assert!(has_code(
        r#"
import type { Array } from "std/collections";
function f(rows: Array<Int>): Int {
  const constVar: Int = 0;
  let b: Int;
  [constVar, b] = rows;
  return b;
}
"#,
        "E3046"
    ));
}

#[test]
fn casts_to_this_use_the_enclosing_class_receiver() {
    assert_clean(
        r#"
class Base {}
class Derived extends Base {
  cast(x: Base): Derived { return x as this; }
}
"#,
    );
}

#[test]
fn constrained_type_parameters_resolve_index_protocols() {
    assert_clean(
        r#"
import type { IndexReadable } from "std/operator";
function first<T extends IndexReadable<Int, String>>(value: T): String {
  return value[0];
}
"#,
    );
}

#[test]
fn tuple_rest_indexing_includes_suffix_fixed_elements() {
    assert!(has_code(
        r#"
import type { Array } from "std/collections";
function bad(value: [...Array<Int>, String]): Int {
  return value[1];
}
"#,
        "E3055"
    ));
}

#[test]
fn optional_parameters_forward_to_optional_callees() {
    assert_clean(
        r#"
export function main() {
  type A = typeof Int.parse
  const a: A = (text: String, radix?: Int) => {
    try {
      return Int.parse(text, radix)
    } catch (e) {
      return 0
    }
  }
  try {
    const _ = a("10")
  } catch (e) {
  }
}
"#,
    );
    assert!(has_code(
        r#"
export function main() {
  const _ = Int.parse("10", "bad")
}
"#,
        "E3055"
    ));
}
