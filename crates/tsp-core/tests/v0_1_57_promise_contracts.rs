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
import { Error } from "std"
import { Promise } from "std/async"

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
fn infers_empty_promise_callbacks_without_requiring_a_return_value() {
    assert_ok(&source(
        r#"
const empty: Promise<void, never> = new Promise().then((value) => {})
const cleanup: Promise<Number, NetworkError> = request().finally(() => {})
const mapped: Promise<String, never> = Promise.resolve(1).then(value => { return "text" })
const chained: Promise<Number, never> = mapped.then(text => text.length)
"#,
    ));
    assert_code(
        &source("request().then((value): Number => {})"),
        "missing-return",
    );
}

#[test]
fn catch_success_includes_original_fulfillment_and_recovery() {
    assert_ok(&source(
        r#"
import type { Union } from "std"
const recovered: Promise<Union<Number, String>, never> = request().catch(() => "fallback")
"#,
    ));

    assert_code(
        &source(
            r#"
const recovered: Promise<Number, never> = request().catch(() => "fallback")
"#,
        ),
        "initializer-type-mismatch",
    );

    assert_ok(&source(
        r#"
const recovered: Promise<Number, ProtocolError> = request().catch(() => {
  return Promise.reject(new ProtocolError())
})
"#,
    ));
}

#[test]
fn validates_promise_static_argument_shapes() {
    assert_ok(&source(
        r#"
const resolved: Promise<void, never> = Promise.resolve()
const nested: Promise<Number, never> = Promise.resolve(1)
"#,
    ));

    assert_code(
        &source(
            r#"
const invalid = Promise.all(1)
"#,
        ),
        "argument-type",
    );
    assert_code(
        &source(
            r#"
const invalid = Promise.race("not an array")
"#,
        ),
        "argument-type",
    );
    assert_code(
        &source(
            r#"
const invalid = Promise.all()
"#,
        ),
        "argument-count",
    );
    assert_code(
        &source(
            r#"
const invalid = Promise.reject()
"#,
        ),
        "argument-count",
    );
    assert_code(
        &source(
            r#"
const invalid = Promise.resolve(1, 2)
"#,
        ),
        "argument-count",
    );
}
