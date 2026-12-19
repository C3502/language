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

function take(value: Int): void {}
function pair(first: Int, second: String): void {}
function rest(...values: Int[]): void {}
function copyIterable(values: Iterable<Int>): Int[] {
  return [...values]
}
function forwardIterable(values: Iterable<Int>): void {
  rest(...values)
}

take(...[1])
pair(...[1, "one"])
rest(...[1, 2])

const numbers: Int[] = [1, 2]
const tuple: [Int, String] = [1, "one"]
const single: [Int] = [1]
const readonlyNumbers: readonly [Int] = [1]

take(...single)
pair(...tuple)
rest(...numbers)

const copiedNumbers: Int[] = [...numbers]
const copiedReadonlyNumbers: readonly Int[] = [...numbers]
const copiedLiteralNumbers: Int[] = [...[1, 2]]
const copiedTuple: [Int, String] = [...tuple]
const copiedLiteralTuple: [Int] = [...[1]]
const copiedReadonly: Int[] = [...readonlyNumbers]
const copiedString: String[] = [..."abc"]
"#,
    );
}

#[test]
fn rejects_incompatible_array_literal_spread_elements() {
    assert_code(
        r#"
const values: Int[] = [1, 2]
const copied: String[] = [...values]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const values: [Int] = [1]
const copied: String[] = [...values]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const values: readonly [Int] = [1]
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
const copied: Int[] = [..."abc"]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import type { Iterable } from "std/collections"

function copy(values: Iterable<Int>): String[] {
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
function take(value: Int): void {}
const args: [String] = ["x"]
take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Int): void {}
take(...["x"])
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Int): void {}
const args: readonly [String] = ["x"]
take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function pair(first: Int, second: String): void {}
const args: [String, Int] = ["x", 1]
pair(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function take(value: Int): void {}
const args: [] = []
take(...args)
"#,
        "argument-count",
    );
    assert_code(
        r#"
function take(value: Int): void {}
take(...[])
"#,
        "argument-count",
    );
    assert_code(
        r#"
function take(value: Int): void {}
const args: [Int, Int] = [1, 2]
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
  run(value: Int): void {}
}

const service = new Service()
const args: [String] = ["x"]
service.run(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
const callback: (value: Int) => void = (value: Int): void => {}
const args: [String] = ["x"]
callback(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Box {
  constructor(value: Int) {}
}

const args: [String] = ["x"]
new Box(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
namespace Tools {
  export function take(value: Int): void {}
}

const args: [String] = ["x"]
Tools.take(...args)
"#,
        "argument-type",
    );
    assert_code(
        r#"
interface Mapper {
  (value: Int): void
}

function accept(value: Int): void {}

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
const values: Int[] = []
none(...values)

function collect<T>(...values: T[]): T[] {
  return values
}
const collected: Int[] = collect(...values)
"#,
    );
    assert_code(
        r#"
function consume(...values: Int[]): void {}
const values: String[] = ["x"]
consume(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Service {
  run(...values: Int[]): void {}
}

const service = new Service()
const values: String[] = ["x"]
service.run(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
const callback: (...values: Int[]) => void = (...values: Int[]): void => {}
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
const collected: Int[] = collect<Int>(...values)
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
const collected: Int[] = tools.collect<Int>(...values)
"#,
        "argument-type",
    );
    assert_code(
        r#"
function collect<T extends Int>(...values: T[]): T[] {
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
function take(...values: Int[]): void {}
take(...1)
"#,
        "spread-type",
    );
    assert_code(
        r#"
const invalid: Int[] = [...1]
"#,
        "spread-type",
    );
}

#[test]
fn leaves_unknown_spread_operands_conservative() {
    resolve_ok(
        r#"
function take(...values: Int[]): void {}
const args: unknown = []
take(...args)
const inferred = [...args]
const numbers: Int[] = [...args]
const tuple: [Int] = [...args]
"#,
    );
    assert_code(
        r#"
const args: unknown = []
const values: Int[] = [...args, "x"]
"#,
        "initializer-type-mismatch",
    );
}
