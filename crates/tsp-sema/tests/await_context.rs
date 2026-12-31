use tsp_diagnostics::{render_all, Severity};
use tsp_sema::{check_file, TypeCheckOutput};

const PRELUDE: &str = r#"
import type { Promise } from "std/async";
import type { Error } from "std";
async function produce(): Promise<Int, Error> { return 1; }
"#;

const AWAIT_MESSAGE: &str = "`await` is only allowed in an async function or at module top level";
const FOR_AWAIT_MESSAGE: &str =
    "`for await` is only allowed in an async function or at module top level";

fn source(body: &str) -> String {
    format!("{PRELUDE}\n{body}")
}

fn check_clean(body: &str) -> TypeCheckOutput {
    let source = source(body);
    let output = check_file("/entry.tsp", &source);
    assert!(
        !output.has_errors(),
        "expected a clean type check, got:\n{}",
        render_all(&output.all_diagnostics(), &output.analysis.sources)
    );
    output
}

fn check_errors(body: &str, expected: &[(&str, &str)]) -> TypeCheckOutput {
    let source = source(body);
    let output = check_file("/entry.tsp", &source);
    let rendered = render_all(&output.all_diagnostics(), &output.analysis.sources);
    let mut actual: Vec<(String, String)> = output
        .all_diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| {
            (
                diagnostic.code.unwrap_or_default().into_owned(),
                diagnostic.message,
            )
        })
        .collect();
    let mut expected: Vec<(String, String)> = expected
        .iter()
        .map(|(code, message)| ((*code).to_string(), (*message).to_string()))
        .collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected, "unexpected diagnostics:\n{rendered}");
    output
}

fn check_await_rejected(body: &str) {
    check_errors(body, &[("E3075", AWAIT_MESSAGE)]);
}

fn check_for_await_rejected(body: &str) {
    check_errors(body, &[("E3075", FOR_AWAIT_MESSAGE)]);
}

#[test]
fn await_is_rejected_in_synchronous_contexts() {
    for body in [
        "function f() { const value = await produce(); }",
        "class C { m() { const value = await produce(); } }",
        "class C { constructor() { const value = await produce(); } }",
        "const f = () => { const value = await produce(); };",
        "const f = () => await produce();",
        "function* f() { const value = await produce(); yield value; }",
        "const f = function* () { const value = await produce(); yield value; };",
        "class C { value = await produce(); }",
        "class C { value: Int = await produce(); }",
        "class C { static value = await produce(); }",
        "class C { get value(): Int { return await produce(); } }",
        "class C { set value(next: Int) { const value = await produce(); } }",
        "macro m(): Int { const value = await produce(); return value; }",
        "function f(value: Int = await produce()) {}",
        "async function f(value: Int = await produce()) {}",
    ] {
        check_await_rejected(body);
    }
}

#[test]
fn for_await_is_rejected_in_synchronous_contexts() {
    for body in [
        "function f() { for await (const item of [1, 2]) {} }",
        "class C { m() { for await (const item of [1, 2]) {} } }",
        "class C { constructor() { for await (const item of [1, 2]) {} } }",
        "const f = () => { for await (const item of [1, 2]) {} };",
        "function* f() { for await (const item of [1, 2]) {} }",
        "const f = function* () { for await (const item of [1, 2]) {} };",
        "class C { value = () => { for await (const item of [1, 2]) {} }; }",
        "class C { get value(): Int { for await (const item of [1, 2]) {} return 1; } }",
        "class C { set value(next: Int) { for await (const item of [1, 2]) {} } }",
        "macro m(): Int { for await (const item of [1, 2]) {} return 1; }",
    ] {
        check_for_await_rejected(body);
    }
}

#[test]
fn class_initializers_override_an_enclosing_async_context() {
    check_errors(
        r#"
async function outer() {
  class C {
    field = await produce();
    static staticField = await produce();
  }
}
"#,
        &[("E3075", AWAIT_MESSAGE), ("E3075", AWAIT_MESSAGE)],
    );
}

#[test]
fn await_is_allowed_in_async_contexts_and_at_module_top_level() {
    for body in [
        r#"
async function f() {
  const value = await produce();
  for await (const item of [1, 2]) {}
}
"#,
        r#"
class C {
  async m() {
    const value = await produce();
    for await (const item of [1, 2]) {}
  }
}
"#,
        r#"
const f = async () => {
  const value = await produce();
  for await (const item of [1, 2]) {}
};
"#,
        "const f = async () => await produce();",
        r#"
async function* f() {
  const value = await produce();
  yield value;
  for await (const item of [1, 2]) {}
}
"#,
        r#"
const f = async function* () {
  const value = await produce();
  yield value;
  for await (const item of [1, 2]) {}
};
"#,
        r#"
async macro m(): Int {
  const value = await produce();
  for await (const item of [1, 2]) {}
  return value;
}
"#,
        r#"
const value = await produce();
for await (const item of [1, 2]) {}
"#,
    ] {
        check_clean(body);
    }
}

#[test]
fn field_initializers_can_use_await_inside_nested_async_arrows() {
    check_clean(
        r#"
class C {
  load = async () => {
    const value = await produce();
    for await (const item of [1, 2]) {}
    return value;
  };
}
"#,
    );
}

#[test]
fn trailing_closures_report_e3042_for_await_and_for_await() {
    check_errors(
        r#"
interface Thunk {
  (): Int;
}
interface LoopThunk {
  (): void;
}
function evaluate(thunk: Thunk): Int { return thunk(); }
function evaluateLoop(thunk: LoopThunk): void { thunk(); }
async function outer() {
  const value = evaluate { await produce() };
  evaluateLoop { for await (const item of [1, 2]) {} };
}
"#,
        &[
            (
                "E3042",
                "`await` is not allowed directly inside a trailing closure",
            ),
            (
                "E3042",
                "`for await` is not allowed directly inside a trailing closure",
            ),
        ],
    );
}

#[test]
fn async_arrows_nested_in_sync_functions_are_allowed() {
    check_clean(
        r#"
function outer() {
  const f = async () => {
    const value = await produce();
    for await (const item of [1, 2]) {}
    return value;
  };
}
"#,
    );
}

#[test]
fn synchronous_arrows_nested_in_async_functions_are_rejected() {
    check_errors(
        r#"
async function outer() {
  const f = () => {
    const value = await produce();
    for await (const item of [1, 2]) {}
  };
}
"#,
        &[("E3075", AWAIT_MESSAGE), ("E3075", FOR_AWAIT_MESSAGE)],
    );
}
