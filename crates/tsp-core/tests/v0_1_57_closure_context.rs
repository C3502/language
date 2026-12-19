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
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_implicit_returns_against_callback_contexts() {
    assert_code(
        r#"
function run(callback: () => Int): void {}
run(() => "text")
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
function run(callback: () => Int): void {}
run { "text" }
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"const callback: () => Int = () => "text""#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
function run(callback: () => Int): void {}
run(() => { "text" })
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
function run(callback: () => Int): void {}
run((): String => "text")
"#,
        "return-type-mismatch",
    );
}

#[test]
fn accepts_compatible_and_void_discarding_callbacks() {
    resolve_ok(
        r#"
function run(callback: () => Int): void {}
run(() => 1)
run(() => { 1 })
run { 1 }

const callback: () => Int = () => 1
const blockCallback: () => Int = () => { 1 }
const discard: () => void = () => 1
const empty: () => Int = () => {
  return 1
}
"#,
    );
}

#[test]
fn validates_trailing_closure_as_a_regular_callback_argument() {
    assert_code(
        r#"
function run(callback: () => Int): void {}
run { "text" }
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
function run(callback: () => Int): void {}
run((value: Int) => 1)
"#,
        "argument-type",
    );

    resolve_ok(
        r#"
function run(callback: () => Int): void {}
run { 1 }
"#,
    );
}
