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
fn infers_from_interfaces_receivers_callbacks_rest_spreads_and_unions() {
    resolve_ok(
        r#"
import { Array } from "std/collections"

interface Box<T> {
  value: T
}

class Base {}
class Derived extends Base {}

class NumberBox implements Box<Number> {
  value: Number = 1
}

class Container<T> {
  value: T

  constructor(value: T) {
    this.value = value
  }

  get(): T {
    return this.value
  }
}

function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

function unwrap<T>(box: Box<T>): T {
  return box.value
}

function invoke<T>(callback: () => T): T {
  return callback()
}

function collect<T>(...values: T[]): T[] {
  return values
}

function identity<T>(value: T): T {
  return value
}

const explicit: [Number, Number] = pair<Number>(1, 2)
const inferred: [Number, Number] = pair(1, 2)

const box: Box<Number> = new NumberBox()
const boxed: Number = unwrap(box)

const container = new Container<Number>(1)
const contained: Number = container.get()

const callback: String = invoke(() => "value")
const rest: Number[] = collect(1, 2)
const empty: Array<never> = collect()

const arguments: [Number, Number] = [1, 2]
const spread: Number[] = collect(...arguments)

const related = [new Base(), new Derived()]
const base: Base = identity(related[0])
"#,
    );
}

#[test]
fn rejects_conflicting_inferred_and_invalid_constructor_arguments() {
    assert_code(
        r#"
function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

pair(1, "text")
"#,
        "generic-inference",
    );
    assert_code(
        r#"
class Box<T extends Number> {
  constructor(value: T) {}
}

new Box("text")
"#,
        "type-argument-constraint",
    );
    assert_code(
        r#"
function collect<T>(...values: T[]): T[] {
  return values
}

collect(1, "text")
"#,
        "generic-inference",
    );
    assert_code(
        r#"
function collect<T>(...values: T[]): T[] {
  return values
}

const values: [Number, String] = [1, "text"]
collect(...values)
"#,
        "generic-inference",
    );
}

#[test]
fn honors_explicit_type_arguments_and_rejects_incompatible_arguments() {
    resolve_ok(
        r#"
function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

const values: [Number, Number] = pair<Number>(1, 2)
"#,
    );

    assert_code(
        r#"
function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

pair<String>(1, "text")
"#,
        "argument-type",
    );
    assert_code(
        r#"
function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

const wrong: [String, String] = pair(1, 2)
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn widens_inferred_generic_arguments_and_infers_through_implemented_interfaces() {
    resolve_ok(
        r#"
interface Box<T> {
  value: T
}

class Base {}
class Derived extends Base {}

class NumberBox implements Box<Number> {
  value: Number = 1
}

function pair<T>(first: T, second: T): [T, T] {
  return [first, second]
}

function unwrap<T>(box: Box<T>): T {
  return box.value
}

const related: [Base, Base] = pair(new Base(), new Derived())
const unboxed: Number = unwrap(new NumberBox())
"#,
    );

    assert_code(
        r#"
interface Box<T> {
  value: T
}

class StringBox implements Box<String> {
  value: String = "one"
}

function unwrap<T>(box: Box<T>): T {
  return box.value
}

const wrong: Number = unwrap(new StringBox())
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn infers_callback_generics_from_earlier_arguments() {
    resolve_ok(
        r#"
function map<T, R>(value: T, callback: (value: T) => R): R {
  return callback(value)
}

const text: Number = map(1, (value) => value + 1)
"#,
    );
}

#[test]
fn infers_generic_returns_from_contextual_expected_types() {
    resolve_ok(
        r#"
import { Union } from "std"

interface Box<T> {
  value: T
}

function make<T>(): T[] {
  return []
}

function makeValue<T>(): T {
  return null as T
}

function makeBox<T>(): Box<T> {
  return [] as unknown as Box<T>
}

function consume(values: Number[]): void {}

class Factory {
  make<T>(): T[] {
    return []
  }
}

const values: Number[] = make()
const box: Box<Number> = makeBox()
const callback: () => Number[] = () => make()
const methodValues: Number[] = new Factory().make()
const parenthesized: Number[] = (make())
const union: Union<Number, String> = makeValue()

let assigned: Number[] = []
assigned = make()

consume(make())

function makeStrings(): String[] {
  return make()
}
"#,
    );
}

#[test]
fn validates_contextual_inference_constraints_defaults_and_explicit_arguments() {
    resolve_ok(
        r#"
function explicit<T>(): T[] {
  return []
}

function defaulted<T extends Number = Number>(): T[] {
  return []
}

function pair<T, U = String>(first: T, second: U): [T, U] {
  return [first, second]
}

function defaultTail<T, U = String>(): [T, U] {
  return [] as unknown as [T, U]
}

function inferred<T = String>(value: T): T {
  return value
}

const explicitNumber: Number[] = explicit<Number>()
const defaultNumber: Number[] = defaulted()
const defaultPair: [Number, String] = pair<Number>(1, "value")
const explicitWithDefaultedTail: [Number, String] = defaultTail<Number>()
const inferredNumber: Number = inferred(1)
"#,
    );

    assert_code(
        r#"
function make<T>(): T[] {
  return []
}

const values = make()
"#,
        "generic-inference",
    );
    assert_code(
        r#"
function constrained<T extends Number>(): T[] {
  return []
}

const values: String[] = constrained()
"#,
        "type-argument-constraint",
    );
    assert_code(
        r#"
function constrained<T extends Number>(): T[] {
  return []
}

function consume(values: String[]): void {}

consume(constrained())
"#,
        "type-argument-constraint",
    );
    assert_code(
        r#"
function defaulted<T extends Number = Number>(): T[] {
  return []
}

const values: String[] = defaulted()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
function make<T>(): T[] {
  return []
}

const values: String[] = make<Number>()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
function pair<T, U>(first: T, second: U): [T, U] {
  return [first, second]
}

const value = pair<Number>(1, "text")
"#,
        "type-argument-count",
    );
}
