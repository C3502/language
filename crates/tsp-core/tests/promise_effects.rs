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

function request(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function load(): Promise<Int, Error> {{
  return await request()
}}

async function forwarded(): Promise<Int, Error> {{
  return request()
}}
"#
    ));

    assert_code(
        &format!(
            r#"
import {{ Promise }} from "std/async"

{ERROR_TYPES}

function request(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function load(): Promise<Int, ProtocolError> {{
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

{ERROR_TYPES}

function network(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

function protocol(): Promise<String, ProtocolError> {{
  return Promise.reject(new ProtocolError())
}}

async function combined(flag: Boolean): Promise<Int | String, Error> {{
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

function request(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function handled(): Promise<Int, never> {{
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

function request(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

async function notHandled(): Promise<Int, never> {{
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

function narrow(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

const widened: Promise<Int, Error> = narrow()
"#
    ));
}

fn finally_source(body: &str) -> String {
    format!(
        r#"
import {{ Promise }} from "std/async"
{ERROR_TYPES}

function request(): Promise<Int, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

{body}
"#
    )
}

#[test]
fn finally_overrides_pending_rejections_when_every_path_exits() {
    resolve_ok(&finally_source(
        r#"
async function recover(flag: Boolean): Promise<Int, never> {
  try {
    await request()
  } catch (error) {
    const network: NetworkError = error
    await Promise.reject(new ProtocolError())
  } finally {
    if (flag) { return 1 }
    else { return 2 }
  }
}

async function forward(): Promise<Int, never> {
  try { return request() }
  finally { return 1 }
}

async function inferred() {
  try { return request() }
  finally { return 1 }
}

const accepted: Promise<Int, never> = inferred()
"#,
    ));
}

#[test]
fn finally_keeps_pending_rejections_when_it_can_complete_normally() {
    let body = r#"
async function recover(flag: Boolean): Promise<Int, NetworkError> {
  try { return await request() }
  finally { if (flag) { return 1 } }
}
"#;
    resolve_ok(&finally_source(body));
    assert_code(
        &finally_source(&body.replace("Promise<Int, NetworkError>", "Promise<Int, never>")),
        "promise-error-mismatch",
    );
}

#[test]
fn finally_propagates_its_own_rejection_when_await_never_succeeds() {
    let body = r#"
async function fail(): Promise<Int, ProtocolError> {
  try { return await request() }
  finally { await Promise.reject(new ProtocolError()) }
}
"#;
    resolve_ok(&finally_source(body));
    assert_code(
        &finally_source(&body.replace("Promise<Int, ProtocolError>", "Promise<Int, never>")),
        "promise-error-mismatch",
    );
}

#[test]
fn finally_loop_jumps_override_rejections_only_when_they_leave_the_block() {
    resolve_ok(&finally_source(
        r#"
async function exits(flag: Boolean): Promise<void, never> {
  while (true) {
    try { await request() }
    finally {
      if (flag) { break }
      else { continue }
    }
  }
}
"#,
    ));
    assert_code(
        &finally_source(
            r#"
async function fallsThrough(): Promise<void, never> {
  try { await request() }
  finally { while (true) { break } }
}
"#,
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn only_surviving_rejections_are_visible_in_an_outer_catch() {
    resolve_ok(&finally_source(
        r#"
async function recover(): Promise<Int, never> {
  try {
    try { return await request() }
    finally { await Promise.reject(new ProtocolError()) }
  } catch (error) {
    const protocol: ProtocolError = error
    return 1
  }
}
"#,
    ));
}

#[test]
fn finally_keeps_rejections_recorded_before_the_try_statement() {
    assert_code(
        &finally_source(
            r#"
async function recover(): Promise<Int, never> {
  await request()
  try { await request() }
  finally { return 1 }
}
"#,
        ),
        "promise-error-mismatch",
    );
}
