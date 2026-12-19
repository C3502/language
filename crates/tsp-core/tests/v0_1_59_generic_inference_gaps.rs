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
fn contextual_return_type_precedes_a_default_type_argument() {
    resolve_ok(
        r#"
declare function make<T = Int>(): T

const text: String = make()
const count: Int = make()
"#,
    );
}

#[test]
fn constraints_are_used_as_an_inference_fallback() {
    resolve_ok(
        r#"
declare function make<T extends Int>(): T

const inferred = make()
const assigned: Int = make()
"#,
    );

    assert_code(
        r#"
declare function make<T extends Int = Int>(): T

const text: String = make()
"#,
        "type-argument-constraint",
    );
}

#[test]
fn generic_inference_preserves_literal_argument_types() {
    resolve_ok(
        r#"
declare function identity<T>(value: T): T

const one: 1 = identity(1)
const text: "x" = identity("x")
const enabled: true = identity(true)
"#,
    );
}

#[test]
fn infers_heterogeneous_and_empty_tuple_tails() {
    resolve_ok(
        r#"
declare function tail<T>(input: [Int, ...T]): T
declare const input: [Int, String, Boolean]
declare const singleton: [Int]
const result = tail(input)
const both: [String, Boolean] = result
const empty = tail(singleton)
const none: [] = empty
"#,
    );
}

#[test]
fn conflicting_literal_arguments_still_require_a_common_type() {
    assert_code(
        r#"
declare function pair<T>(first: T, second: T): [T, T]

const values = pair(1, "x")
"#,
        "generic-inference",
    );
}
