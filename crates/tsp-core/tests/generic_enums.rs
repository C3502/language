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
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_generic_tagged_enum_payloads_against_the_expected_type() {
    resolve_ok(
        r#"
class Error {}
class NetworkError extends Error {}

enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
  Empty(),
}

const ok: Result<Int, NetworkError> = Result.Ok(1)
const err: Result<Int, NetworkError> = Result.Err(new NetworkError())
const empty: Result<Int, NetworkError> = Result.Empty()
"#,
    );

    assert_code(
        r#"
class Error {}
class NetworkError extends Error {}

enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
}

const bad: Result<Int, NetworkError> = Result.Ok("one")
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_std_iterator_result_payloads() {
    resolve_ok(
        r#"
import { IteratorResult } from "std/collections"

const yielded: IteratorResult<Int> = IteratorResult.Yield(1)
const done: IteratorResult<Int> = IteratorResult.Done(undefined)
"#,
    );

    assert_code(
        r#"
import { IteratorResult } from "std/collections"

const bad: IteratorResult<Int> = IteratorResult.Yield("one")
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn infers_generic_enum_arguments_from_payloads() {
    resolve_ok(
        r#"
enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
}

const inferred = Result.Ok(1)
const copy: Result<Int, unknown> = inferred
"#,
    );
}
