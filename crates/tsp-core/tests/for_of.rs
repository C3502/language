use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| diagnostic.diagnostic.to_string())
        .collect()
}

fn resolve_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics.join("; ")
    );
}

fn assert_message(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|message| message.contains(expected)),
        "expected diagnostic containing `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn infers_for_of_elements_from_arrays_tuples_strings_and_iterables() {
    resolve_ok(
        r#"
import { Array } from "std/collections"
import type { Iterable } from "std/collections"

function fromArray(values: Array<Number>): Number {
  for (const value of values) {
    return value
  }
  return 0
}

function fromTuple(values: [Number, Number]): void {
  for (const value of values) {
    const number: Number = value
  }
}

function fromString(value: String): void {
  for (const character of value) {
    const text: String = character
  }
}

function fromIterable(values: Iterable<Number>): Number {
  for (const value of values) {
    return value
  }
  return 0
}
"#,
    );
}

#[test]
fn rejects_known_non_iterable_sources_and_wrong_element_uses() {
    assert_message(
        r#"
const value: Number = 1
for (const item of value) {}
"#,
        "for...of requires a value implementing Iterable or Iterator",
    );

    assert_message(
        r#"
import { Array } from "std/collections"

function read(values: Array<Number>): void {
  for (const value of values) {
    const wrong: String = value
  }
}
"#,
        "initializer expects `String`, but received `Number`",
    );
}

#[test]
fn awaits_promises_produced_by_for_await_of() {
    resolve_ok(
        r#"
import { Array } from "std/collections"
import { Promise } from "std/async"

async function sum(values: Array<Promise<Number>>): Promise<Number> {
  let total = 0
  for await (const value of values) {
    total += value
  }
  return total
}
"#,
    );
}

#[test]
fn rejects_direct_iterators_without_iterable_contract() {
    assert_message(
        r#"
import type { Iterator } from "std/collections"

function read(iterator: Iterator<Number>): void {
  for (const value of iterator) {}
}
"#,
        "for...of requires a value implementing Iterable",
    );
}
