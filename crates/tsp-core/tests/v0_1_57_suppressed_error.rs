use tsp::{check, CheckDiagnostic, CheckPhase};

fn resolve_diagnostics(source: &str) -> Vec<CheckDiagnostic> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .collect()
}

fn resolve_ok(source: &str) {
    let diagnostics = resolve_diagnostics(source);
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
    let diagnostics = resolve_diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

const PRELUDE: &str = r#"
import { Error, SuppressedError } from "std"
import type { Disposable, Union } from "std"
import { Promise } from "std/async"

class FirstError extends Error {}
class SecondError extends Error {}
class ThirdError extends Error {}
type Combined = SuppressedError<Error, Error>
type TwoFailures = Union<Union<FirstError, SecondError>, Combined>

class FirstResource {
  dispose(): Promise<void, FirstError> {
    return Promise.resolve()
  }
}

class SecondResource {
  dispose(): Promise<void, SecondError> {
    return Promise.resolve()
  }
}

class ThirdResource {
  dispose(): Promise<void, ThirdError> {
    return Promise.resolve()
  }
}

class SyncResource implements Disposable<void> {
  dispose(): void {}
}

function openSync(): SyncResource {
  return new SyncResource()
}
"#;

fn source(body: &str) -> String {
    format!("{PRELUDE}\n{body}")
}

#[test]
fn synchronous_release_does_not_add_a_rejection() {
    resolve_ok(&source(
        r#"
async function useSync(): Promise<Number, never> {
  using resource = openSync()
  return 1
}
"#,
    ));
}

#[test]
fn single_async_release_failure_keeps_its_rejection_type() {
    resolve_ok(&source(
        r#"
async function useOne(): Promise<Number, FirstError> {
  await using first: Disposable<Promise<void, FirstError>> = new FirstResource()
  return 1
}
"#,
    ));
}

#[test]
fn multiple_release_failures_widen_to_suppressed_error_in_lifo_order() {
    resolve_ok(&source(
        r#"
async function useTwo(): Promise<Number, TwoFailures> {
  await using first: Disposable<Promise<void, FirstError>> = new FirstResource()
  await using second: Disposable<Promise<void, SecondError>> = new SecondResource()
  return 1
}

async function useThree(): Promise<Number, Union<TwoFailures, ThirdError>> {
  await using first: Disposable<Promise<void, FirstError>> = new FirstResource()
  await using second: Disposable<Promise<void, SecondError>> = new SecondResource()
  await using third: Disposable<Promise<void, ThirdError>> = new ThirdResource()
  return 1
}
"#,
    ));

    assert_code(
        &source(
            r#"
async function useTwo(): Promise<Number, FirstError> {
  await using first: Disposable<Promise<void, FirstError>> = new FirstResource()
  await using second: Disposable<Promise<void, SecondError>> = new SecondResource()
  return 1
}
"#,
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn existing_rejection_and_release_failure_aggregate() {
    resolve_ok(&source(
        r#"
async function aggregate(flag: Boolean): Promise<Number, TwoFailures> {
  await using second: Disposable<Promise<void, SecondError>> = new SecondResource()
  if (flag) { await Promise.reject(new FirstError()) }
  return 1
}
"#,
    ));
}
