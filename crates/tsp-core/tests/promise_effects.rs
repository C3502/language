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

const ERROR_TYPES: &str = r#"
import { Error } from "std"

class NetworkError extends Error {}
class ProtocolError extends Error {}
"#;

#[test]
fn checks_await_rejection_types_against_async_contracts() {
    resolve_ok(&format!(
        r#"
import {{ Promise }} from "std/async"
{ERROR_TYPES}

function request(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function load(): Promise<Number, Error> {{
  return await request()
}}

async function forwarded(): Promise<Number, Error> {{
  return request()
}}
"#
    ));

    assert_code(
        &format!(
            r#"
import {{ Promise }} from "std/async"
import {{ Union }} from "std"
{ERROR_TYPES}

function request(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function load(): Promise<Number, ProtocolError> {{
  return await request()
}}
"#
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn merges_rejections_from_returned_and_awaited_promises() {
    resolve_ok(&format!(
        r#"
import {{ Promise }} from "std/async"
import {{ Union }} from "std"
{ERROR_TYPES}

function network(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

function protocol(): Promise<String, ProtocolError> {{
  return Promise.reject(new ProtocolError())
}}

async function combined(flag: Boolean): Promise<Union<Number, String>, Error> {{
  if (flag) {{
    return await network()
  }}
  return await protocol()
}}
"#
    ));
}

#[test]
fn catch_clauses_handle_awaited_rejections_but_returned_promises_still_escape() {
    resolve_ok(&format!(
        r#"
import {{ Promise }} from "std/async"
{ERROR_TYPES}

function request(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function handled(): Promise<Number, never> {{
  try {{
    return await request()
  }} catch (error) {{
    return 0
  }}
}}
"#
    ));

    assert_code(
        &format!(
            r#"
import {{ Promise }} from "std/async"
{ERROR_TYPES}

function request(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function notHandled(): Promise<Number, never> {{
  try {{
    return request()
  }} catch (error) {{
    return 0
  }}
}}
"#
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn keeps_promise_error_types_covariant() {
    resolve_ok(&format!(
        r#"
import {{ Promise }} from "std/async"
{ERROR_TYPES}

function narrow(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

const widened: Promise<Number, Error> = narrow()
"#
    ));
}
