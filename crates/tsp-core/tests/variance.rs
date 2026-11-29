use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let result = check(source);
    assert!(
        result.diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {:?}",
        result.diagnostics
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn readonly_generic_parameters_are_covariant() {
    resolve_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: T
}

function accept(value: Box<Base>): Number { return 1 }
function run(value: Box<Derived>): Number { return accept(value) }
"#,
    );
}

#[test]
fn readonly_array_and_method_variance_use_nested_polarity() {
    resolve_ok(
        r#"
import type { ReadonlyArray } from "std/collections"

class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: ReadonlyArray<T>
}

interface Consumer<T> {
  consume(value: ReadonlyArray<T>): void
}

interface Producer<T> {
  produce(): ReadonlyArray<T>
}

function acceptBox(value: Box<Base>): void {}
function acceptConsumer(value: Consumer<Derived>): void {}
function acceptProducer(value: Producer<Base>): void {}

function runBox(value: Box<Derived>): void {
  acceptBox(value)
}

function runConsumer(value: Consumer<Base>): void {
  acceptConsumer(value)
}

function runProducer(value: Producer<Derived>): void {
  acceptProducer(value)
}
"#,
    );
}

#[test]
fn mutable_container_arguments_are_invariant() {
    assert_code(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: Array<T>
}

function accept(value: Box<Base>): void {}
function run(value: Box<Derived>): void {
  accept(value)
}
"#,
        "argument-type",
    );
}

#[test]
fn nested_promise_value_and_error_are_covariant() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

class Base {}
class Derived extends Base {}
class NetworkError extends Error {}
class ProtocolError extends NetworkError {}

interface Pending<T, E> {
  readonly value: Promise<T, E>
}

function accept(value: Pending<Base, NetworkError>): void {}
function run(value: Pending<Derived, ProtocolError>): void {
  accept(value)
}
"#,
    );
}

#[test]
fn awaitable_and_intersection_arguments_are_covariant() {
    resolve_ok(
        r#"
import { Error } from "std"
import type { Intersection } from "std"
import { Awaitable } from "std/async"

class Base {}
class Derived extends Base {}
class NetworkError extends Error {}

interface Named {
  readonly name: String
}

interface Awaiting<T> {
  readonly value: Awaitable<T, NetworkError>
}

interface WithName<T> {
  readonly value: Intersection<T, Named>
}

function acceptAwaiting(value: Awaiting<Base>): void {}
function acceptWithName(value: WithName<Base>): void {}

function runAwaiting(value: Awaiting<Derived>): void {
  acceptAwaiting(value)
}

function runWithName(value: WithName<Derived>): void {
  acceptWithName(value)
}
"#,
    );
}

#[test]
fn recursive_generic_variance_terminates_and_stays_covariant() {
    resolve_ok(
        r#"
import type { ReadonlyArray } from "std/collections"

class Base {}
class Derived extends Base {}

interface Recursive<T> {
  readonly next: Recursive<ReadonlyArray<T>>
}

function accept(value: Recursive<Base>): void {}
function run(value: Recursive<Derived>): void {
  accept(value)
}
"#,
    );
}
