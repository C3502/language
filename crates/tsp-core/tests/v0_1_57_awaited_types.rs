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
fn computes_deeply_nested_and_union_awaited_types() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
import { Union } from "std"
import type { Awaited, AwaitedError } from "std/async"

type Deep = Promise<Promise<Promise<Number, String>, Boolean>, BigInt>

const deeplyAwaited: Awaited<Deep> = 1
const outerError: AwaitedError<Deep> = 1n
const middleError: AwaitedError<Deep> = true
const innerError: AwaitedError<Deep> = "inner"

type Mixed = Promise<Union<Promise<Number, String>, Boolean>, BigInt>

const mixedNumber: Awaited<Mixed> = 1
const mixedBoolean: Awaited<Mixed> = true
const mixedPromiseError: AwaitedError<Mixed> = "inner"
const mixedOuterError: AwaitedError<Mixed> = 1n

const plain: Awaited<String> = "plain"
const plainBranch: Awaited<Union<Promise<Number, String>, Boolean>> = false
const deduplicatedError: AwaitedError<Union<Promise<Number, String>, Boolean>> = "error"
"#,
    );

    assert_code(
        r#"
import { Promise } from "std/async"
import type { Awaited } from "std/async"
const wrong: Awaited<Promise<Number, String>> = "one"
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
import type { AwaitedError } from "std/async"
const wrong: AwaitedError<Promise<Number, String>> = true
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Union } from "std"
import { Promise } from "std/async"
import type { AwaitedError } from "std/async"
const wrong: AwaitedError<Union<Promise<Number, String>, Boolean>> = true
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn computes_awaited_types_for_non_promises_and_never_errors() {
    resolve_ok(
        r#"
import type { Awaited } from "std/async"

type Plain = Awaited<Number>
const value: Plain = 1
"#,
    );

    assert_code(
        r#"
import type { AwaitedError } from "std/async"
const impossible: AwaitedError<Number> = 1
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn computes_awaited_types_through_standard_namespace_imports() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
import * as stdAsync from "std/async"

const value: stdAsync.Awaited<Promise<Number, String>> = 1
const rejection: stdAsync.AwaitedError<Promise<Number, String>> = "error"
"#,
    );
}

#[test]
fn distributes_awaited_types_over_transparent_enum_members() {
    resolve_ok(
        r#"
import { Awaitable, Promise } from "std/async"
import type { Awaited, AwaitedError } from "std/async"

type Nested = Awaitable<Promise<Number, String>, Boolean>

const value: Awaited<Nested> = 1
const innerError: AwaitedError<Nested> = "inner"
const outerError: AwaitedError<Nested> = true
"#,
    );

    assert_code(
        r#"
import { Awaitable } from "std/async"
import type { AwaitedError } from "std/async"
const wrong: AwaitedError<Awaitable<Number, String>> = true
"#,
        "initializer-type-mismatch",
    );
}
