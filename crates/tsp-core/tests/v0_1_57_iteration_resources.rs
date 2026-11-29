use tsp::{check, CheckPhase};

fn resolve_diagnostics(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| diagnostic.diagnostic.to_string())
        .collect()
}

fn resolve_ok(source: &str) {
    let diagnostics = resolve_diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics.join("; ")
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
fn infers_for_of_elements_from_structural_iterable_interfaces() {
    resolve_ok(
        r#"
import type { Iterator } from "std/collections"

interface Source<T> {
  iterator(): Iterator<T>
}

interface DeeperSource<T> extends Source<T> {}

function first(source: DeeperSource<Number>): Number {
  for (const value of source) {
    const number: Number = value
    return number
  }
  return 0
}
"#,
    );
}

#[test]
fn infers_for_of_elements_from_structural_iterator_classes_and_next_methods() {
    resolve_ok(
        r#"
import type { Iterator } from "std/collections"
import { IteratorResult } from "std/collections"
import { createIterator } from "./external"

interface Walker {
  next(): IteratorResult<Number>
}

interface SourceWithWalker {
  iterator(): Walker
}

class Source {
  iterator(): Iterator<Number> {
    return createIterator()
  }
}

class DirectIterator {
  next(): IteratorResult<Number> {
    return IteratorResult.Done(undefined)
  }
}

function readSource(source: Source): void {
  for (const value of source) {
    const number: Number = value
  }
}

function readIterator(iterator: DirectIterator): void {
  for (const value of iterator) {
    const number: Number = value
  }
}

function readNextInterface(source: SourceWithWalker): void {
  for (const value of source) {
    const number: Number = value
  }
}
"#,
    );
}

#[test]
fn accepts_async_and_mixed_iteration_only_with_for_await_of() {
    resolve_ok(
        r#"
import type { Iterator, Iterable } from "std/collections"
import type { IteratorResult } from "std/collections"
import type { Awaitable } from "std/async"
import type { Promise } from "std/async"

interface AsyncSource {
  iterator(): Iterator<Number, void, Promise<IteratorResult<Number>>>
}

interface MixedSource {
  iterator(): Iterator<Number, void, Awaitable<IteratorResult<Number>>>
}

interface SyncSource {
  iterator(): Iterator<Number>
}

async function readAsync(source: AsyncSource): Promise<void> {
  for await (const value of source) {
    const number: Number = value
  }
}

async function readMixed(
  source: Iterable<Number, void, Awaitable<IteratorResult<Number>>>,
): Promise<void> {
  for await (const value of source) {
    const number: Number = value
  }
}

async function readSync(source: Iterable<Number>): Promise<void> {
  for await (const value of source) {
    const number: Number = value
  }
}
"#,
    );
}

#[test]
fn rejects_asynchronous_iteration_and_non_iterable_structures_in_for_of() {
    assert_code(
        r#"
import type { Iterator } from "std/collections"
import type { IteratorResult } from "std/collections"
import type { Promise } from "std/async"

interface AsyncSource {
  iterator(): Iterator<Number, void, Promise<IteratorResult<Number>>>
}

function read(source: AsyncSource): void {
  for (const value of source) {}
}
"#,
        "for-of-not-iterable",
    );

    assert_code(
        r#"
import type { Iterator, Iterable } from "std/collections"
import type { IteratorResult } from "std/collections"
import type { Awaitable } from "std/async"
import type { Promise } from "std/async"

interface MixedSource {
  iterator(): Iterator<Number, void, Awaitable<IteratorResult<Number>>>
}

function read(source: MixedSource): void {
  for (const value of source) {}
}
"#,
        "for-of-not-iterable",
    );

    assert_code(
        r#"
interface NotIterable {
  iterator(): Number
}

function read(source: NotIterable): void {
  for (const value of source) {}
}
"#,
        "for-of-not-iterable",
    );
}

#[test]
fn applies_disposable_type_arguments_to_using_and_await_using() {
    resolve_ok(
        r#"
import type { Disposable } from "std"
import type { Error } from "std"
import type { Awaitable } from "std/async"
import { Promise } from "std/async"

class SyncResource {
  dispose(): void {}
}

class AsyncResource {
  dispose(): Promise<void> {
    return Promise.resolve()
  }
}

class AsyncErrorResource {
  dispose(): Promise<void, Error> {
    return Promise.resolve()
  }
}

class AwaitableResource {
  dispose(): Awaitable<void> {
    return Promise.resolve()
  }
}

class DefaultedResource {
  dispose(): Awaitable<void, Error> {
    return Promise.resolve()
  }
}

interface MixedContract {
  dispose(): Awaitable<void>
}

class MixedResource {
  dispose(): Awaitable<void> {
    return Promise.resolve()
  }
}

using sync: Disposable<void> = new SyncResource()
await using asyncValue: Disposable<Promise<void>> = new AsyncResource()
await using asyncError: Disposable<Promise<void, Error>> = new AsyncErrorResource()
await using mixed: Disposable<Awaitable<void>> = new AwaitableResource()
await using defaulted: Disposable = new DefaultedResource()

async function closeMixed(
  contract: MixedContract,
  resource: MixedResource,
): Promise<void> {
  await using contractResource = contract
  await using classResource = resource
}
"#,
    );

    assert_code(
        r#"
import type { Disposable } from "std"
import { Promise } from "std/async"

function useAsync(value: Disposable<Promise<void>>): void {
  using asyncValue: Disposable<Promise<void>> = value
}
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import type { Disposable } from "std"
import type { Awaitable } from "std/async"

function useMixed(value: Disposable<Awaitable<void>>): void {
  using mixed: Disposable<Awaitable<void>> = value
}
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import type { Disposable } from "std"

function useDefaulted(value: Disposable): void {
  using defaulted: Disposable = value
}
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import type { Awaitable } from "std/async"

interface MixedContract {
  dispose(): Awaitable<void>
}

function useMixed(value: MixedContract): void {
  using resource = value
}
"#,
        "using-resource-type",
    );
}

#[test]
fn rejects_unknown_using_initializers_even_with_disposable_annotations() {
    assert_code(
        r#"
const unknownValue: unknown = undefined
using resource = unknownValue
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import type { Disposable } from "std"

const unknownValue: unknown = undefined
using resource: Disposable<void> = unknownValue
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
const unknownValue: unknown = undefined
await using resource = unknownValue
"#,
        "using-resource-type",
    );
}

#[test]
fn treats_standard_and_inherited_generators_as_disposable() {
    resolve_ok(
        r#"
import type { Generator } from "std/collections"

interface GeneratorResource extends Generator<Number> {}

function* values(): Generator<Number> {
  yield 1
}

function closeInherited(resource: GeneratorResource): void {
  using inherited = resource
}

using generator = values()
await using awaitedGenerator = values()
"#,
    );
}

#[test]
fn derives_elements_from_iterator_result_payloads() {
    resolve_ok(
        r#"
import type { Iterator, Iterable } from "std/collections"
import { IteratorResult } from "std/collections"
import { Promise } from "std/async"

interface ResultIterator {
  next(): IteratorResult<Number, String>
}

interface ResultSource {
  iterator(): ResultIterator
}

function read(source: ResultSource): Number {
  for (const value of source) {
    return value
  }
  return 0
}

async function readStandard(source: Iterable<Number, String, IteratorResult<Number, String>>): Promise<Number> {
  for await (const value of source) {
    return value
  }
  return 0
}

async function readIterator(iterator: Iterator<Number, String, IteratorResult<Number, String>>): Promise<Number> {
  for await (const value of iterator) {
    return value
  }
  return 0
}
"#,
    );
}
