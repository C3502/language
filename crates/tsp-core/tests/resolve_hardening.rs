use tsp::resolve_source;

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn resolve_error_messages(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let messages = resolve_error_messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn rejects_prototype_access_at_the_value_level() {
    for source in [
        "class Box {}\nBox.prototype",
        "class Box {}\nBox.prototype.value",
        "const value = 1\nvalue.__proto__",
        "Object.prototype",
        "Function.prototype",
        "const value = [1]\nvalue[\"prototype\"]",
        "const value = [1]\nvalue[\"__proto__\"]",
    ] {
        assert_resolve_error_contains(source, "prototype access");
    }

    resolve_ok(
        r#"
interface Constructor<T> {
  new (value: Number): T
  readonly prototype: T
}
"#,
    );
}

#[test]
fn tracks_constructible_values_without_rejecting_unknowns() {
    assert_resolve_error_contains(
        r#"
function ordinary(): Number {
  return 1
}
new ordinary()
"#,
        "ordinary functions are not constructors",
    );
    assert_resolve_error_contains(
        r#"
function ordinary(): Number {
  return 1
}
new ordinary
"#,
        "ordinary functions are not constructors",
    );

    resolve_ok(
        r#"
import { Error } from "std"

function ordinary(): Number {
  return 1
}
ordinary()

class Box {}
new Box()
new Box

import { External } from "./external"
new External()
new Error("boom")
"#,
    );

    assert_resolve_error_contains(
        r#"
interface Factory {
  new (): Number
}
new Factory()
"#,
        "cannot find name `Factory`",
    );
}

#[test]
fn checks_constructibility_for_parenthesized_and_conditional_callees() {
    for source in [
        "const value = new (() => 1)()",
        "const value = new (true ? (() => 1) : (() => 2))()",
        "function getValue(): unknown { return 1 }\nconst value = new (getValue())()",
    ] {
        assert_resolve_error_contains(source, "construct signature");
    }

    resolve_ok(
        r#"
class Box {
  constructor(value: Number) {}
}
function pick(): typeof Box { return Box }
const Callable = Box
new (Callable)(1)
new (true ? Box : Box)(1)
const value: Box = new (pick())(1)
"#,
    );
}

#[test]
fn rejects_type_parameters_as_value_calls_and_constructors() {
    for source in [
        "function make<T>(): T { return new T() }",
        "function make<T>(): T { return new T }",
        "function make<T>(): void { T() }",
        "class Box<T> { make(): T { return new T() } }",
        "class Box { make<T>(): T { return new T() } }",
        "class Box { constructor<T>() { new T() } }",
        "const make = <T>() => new T()",
        r#"
import type { ClassDeclaration } from "std/ast"

macro build<T>(declaration: ClassDeclaration): ClassDeclaration {
  new T()
  return declaration
}
"#,
        "interface Factory<T> { make(): T { return new T() } }",
    ] {
        assert_resolve_error_contains(source, "type parameter `T`");
    }

    resolve_ok(
        r#"
class Box<T> {
  value: T

  constructor(value: T) {
    this.value = value
  }
}

function identity<T>(value: T): T {
  return value
}

new Box<Number>(1)
identity<Number>(1)
"#,
    );
}

#[test]
fn resolves_catch_or_pattern_bindings_and_guards() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

class ErrA extends Error {}
class ErrB extends Error {}
class ErrC extends Error {}

async function run() {
  try {
    await Promise.reject(new Error("boom"))
  } catch ((error: Error) || (error: ErrA)) if (error) {
    error
  } catch ((error: ErrB) || (error: ErrC)) {
    error
  } finally {
    Number("2")
  }
}
"#,
    );

    assert_resolve_error_contains(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

class ErrA extends Error {}

async function run() {
  try {
    await Promise.reject(new Error("boom"))
  } catch ((error: Error) || (error: ErrA)) if (missing) {
    error
  }
}
"#,
        "cannot find name `missing`",
    );
}

#[test]
fn enforces_declaration_before_access_while_preserving_function_hoisting() {
    for source in [
        "value\nlet value = 1",
        "value\nconst value = 1",
        "using resource = resource",
        "Box\nclass Box {}",
        "Direction\nenum Direction { A = 0 }",
        "Imported\nimport { Imported } from \"./module\"",
        "{\n  value\n  let value = 1\n}",
        "function read(): Number {\n  value\n  let value = 1\n  return value\n}",
        "let value = 1\n{\n  value\n  let value = 2\n}",
    ] {
        assert_resolve_error_contains(source, "before its declaration");
    }

    resolve_ok(
        r#"
readLater()

function readLater(): Number {
  return helper()
}

function helper(): Number {
  return value
}

let value = 1
"#,
    );
}

#[test]
fn detects_equivalent_function_and_constructor_overloads() {
    assert_resolve_error_contains(
        r#"
function convert(value: Number): Number {
  return value
}

function convert(value: Number): String {
  return ""
}
"#,
        "duplicate function overload `convert`",
    );

    assert_resolve_error_contains(
        r#"
function convert(value: (Number)): Number {
  return value
}

function convert(value: Number): String {
  return ""
}
"#,
        "duplicate function overload `convert`",
    );

    assert_resolve_error_contains(
        r#"
class Box {
  constructor(value: Number) {}
  constructor(value: Number) {}
}
"#,
        "duplicate constructor",
    );

    resolve_ok(
        r#"
function convert(value: Number): Number {
  return value
}

function convert(value: String): String {
  return value
}

function optional(value?: Number): void {}
function optional(value: Number): void {}

function rest(...values: Number[]): void {}
function rest(values: Number[]): void {}

class Box {
  constructor(value: Number) {}
  constructor(value: String) {}

  convert(value: Number): Number {
    return value
  }

  convert(value: String): String {
    return value
  }
}

{
  function convert(value: Number): Number {
    return value
  }
}
"#,
    );
}
