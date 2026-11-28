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

#[test]
fn checks_function_declarations_and_arrows_against_function_types() {
    resolve_ok(
        r#"
function format(value: Number): String {
  return String(value)
}

const fromDeclaration: (value: Number) => String = format
const fromArrow: (value: Number) => String = (value: Number) => String(value)
const identity: (value: String) => String = (value: String) => value
"#,
    );

    assert_code(
        r#"
function invalid(value: Number): Number {
  return value
}

const formatter: (value: Number) => String = invalid
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_calls_through_function_typed_variables() {
    resolve_ok(
        r#"
const parse: (text: String) => Number = (text: String) => Number(text)
const parsed: Number = parse("1")
"#,
    );
}

#[test]
fn checks_function_typed_call_arity() {
    assert_code(
        r#"
const parse: (text: String) => Number = (text: String) => Number(text)
parse()
"#,
        "argument-count",
    );
    assert_code(
        r#"
const parse: (text: String) => Number = (text: String) => Number(text)
parse("1", "2")
"#,
        "argument-count",
    );
}

#[test]
fn checks_function_typed_call_argument_types() {
    assert_code(
        r#"
const parse: (text: String) => Number = (text: String) => Number(text)
parse(1)
"#,
        "argument-type",
    );
}

#[test]
fn checks_functions_returning_function_values() {
    resolve_ok(
        r#"
function createFormatter(): (value: Number) => String {
  return (value: Number) => String(value)
}

const formatter = createFormatter()
const text: String = formatter(1)
"#,
    );

    assert_code(
        r#"
function createFormatter(): (value: Number) => String {
  return (value: Number) => value
}
"#,
        "return-type-mismatch",
    );
}

#[test]
fn checks_async_function_values_as_promises() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

async function loadNumber(): Promise<Number> {
  return 1
}

const fromDeclaration: () => Promise<Number> = loadNumber
"#,
    );

    assert_code(
        r#"
import { Promise } from "std/async"

async function loadNumber(): Promise<Number> {
  return 1
}

const loadText: () => Promise<String> = loadNumber
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_async_arrow_values_as_promises() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

const loadNumber: () => Promise<Number> = async () => 1
"#,
    );

    assert_code(
        r#"
import { Promise } from "std/async"

const loadNumber: () => Promise<Number> = async () => "one"
"#,
        "return-type-mismatch",
    );
}

#[test]
fn checks_explicit_contextual_callback_parameter_types() {
    resolve_ok(
        r#"
function visit(callback: (value: Number) => String): void {}

visit((value: Number) => String(value))
"#,
    );

    assert_code(
        r#"
function visit(callback: (value: Number) => String): void {}

visit((value: String) => value)
"#,
        "argument-type",
    );
}

#[test]
fn infers_contextual_callback_parameter_types() {
    assert_code(
        r#"
function visit(callback: (value: Number) => String): void {}

visit((value) => {
  const text: String = value
  return text
})
"#,
        "initializer-type-mismatch",
    );
}
