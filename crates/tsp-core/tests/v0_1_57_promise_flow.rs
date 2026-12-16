use tsp::{check, CheckPhase};

fn assert_ok(source: &str) {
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
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

const PRELUDE: &str = r#"
import { Promise } from "std/async"
import { Error } from "std"

class NetworkError extends Error {}
class ProtocolError extends Error {}

function request(): Promise<Number, NetworkError> {
  return Promise.reject(new NetworkError())
}
"#;

fn source(body: &str) -> String {
    format!("{PRELUDE}\n{body}")
}

#[test]
fn infers_rejections_for_unannotated_async_functions() {
    assert_ok(&source(
        r#"
async function load() {
  return await request()
}

const pending: Promise<Number, NetworkError> = load()
"#,
    ));

    assert_code(
        &source(
            r#"
async function load() {
  return await request()
}

const lost: Promise<Number, never> = load()
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn propagates_returned_promise_rejections_from_unannotated_async_functions() {
    assert_ok(&source(
        r#"
async function forward() {
  return request()
}

const pending: Promise<Number, NetworkError> = forward()
"#,
    ));
}

#[test]
fn propagates_rejections_from_async_closure_implicit_returns() {
    assert_ok(&source(
        r#"
const forward = async () => request()

const pending: Promise<Number, NetworkError> = forward()
"#,
    ));

    assert_ok(&source(
        r#"
const forwardBlock = async () => {
  request()
}

const pendingBlock: Promise<Number, NetworkError> = forwardBlock()
"#,
    ));

    assert_code(
        &source(
            r#"
const lost = async () => request()

const pending: Promise<Number, never> = lost()
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn infers_catch_bindings_from_awaited_rejections() {
    assert_ok(&source(
        r#"
async function recover(): Promise<Number, never> {
  try {
    return await request()
  } catch (error) {
    const network: NetworkError = error
    return 0
  }
}
"#,
    ));

    assert_code(
        &source(
            r#"
async function recover(): Promise<Number, never> {
  try {
    return await request()
  } catch (error) {
    const protocol: ProtocolError = error
    return 0
  }
}
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn keeps_explicit_catch_pattern_types() {
    assert_ok(&source(
        r#"
async function recover(): Promise<Number, never> {
  try {
    return await request()
  } catch (error: NetworkError) {
    const network: NetworkError = error
    return 0
  }
}
"#,
    ));
}

#[test]
fn checks_then_callbacks_and_propagates_their_rejections() {
    assert_ok(&source(
        r#"
const mapped: Promise<String, NetworkError> = request().then((value) => {
  const number: Number = value
  return String(number)
})

const rejected: Promise<Number, ProtocolError> = request().catch((error) => {
  const network: NetworkError = error
  return Promise.reject(new ProtocolError())
})
"#,
    ));

    assert_code(
        &source(
            r#"
const lost: Promise<String, never> = request().then(value => String(value))
"#,
        ),
        "initializer-type-mismatch",
    );

    assert_code(
        &source(
            r#"
const wrong: Promise<String, never> = request().catch((error) => {
  const protocol: ProtocolError = error
  return "fallback"
})
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_finally_and_promise_combinators() {
    assert_ok(&source(
        r#"
import type { PromiseSettledResult } from "std/async"
import type { Array } from "std/collections"

const cleaned: Promise<Number, Error> = request().finally(() => {
  return Promise.reject(new ProtocolError())
})

const all: Promise<Array<Number>, NetworkError> = Promise.all([request(), request()])
const raced: Promise<Number, NetworkError> = Promise.race([request(), request()])
const settled: Promise<Array<PromiseSettledResult<Number, NetworkError>>, never> =
  Promise.allSettled([request(), request()])
"#,
    ));

    assert_code(
        &source(
            r#"
const all: Promise<Array<String>, NetworkError> = Promise.all([request(), request()])
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn rejects_catch_without_a_rejection_source() {
    assert_code(
        &source(
            r#"
async function noSource(): Promise<Number, never> {
  try {
    return 1
  } catch {
    return 2
  }
}
"#,
        ),
        "catch-without-rejection",
    );
}

#[test]
fn propagates_await_using_release_rejections() {
    assert_ok(&source(
        r#"
import type { Disposable } from "std"

class AsyncResource implements Disposable<Promise<void, ProtocolError>> {
  dispose(): Promise<void, ProtocolError> {
    return Promise.reject(new ProtocolError())
  }
}

function openAsync(): AsyncResource {
  return new AsyncResource()
}

async function useAsync(): Promise<Number, ProtocolError> {
  await using resource = openAsync()
  return 1
}

async function recoverAsync(): Promise<Number, never> {
  try {
    await using resource = openAsync()
    return 1
  } catch (error: ProtocolError) {
    return 2
  }
}
"#,
    ));

    assert_code(
        &source(
            r#"
import type { Disposable } from "std"

class AsyncResource implements Disposable<Promise<void, ProtocolError>> {
  dispose(): Promise<void, ProtocolError> {
    return Promise.reject(new ProtocolError())
  }
}

function openAsync(): AsyncResource {
  return new AsyncResource()
}

async function lostAsync(): Promise<Number, never> {
  await using resource = openAsync()
  return 1
}
"#,
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn respects_disposal_constraints_on_generic_resources() {
    assert_ok(
        r#"
import { type Disposable, Error } from "std"
import { Promise } from "std/async"

class CloseError extends Error {}

function close<Sync extends Disposable<void>, Resource extends Sync>(value: Resource): void {
  using resource = value
}

async function closeLater<Resource extends Disposable<Promise<void, CloseError>>>(
  value: Resource,
): Promise<void, CloseError> {
  await using resource = value
}
"#,
    );

    assert_code(
        r#"
import type { Disposable } from "std"
import { Promise } from "std/async"

function closeTooSoon<Resource extends Disposable<Promise<void>>>(value: Resource): void {
  using resource = value
}
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import { type Disposable, Error } from "std"
import { Promise } from "std/async"

class CloseError extends Error {}

async function closeWithoutEffect<Resource extends Disposable<Promise<void, CloseError>>>(
  value: Resource,
): Promise<void> {
  await using resource = value
}
"#,
        "promise-error-mismatch",
    );
}

#[test]
fn flattens_nested_promises_and_awaitable_unions() {
    assert_ok(&source(
        r#"
import { Awaitable } from "std/async"

function pick(flag: Boolean): Awaitable<Number, Error> {
  if (flag) return 1
  return Promise.resolve(1)
}

const resolved: Promise<Number, Error> = Promise.resolve(pick(true))

async function read(
  nested: Promise<Promise<Number, Error>, Error>,
): Promise<Number, Error> {
  const value: Number = await nested
  return value
}

async function load(flag: Boolean) {
  return pick(flag)
}

const exact: Promise<Number, Error> = load(true)
"#,
    ));
}

#[test]
fn propagates_for_await_rejections() {
    assert_ok(&source(
        r#"
import type { Iterator, IteratorResult } from "std/collections"

interface AsyncSource {
  iterator(): Iterator<Number, void, Promise<IteratorResult<Number>, ProtocolError>>
}

async function read(source: AsyncSource): Promise<void, ProtocolError> {
  for await (const value of source) {
    const number: Number = value
  }
}
"#,
    ));

    assert_code(
        &source(
            r#"
import type { Iterator, IteratorResult } from "std/collections"

interface AsyncSource {
  iterator(): Iterator<Number, void, Promise<IteratorResult<Number>, ProtocolError>>
}

async function lost(source: AsyncSource): Promise<void, never> {
  for await (const value of source) {}
}
"#,
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn narrows_each_catch_clause_to_remaining_rejections() {
    assert_ok(&source(
        r#"
async function inspect(flag: Boolean): Promise<void, never> {
  try {
    if (flag) await request()
    else await Promise.reject(new ProtocolError())
  } catch (error: NetworkError) {
    const network: NetworkError = error
  } catch (error) {
    const protocol: ProtocolError = error
  }
}
"#,
    ));
}

#[test]
fn typed_catches_filter_members_of_an_awaited_rejection_union() {
    assert_ok(&source(
        r#"
import type { Union } from "std"

declare function requestEither(): Promise<Number, Union<NetworkError, ProtocolError>>

async function partiallyRecover(): Promise<Number, ProtocolError> {
  try {
    return await requestEither()
  } catch (error: NetworkError) {
    return 0
  }
}

async function fullyRecover(): Promise<Number, never> {
  try {
    return await requestEither()
  } catch (error: NetworkError) {
    return 0
  } catch (error) {
    const protocol: ProtocolError = error
    return 1
  }
}
"#,
    ));
}

#[test]
fn accepts_disposable_intersections_and_transparent_resources() {
    assert_ok(&source(
        r#"
import { Transparent } from "std"
import type { Disposable, Intersection } from "std"

interface Named {
  name: String
}

@Transparent
interface NamedAsyncResource
  extends Disposable<Promise<void, ProtocolError>>, Named {}

async function closeIntersection(
  resource: Intersection<Disposable<Promise<void, ProtocolError>>, Named>,
): Promise<void, ProtocolError> {
  await using value = resource
}

async function closeTransparent(
  resource: NamedAsyncResource,
): Promise<void, ProtocolError> {
  await using value = resource
}
"#,
    ));
}

#[test]
fn types_promise_static_calls_through_namespaces() {
    assert_ok(&source(
        r#"
import * as stdAsync from "std/async"

const resolved: Promise<Number, never> = stdAsync.Promise.resolve(1)
"#,
    ));

    assert_code(
        &source(
            r#"
import * as stdAsync from "std/async"

const wrong: Number = stdAsync.Promise.resolve(1)
"#,
        ),
        "initializer-type-mismatch",
    );
}
