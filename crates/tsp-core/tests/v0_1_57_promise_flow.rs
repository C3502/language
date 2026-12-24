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

function request(): Promise<Int, NetworkError> {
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

const pending: Promise<Int, NetworkError> = load()
"#,
    ));

    assert_code(
        &source(
            r#"
async function load() {
  return await request()
}

const lost: Promise<Int, never> = load()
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

const pending: Promise<Int, NetworkError> = forward()
"#,
    ));
}

#[test]
fn propagates_rejections_from_async_closure_implicit_returns() {
    assert_ok(&source(
        r#"
const forward = async () => request()

const pending: Promise<Int, NetworkError> = forward()
"#,
    ));

    assert_ok(&source(
        r#"
const forwardBlock = async () => {
  request()
}

const pendingBlock: Promise<Int, NetworkError> = forwardBlock()
"#,
    ));

    assert_code(
        &source(
            r#"
const lost = async () => request()

const pending: Promise<Int, never> = lost()
"#,
        ),
        "initializer-type-mismatch",
    );
}

#[test]
fn infers_catch_bindings_from_awaited_rejections() {
    assert_ok(&source(
        r#"
async function recover(): Promise<Int, never> {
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
async function recover(): Promise<Int, never> {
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
async function recover(): Promise<Int, never> {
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
  const number: Int = value
  return String(number)
})

const rejected: Promise<Int, ProtocolError> = request().catch((error) => {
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
import { SettleMode } from "std/async"
import type { Array } from "std/collections"

const cleaned: Promise<Int, Error> = request().finally(() => {
  return Promise.reject(new ProtocolError())
})

const all: Promise<Array<Int>, NetworkError> = Promise.all([request(), request()])
const raced: Promise<Int, NetworkError> = Promise.race([request(), request()])
const settled: Promise<Array<Promise.SettledResult<Int, NetworkError>>, never> =
  Promise.all([request(), request()], SettleMode.AllSettled)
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
async function noSource(): Promise<Int, never> {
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
import type { Disposable } from "std/types"

class AsyncResource implements Disposable<Promise<void, ProtocolError>> {
  dispose(): Promise<void, ProtocolError> {
    return Promise.reject(new ProtocolError())
  }
}

function openAsync(): AsyncResource {
  return new AsyncResource()
}

async function useAsync(): Promise<Int, ProtocolError> {
  await using resource = openAsync()
  return 1
}

async function recoverAsync(): Promise<Int, never> {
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
import type { Disposable } from "std/types"

class AsyncResource implements Disposable<Promise<void, ProtocolError>> {
  dispose(): Promise<void, ProtocolError> {
    return Promise.reject(new ProtocolError())
  }
}

function openAsync(): AsyncResource {
  return new AsyncResource()
}

async function lostAsync(): Promise<Int, never> {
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
import { Error } from "std"
import { type Disposable } from "std/types"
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
import type { Disposable } from "std/types"
import { Promise } from "std/async"

function closeTooSoon<Resource extends Disposable<Promise<void>>>(value: Resource): void {
  using resource = value
}
"#,
        "using-resource-type",
    );

    assert_code(
        r#"
import { Error } from "std"
import { type Disposable } from "std/types"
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
import type { Awaitable } from "std/types"

function pick(flag: Boolean): Awaitable<Int, Error> {
  if (flag) return 1
  return Promise.resolve(1)
}

const resolved: Promise<Int, Error> = Promise.resolve(pick(true))

async function read(
  nested: Promise<Promise<Int, Error>, Error>,
): Promise<Int, Error> {
  const value: Int = await nested
  return value
}

async function load(flag: Boolean) {
  return pick(flag)
}

const exact: Promise<Int, Error> = load(true)
"#,
    ));
}

#[test]
fn propagates_for_await_rejections() {
    assert_ok(&source(
        r#"
import type { Iterator, IteratorResult } from "std/collections"

interface AsyncSource {
  iterator(): Iterator<Int, void, Promise<IteratorResult<Int>, ProtocolError>>
}

async function read(source: AsyncSource): Promise<void, ProtocolError> {
  for await (const value of source) {
    const number: Int = value
  }
}
"#,
    ));

    assert_code(
        &source(
            r#"
import type { Iterator, IteratorResult } from "std/collections"

interface AsyncSource {
  iterator(): Iterator<Int, void, Promise<IteratorResult<Int>, ProtocolError>>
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


declare function requestEither(): Promise<Int, NetworkError | ProtocolError>

async function partiallyRecover(): Promise<Int, ProtocolError> {
  try {
    return await requestEither()
  } catch (error: NetworkError) {
    return 0
  }
}

async function fullyRecover(): Promise<Int, never> {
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
fn accepts_disposable_intersections_and_intersection_alias_resources() {
    assert_ok(&source(
        r#"
import type { Disposable } from "std/types"

interface Named {
  name: String
}

type NamedAsyncResource = Disposable<Promise<void, ProtocolError>> & Named

async function closeIntersection(
  resource: Disposable<Promise<void, ProtocolError>> & Named,
): Promise<void, ProtocolError> {
  await using value = resource
}

async function closeAlias(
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

const resolved: Promise<Int, never> = stdAsync.Promise.resolve(1)
"#,
    ));

    assert_code(
        &source(
            r#"
import * as stdAsync from "std/async"

const wrong: Int = stdAsync.Promise.resolve(1)
"#,
        ),
        "initializer-type-mismatch",
    );
}
