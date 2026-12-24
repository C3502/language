//! Type-system and semantics specification for `std/async` (v1.15.7).
//!
//! Covers the `Promise`/`SettleMode`, `AbortController`/`AbortSignal` and
//! `Timer` rules described in `language-design.md` lines 1168-1190.

use tsp::project::ProjectSource;
use tsp::stdlib_sources::sources;
use tsp::{check, CheckPhase};

const IMPORTS: &str = r#"
import { Promise, SettleMode, AbortController, AbortSignal, Timer } from "std/async"
import type { Optional, Disposable } from "std/types"
import type { Array } from "std/collections"
import { Error } from "std"
"#;

fn source(body: &str) -> String {
    format!("{IMPORTS}\n{body}")
}

fn diagnostics(source: &str) -> Vec<(String, String)> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| {
            (
                diagnostic.diagnostic.code.clone().unwrap_or_default(),
                diagnostic.diagnostic.message,
            )
        })
        .collect()
}

fn assert_ok(name: &str, body: &str) {
    let diagnostics = diagnostics(&source(body));
    assert!(
        diagnostics.is_empty(),
        "{name}: expected no diagnostics, got {diagnostics:?}"
    );
}

fn assert_code(name: &str, body: &str, expected: &str) {
    let diagnostics = diagnostics(&source(body));
    assert!(
        diagnostics.iter().any(|(code, _)| code == expected),
        "{name}: expected diagnostic `{expected}`, got {diagnostics:?}"
    );
}

fn assert_message(name: &str, body: &str, expected: &str) {
    let diagnostics = diagnostics(&source(body));
    assert!(
        diagnostics
            .iter()
            .any(|(_, message)| message.contains(expected)),
        "{name}: expected diagnostic containing {expected:?}, got {diagnostics:?}"
    );
}

#[test]
fn stdlib_declarations_resolve_without_diagnostics() {
    for (specifier, text) in sources() {
        let stem = specifier.strip_prefix("std/").unwrap_or("index");
        let path = std::path::Path::new("std").join(format!("{stem}.d.tsp"));
        let diagnostics = tsp::check_project_sources(&[ProjectSource::new(path, text)]);
        assert!(diagnostics.is_empty(), "{specifier}: {diagnostics:#?}");
    }
}

// ---------------------------------------------------------------------------
// 1. Top-level exports
// ---------------------------------------------------------------------------

#[test]
fn top_level_exports_are_locked_to_five_names() {
    let names = tsp::stdlib::module_exports("std/async")
        .expect("std/async module exports")
        .iter()
        .map(|export| export.name)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "Promise",
            "SettleMode",
            "AbortController",
            "AbortSignal",
            "Timer"
        ]
    );

    assert_ok(
        "imports all five top-level exports",
        r#"
const p: Promise<Int, never> = Promise.resolve(1)
const mode: SettleMode = SettleMode.AllSettled
const controller = new AbortController()
const signal: AbortSignal = controller.signal
const timer: Timer = Timer.timeout(1, () => {})
"#,
    );
}

#[test]
fn removed_top_level_exports_are_rejected() {
    for name in [
        "PromiseExecutor",
        "PromiseResolve",
        "PromiseReject",
        "PromiseWithResolvers",
        "PromiseSettledResult",
        "PromiseCallback",
        "TimerCallback",
        "setTimeout",
        "clearTimeout",
        "setInterval",
        "clearInterval",
    ] {
        assert!(
            tsp::stdlib::export("std/async", name).is_none(),
            "`std/async` must not export `{name}`"
        );

        let imported = format!("import {{ {name} }} from \"std/async\"\n");
        let imported_diagnostics = diagnostics(&imported);
        assert!(
            imported_diagnostics
                .iter()
                .any(|(code, _)| code == "unknown-std-export"),
            "importing `{name}` from `std/async` must report `unknown-std-export`, got {imported_diagnostics:?}"
        );
    }

    for (name, usage) in [
        ("setTimeout", "setTimeout(() => 1, 0)"),
        ("clearTimeout", "clearTimeout(1)"),
        ("setInterval", "setInterval(() => 1, 0)"),
        ("clearInterval", "clearInterval(1)"),
    ] {
        assert_message(
            &format!("bare `{name}`"),
            &format!("const handle = {usage}"),
            &format!("cannot find name `{name}`"),
        );
    }

    for name in [
        "PromiseExecutor",
        "PromiseResolve",
        "PromiseReject",
        "PromiseWithResolvers",
        "PromiseSettledResult",
        "PromiseCallback",
        "TimerCallback",
    ] {
        assert_message(
            &format!("bare type `{name}`"),
            &format!("const value: {name}"),
            &format!("cannot find type name `{name}`"),
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Promise & namespace Promise
// ---------------------------------------------------------------------------

#[test]
fn removed_promise_members_are_rejected() {
    assert_code(
        "Promise.allSettled removed",
        r#"
const xs: Array<Int> = [1]
const p = Promise.allSettled(xs)
"#,
        "member-not-found",
    );
    assert_code(
        "Promise.try removed",
        "const p = Promise.try(() => 1)",
        "member-not-found",
    );
}

#[test]
fn promise_all_dispatches_on_settle_mode() {
    assert_ok(
        "default and FailFast share the fail-fast overload",
        r#"
class Boom extends Error {}
const xs: Array<Promise<Int, Boom>> = [Promise.reject(new Boom())]
const defaulted: Promise<Array<Int>, Boom> = Promise.all(xs)
const explicit: Promise<Array<Int>, Boom> = Promise.all(xs, SettleMode.FailFast)
const undefinedMode: Promise<Array<Int>, Boom> = Promise.all(xs, undefined)
"#,
    );

    assert_ok(
        "AllSettled produces SettledResult outcomes",
        r#"
class Boom extends Error {}
const xs: Array<Promise<Int, Boom>> = [Promise.reject(new Boom())]
const settled: Promise<Array<Promise.SettledResult<Int, Boom>>, never> =
  Promise.all(xs, SettleMode.AllSettled)
"#,
    );

    assert_ok(
        "plain values are awaited without rejection types",
        r#"
const xs: Array<Int> = [1, 2]
const values: Promise<Array<Int>, never> = Promise.all(xs)
const outcomes: Promise<Array<Promise.SettledResult<Int, never>>, never> =
  Promise.all(xs, SettleMode.AllSettled)
"#,
    );

    assert_ok(
        "String is iterable for all/any/race",
        r#"
const all: Promise<Array<String>, never> = Promise.all("ab")
const any: Promise<String, Error> = Promise.any("ab")
const race: Promise<String, never> = Promise.race("ab")
"#,
    );

    assert_code(
        "fail-fast overload rejects all-settled result type",
        r#"
const xs: Array<Int> = [1]
const bad: Promise<Array<Promise.SettledResult<Int, never>>, never> = Promise.all(xs)
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        "all-settled overload rejects fail-fast result type",
        r#"
const xs: Array<Int> = [1]
const bad: Promise<Array<Int>, never> = Promise.all(xs, SettleMode.AllSettled)
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        "invalid settle mode",
        r#"
const xs: Array<Int> = [1]
const bad = Promise.all(xs, 1)
"#,
        "argument-type",
    );

    assert_code(
        "null settle mode is rejected",
        r#"
const xs: Array<Int> = [1]
const bad = Promise.all(xs, null)
"#,
        "argument-type",
    );
}

#[test]
fn settled_result_supports_tagged_match_destructuring() {
    assert_ok(
        "match exhaustively over Fulfilled and Rejected",
        r#"
class Boom extends Error {}

async function inspect(): Promise<Int, never> {
  const xs: Array<Promise<Int, Boom>> = [Promise.resolve(1)]
  const outcomes = await Promise.all(xs, SettleMode.AllSettled)
  let total: Int = 0
  for (const outcome of outcomes) {
    const value: Int = match (outcome) {
      Promise.SettledResult.Fulfilled(value) => value,
      Promise.SettledResult.Rejected(reason) => 0,
    }
    total += value
  }
  return total
}
"#,
    );

    assert_code(
        "Rejected payload is the error type",
        r#"
class Boom extends Error {}
const outcome: Promise.SettledResult<Int, Boom> = Promise.SettledResult.Rejected(new Boom())
const wrong: Int = match (outcome) {
  Promise.SettledResult.Fulfilled(value) => value,
  Promise.SettledResult.Rejected(reason) => reason,
}
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        "SettledResult match must be exhaustive",
        r#"
class Boom extends Error {}
const outcome: Promise.SettledResult<Int, Boom> = Promise.SettledResult.Fulfilled(1)
const value: Int = match (outcome) {
  Promise.SettledResult.Fulfilled(value) => value,
}
"#,
        "non-exhaustive-match",
    );
}

#[test]
fn promise_reactions_reject_null_callbacks() {
    assert_ok(
        "callbacks may be omitted or passed as undefined",
        r#"
const p: Promise<Int, Error> = Promise.resolve(1)
const omitted = p.then()
const undefinedHandlers = p.then(undefined, undefined)
const recovered = p.catch((reason: Error): Int => 0)
const cleanup = p.finally()
const undefinedCleanup = p.finally(undefined)
const zeroArgCleanup = p.finally(() => {})
const handled = p.then((value: Int): Int => value, (reason: Error): Int => 0)
"#,
    );

    for (name, body) in [
        (
            "then null onFulfilled",
            "const p: Promise<Int, Error> = Promise.resolve(1)\nconst a = p.then(null)",
        ),
        (
            "then null onRejected",
            "const p: Promise<Int, Error> = Promise.resolve(1)\nconst a = p.then(undefined, null)",
        ),
        (
            "then null both handlers",
            "const p: Promise<Int, Error> = Promise.resolve(1)\nconst a = p.then(null, null)",
        ),
        (
            "catch null onRejected",
            "const p: Promise<Int, Error> = Promise.resolve(1)\nconst a = p.catch(null)",
        ),
        (
            "finally null onFinally",
            "const p: Promise<Int, Error> = Promise.resolve(1)\nconst a = p.finally(null)",
        ),
    ] {
        assert_code(name, body, "argument-type");
    }
}

#[test]
fn with_resolvers_fields_are_readonly() {
    assert_ok(
        "fields are readable with their declared types",
        r#"
const pending = Promise.withResolvers<Int, Error>()
const promise: Promise<Int, Error> = pending.promise
const resolve: Promise.Resolve<Int, Error> = pending.resolve
const reject: Promise.Reject<Error> = pending.reject
resolve(1)
resolve(Promise.resolve(1))
reject(new Error("boom"))

const defaulted = Promise.withResolvers()
const unknownPromise: Promise<unknown, never> = defaulted.promise
"#,
    );

    for (field, value) in [
        ("promise", "Promise.resolve(1)"),
        ("resolve", "() => {}"),
        ("reject", "(reason) => {}"),
    ] {
        assert_code(
            &format!("assigning `{field}`"),
            &format!("const pending = Promise.withResolvers<Int>()\npending.{field} = {value}"),
            "readonly-assignment",
        );
    }

    assert_code(
        "promise field has the declared promise type",
        r#"
const pending = Promise.withResolvers<Int>()
const bad: String = pending.promise
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        "resolve field has the declared resolve type",
        r#"
const pending = Promise.withResolvers<Int>()
const bad: Int = pending.resolve
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn promise_resolve_reject_and_combinator_signatures() {
    assert_ok(
        "resolve overloads",
        r#"
const empty: Promise<void, never> = Promise.resolve()
const value: Promise<Int, never> = Promise.resolve(1)
class Boom extends Error {}
const nested: Promise<Int, Boom> = Promise.resolve(Promise.reject(new Boom()))
"#,
    );

    assert_ok(
        "reject carries the rejection type",
        r#"
class Boom extends Error {}
const rejected: Promise<Int, Boom> = Promise.reject<Int, Boom>(new Boom())
const inferred: Promise<never, Boom> = Promise.reject(new Boom())
"#,
    );

    assert_ok(
        "any and race return types",
        r#"
class Boom extends Error {}
const xs: Array<Promise<Int, Boom>> = [Promise.reject(new Boom())]
const any: Promise<Int, Error> = Promise.any(xs)
const race: Promise<Int, Boom> = Promise.race(xs)
"#,
    );

    assert_code(
        "reject requires an Error",
        "const rejected = Promise.reject(\"boom\")",
        "argument-type",
    );
}

// ---------------------------------------------------------------------------
// 3. AbortController & AbortSignal
// ---------------------------------------------------------------------------

#[test]
fn abort_signal_surface_and_private_constructor() {
    assert_code(
        "AbortSignal private constructor",
        "const signal = new AbortSignal()",
        "inaccessible-constructor",
    );

    assert_ok(
        "controller and signal surface",
        r#"
function run(): void {
  using controller = new AbortController()
  const signal: AbortSignal = controller.signal
  const aborted: Boolean = signal.aborted
  const reason: Optional<Error> = signal.reason
  const registration: Disposable<void> = signal.onAbort(() => {})
  const withReason: Disposable<void> = signal.onAbort((reason: Optional<Error>) => {})
  const listener: AbortSignal.Listener = () => {}
  const listenerWithReason: AbortSignal.Listener = (reason: Optional<Error>) => {}
  const waiting: Promise<Optional<Error>, never> = signal.waitAborted()
  controller.abort()
  controller.abort(new Error("stop"))
  controller.dispose()
}
"#,
    );

    assert_ok(
        "static factories",
        r#"
const aborted: AbortSignal = AbortSignal.abort()
const abortedWithReason: AbortSignal = AbortSignal.abort(new Error("stop"))
const timeout: AbortSignal = AbortSignal.timeout(10)
const signals: Array<AbortSignal> = [aborted, timeout]
const combined: AbortSignal = AbortSignal.any(signals)
"#,
    );

    assert_code(
        "abort rejects non-Error reasons",
        r#"
const controller = new AbortController()
controller.abort("stop")
"#,
        "argument-type",
    );

    assert_code(
        "AbortSignal.timeout requires Int",
        "const signal = AbortSignal.timeout(\"10\")",
        "argument-type",
    );

    assert_code(
        "AbortSignal.any requires AbortSignal elements",
        "const signal = AbortSignal.any([1])",
        "argument-type",
    );

    assert_code(
        "aborted is readonly",
        r#"
const signal = AbortSignal.abort()
signal.aborted = false
"#,
        "readonly-assignment",
    );

    assert_code(
        "reason is readonly",
        r#"
const signal = AbortSignal.abort()
signal.reason = new Error("stop")
"#,
        "readonly-assignment",
    );

    assert_code(
        "waitAborted fulfills with an optional error",
        r#"
const signal = AbortSignal.abort()
const waiting: Promise<Error, never> = signal.waitAborted()
"#,
        "initializer-type-mismatch",
    );
}

// ---------------------------------------------------------------------------
// 4. Timer & namespace Timer
// ---------------------------------------------------------------------------

#[test]
fn timer_surface_and_private_constructor() {
    assert_code(
        "Timer private constructor",
        "const timer = new Timer()",
        "inaccessible-constructor",
    );

    assert_ok(
        "one-shot timeout is disposable",
        r#"
function schedule(): void {
  using timer = Timer.timeout(10, () => {})
  const active: Boolean = timer.active
  timer.reset()
  timer.reset(5)
  timer.dispose()
}
"#,
    );

    assert_ok(
        "timeout over a promise attaches a timeout error",
        r#"
class Boom extends Error {}
const task: Promise<Int, Boom> = Promise.reject(new Boom())
const limited: Promise<Int, Boom | Error> = Timer.timeout(10, task)
const inferred: Promise<Int, Error> = Timer.timeout(10, Promise.resolve(1))
"#,
    );

    assert_ok(
        "sleep with and without a signal",
        r#"
const plain: Promise<void, never> = Timer.sleep(10)
const signal = AbortSignal.timeout(5)
const cancellable: Promise<void, Error> = Timer.sleep(10, signal)
"#,
    );

    assert_ok(
        "interval is an async iterable",
        r#"
async function ticks(): Promise<Int, Error> {
  let count: Int = 0
  for await (const tick of Timer.interval(10)) {
    const value: Int = tick
    count += value
  }
  const signal = AbortSignal.timeout(5)
  for await (const tick of Timer.interval(10, signal)) {
    const value: Int = tick
    count += value
  }
  return count
}
"#,
    );

    assert_code(
        "interval yields Int ticks",
        r#"
async function ticks(): Promise<void, never> {
  for await (const tick of Timer.interval(10)) {
    const wrong: String = tick
  }
}
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        "Timer.timeout requires a Timer.Callback or Promise",
        "const timer = Timer.timeout(10, 1)",
        "argument-type",
    );

    assert_code(
        "Timer.sleep requires an AbortSignal",
        "const wait = Timer.sleep(10, 1)",
        "argument-type",
    );

    assert_code(
        "timer.active is readonly",
        r#"
function schedule(): void {
  using timer = Timer.timeout(10, () => {})
  timer.active = false
}
"#,
        "readonly-assignment",
    );

    assert_code(
        "timer.reset requires Int",
        r#"
function schedule(): void {
  using timer = Timer.timeout(10, () => {})
  timer.reset("5")
}
"#,
        "argument-type",
    );
}
