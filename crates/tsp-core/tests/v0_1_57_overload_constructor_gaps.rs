use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {diagnostics:#?}"
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn mixed_generic_and_non_generic_overloads_do_not_mask_each_other() {
    assert_code(
        r#"
function convert(value: String): String {
  return value
}

function convert<T extends Number>(value: T): T {
  return value
}

convert(true)
"#,
        "argument-type",
    );

    resolve_ok(
        r#"
function convert(value: String): String {
  return value
}

function convert<T extends Number>(value: T): T {
  return value
}

const text: String = convert("value")
const count: Number = convert(1)
"#,
    );
}

#[test]
fn generic_overloads_infer_and_validate_independently() {
    resolve_ok(
        r#"
function convert<T extends Number>(value: T): T {
  return value
}

function convert<T extends String>(value: T, strict: Boolean): T {
  return value
}

const count: Number = convert(1)
const text: String = convert("value", true)
"#,
    );

    resolve_ok(
        r#"
function choose<T>(value: T): T {
  return value
}

function choose<T, U>(first: T, second: U): [T, U] {
  return [first, second]
}

const one: Number = choose(1)
const two: [Number, String] = choose<Number, String>(1, "value")
"#,
    );
}

#[test]
fn constructor_aliases_preserve_visibility_and_abstractness() {
    assert_code(
        r#"
class Secret {
  private constructor() {}
}

const Ctor = Secret
new Ctor()
"#,
        "inaccessible-constructor",
    );
    assert_code(
        r#"
class Secret {
  private constructor() {}
}

const Ctor = Secret
Ctor()
"#,
        "inaccessible-constructor",
    );
    assert_code(
        r#"
abstract class Base {}

const Ctor = Base
new Ctor()
"#,
        "abstract-class-instantiation",
    );
}

#[test]
fn generic_constructor_aliases_preserve_inference_and_constraints() {
    resolve_ok(
        r#"
class Box<T> {
  constructor(public value: T) {}
}

const Ctor = Box
const explicit: Box<Number> = new Ctor<Number>(1)
const inferred: Box<String> = new Ctor("value")
"#,
    );

    assert_code(
        r#"
class Box<T> {
  constructor(public value: T) {}
}

const Ctor = Box
const wrong: Box<Number> = new Ctor("value")
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
class Box<T extends Number> {
  constructor(public value: T) {}
}

const Ctor = Box
new Ctor<String>("value")
"#,
        "type-argument-constraint",
    );
}
