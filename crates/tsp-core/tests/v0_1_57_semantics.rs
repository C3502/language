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

fn assert_parse_error(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Parse
                && diagnostic.diagnostic.message.contains(expected)
        }),
        "expected parse error containing `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_arrow_block_and_expression_implicit_returns() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

const block = (): String => {
  "value"
}
const expression = (): Number => 1
const discarded = (): void => {
  1
}
const asyncBlock = async (): Promise<String> => {
  "value"
}
"#,
    );

    assert_code(
        r#"const block = (): String => { 1 }"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"const expression = (): String => 1"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
const asyncBlock = async (): Promise<String> => { 1 }
"#,
        "return-type-mismatch",
    );
}

#[test]
fn rejects_calls_on_values_with_known_non_callable_types() {
    for source in [
        "1()",
        "const value = 1\nvalue()",
        "const value = [1]\nvalue()",
        "class Box {}\nconst value = new Box()\nvalue()",
        "enum Result<T> { Ok(value: T) }\nconst value = Result.Ok(1)\nvalue()",
    ] {
        assert_code(source, "not-callable");
    }

    resolve_ok(
        r#"
class Box {}
new Box()
Box()

enum Result<T> { Ok(value: T) }
Result.Ok(1)

function callable(): void {}
callable()
"#,
    );
}

#[test]
fn rejects_function_prototype_rebinding_helpers() {
    for source in [
        "function run(): void {}\nrun.call(undefined)",
        "function run(): void {}\nrun.apply(undefined, [])",
        "function run(): void {}\nrun.bind(undefined)",
    ] {
        assert_code(source, "function-prototype-api");
    }
}

#[test]
fn accepts_only_one_binding_declarator_in_for_each_heads() {
    for source in [
        "for (let key, value in source) {}",
        "for (let key, value of source) {}",
    ] {
        assert_parse_error(source, "exactly one binding declarator");
    }

    assert!(
        tsp::parse("for (let index = 0, end = 1; index < end; index++) {}").is_ok(),
        "classic for loops must still allow multiple declarations"
    );
}

#[test]
fn normalizes_transparent_intersections_and_generic_constraints() {
    resolve_ok(
        r#"
import type { Intersection } from "std"
import { Transparent } from "std/ast"

interface Named {
  name: String
}

interface Aged {
  age: Number
}

@Transparent
interface Both<A, B> extends A, B {}

class User implements Named, Aged {
  name: String = ""
  age: Number = 1
}

const intersection: Intersection<Named, Aged> = new User()
const transparent: Both<Named, Aged> = new User()

class TransparentUser implements Both<Named, Aged> {
  name: String = ""
  age: Number = 1
}

const transparentImplemented: Both<Named, Aged> = new TransparentUser()
const intersectionImplemented: Intersection<Named, Aged> = new TransparentUser()

class Base {
  value: Number = 1
}

class Derived extends Base {
  extra: String = ""
}

const narrowed: Intersection<Derived, Base> = new Derived()
"#,
    );

    assert_code(
        r#"
import type { Intersection } from "std"

interface Named {
  name: String
}

interface Aged {
  age: Number
}

class NamedOnly implements Named {
  name: String = ""
}

const value: Intersection<Named, Aged> = new NamedOnly()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import type { Intersection } from "std"

class Base {
  value: Number = 1
}

class Derived extends Base {
  extra: String = ""
}

const value: Intersection<Derived, Base> = new Base()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import type { Intersection } from "std"

const value: Intersection<Number, String> = 1
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import { Transparent } from "std/ast"

interface Named {
  name: String
}

interface Aged {
  age: Number
}

@Transparent
interface Both<A, B> extends A, B {}

class NamedOnly implements Named {
  name: String = ""
}

const value: Both<Named, Aged> = new NamedOnly()
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import { Transparent } from "std/ast"

interface Named {
  name: String
}

interface Aged {
  age: Number
}

@Transparent
interface Both<A, B> extends A, B {}

class Invalid implements Both<Named, Number> {
  name: String = ""
}
"#,
        "implements-transparent-invalid",
    );
}
