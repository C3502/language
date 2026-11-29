use tsp::{check, CheckDiagnostic, CheckPhase};

fn diagnostics(source: &str) -> Vec<CheckDiagnostic> {
    check(source).diagnostics
}

fn resolve_ok(source: &str) {
    let diagnostics = diagnostics(source);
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
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn accepts_compatible_array_and_tuple_spreads() {
    resolve_ok(
        r#"
import type { Iterable } from "std/collections"

function take(value: Number): void {}
function pair(first: Number, second: String): void {}
function rest(...values: Number[]): void {}
function copyIterable(values: Iterable<Number>): Number[] {
  return [...values]
}
function forwardIterable(values: Iterable<Number>): void {
  rest(...values)
}

take(...[1])
pair(...[1, "one"])
rest(...[1, 2])

const numbers: Number[] = [1, 2]
const tuple: [Number, String] = [1, "one"]
const single: [Number] = [1]
const readonlyNumbers: readonly [Number] = [1]

take(...single)
pair(...tuple)
rest(...numbers)

const copiedNumbers: Number[] = [...numbers]
const copiedReadonlyNumbers: readonly Number[] = [...numbers]
const copiedLiteralNumbers: Number[] = [...[1, 2]]
const copiedTuple: [Number, String] = [...tuple]
const copiedLiteralTuple: [Number] = [...[1]]
const copiedReadonly: Number[] = [...readonlyNumbers]
const copiedString: String[] = [..."abc"]
"#,
    );
}

#[test]
fn rejects_incompatible_array_literal_spread_elements() {
    assert_code(
        r#"
const values: Number[] = [1, 2]
const copied: String[] = [...values]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const values: [Number] = [1]
const copied: String[] = [...values]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const values: readonly [Number] = [1]
const copied: String[] = [...values]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const copied: [String] = [...[1]]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const copied: Number[] = [..."abc"]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import type { Iterable } from "std/collections"

function copy(values: Iterable<Number>): String[] {
  return [...values]
}
"#,
        "return-type-mismatch",
    );
}

#[test]
fn checks_tuple_spread_arguments_by_position_and_count() {
    assert_code(
        r#"
function take(value: Number): void {}
const args: [String] = ["x"]
take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Number): void {}
take(...["x"])
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Number): void {}
const args: readonly [String] = ["x"]
take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function pair(first: Number, second: String): void {}
const args: [String, Number] = ["x", 1]
pair(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Number): void {}
const args: [] = []
take(...args)
"#,
        "argument-count",
    );
    assert_code(
        r#"
function take(value: Number): void {}
take(...[])
"#,
        "argument-count",
    );
    assert_code(
        r#"
function take(value: Number): void {}
const args: [Number, Number] = [1, 2]
take(...args)
"#,
        "argument-count",
    );
}

#[test]
fn checks_tuple_spreads_for_methods_function_values_and_constructors() {
    assert_code(
        r#"
class Service {
  run(value: Number): void {}
}

const service = new Service()
const args: [String] = ["x"]
service.run(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
const callback: (value: Number) => void = (value: Number): void => {}
const args: [String] = ["x"]
callback(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Box {
  constructor(value: Number) {}
}

const args: [String] = ["x"]
new Box(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
namespace Tools {
  export function take(value: Number): void {}
}

const args: [String] = ["x"]
Tools.take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
interface Mapper {
  (value: Number): void
}

function accept(value: Number): void {}

const mapper: Mapper = accept
const args: [String] = ["x"]
mapper(...args)
"#,
        "argument-type",
    );
}

#[test]
fn checks_array_spread_against_rest_parameters_conservatively() {
    resolve_ok(
        r#"
function none(): void {}
const values: Number[] = []
none(...values)

function collect<T>(...values: T[]): T[] {
  return values
}
const collected: Number[] = collect(...values)
"#,
    );
    assert_code(
        r#"
function consume(...values: Number[]): void {}
const values: String[] = ["x"]
consume(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Service {
  run(...values: Number[]): void {}
}

const service = new Service()
const values: String[] = ["x"]
service.run(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
const callback: (...values: Number[]) => void = (...values: Number[]): void => {}
const values: String[] = ["x"]
callback(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function collect<T>(...values: T[]): T[] {
  return values
}
const values: String[] = ["x"]
const collected: Number[] = collect<Number>(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Tools {
  collect<T>(...values: T[]): T[] {
    return values
  }
}

const tools = new Tools()
const values: String[] = ["x"]
const collected: Number[] = tools.collect<Number>(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function collect<T extends Number>(...values: T[]): T[] {
  return values
}
const values: String[] = ["x"]
collect(...values)
"#,
        "type-argument-constraint",
    );
}

#[test]
fn rejects_known_non_iterable_spread_operands() {
    assert_code(
        r#"
function take(...values: Number[]): void {}
take(...1)
"#,
        "spread-type",
    );
    assert_code(
        r#"
const invalid: Number[] = [...1]
"#,
        "spread-type",
    );
}

#[test]
fn leaves_unknown_spread_operands_conservative() {
    resolve_ok(
        r#"
function take(...values: Number[]): void {}
const args: unknown = []
take(...args)
const inferred = [...args]
const numbers: Number[] = [...args]
const tuple: [Number] = [...args]
"#,
    );
    assert_code(
        r#"
const args: unknown = []
const values: Number[] = [...args, "x"]
"#,
        "initializer-type-mismatch",
    );
}
