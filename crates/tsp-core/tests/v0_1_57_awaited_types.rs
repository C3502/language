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
import { Error } from "std"
import type { Awaited, AwaitedError } from "std/types"

class ErrA extends Error {}
class ErrB extends Error {}
class ErrC extends Error {}

type Deep = Promise<Promise<Promise<Int, ErrA>, ErrB>, ErrC>

const deeplyAwaited: Awaited<Deep> = 1
const outerError: AwaitedError<Deep> = new ErrC()
const middleError: AwaitedError<Deep> = new ErrB()
const innerError: AwaitedError<Deep> = new ErrA()

type Mixed = Promise<Promise<Int, ErrA> | Boolean, ErrC>

const mixedNumber: Awaited<Mixed> = 1
const mixedBoolean: Awaited<Mixed> = true
const mixedPromiseError: AwaitedError<Mixed> = new ErrA()
const mixedOuterError: AwaitedError<Mixed> = new ErrC()

const plain: Awaited<String> = "plain"
const plainBranch: Awaited<Promise<Int, ErrA> | Boolean> = false
const deduplicatedError: AwaitedError<Promise<Int, ErrA> | Boolean> = new ErrA()
"#,
    );

    assert_code(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
import type { Awaited } from "std/types"
class ErrA extends Error {}
const wrong: Awaited<Promise<Int, ErrA>> = "one"
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
import type { AwaitedError } from "std/types"
class ErrA extends Error {}
const wrong: AwaitedError<Promise<Int, ErrA>> = true
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { AwaitedError } from "std/types"
class ErrA extends Error {}
const wrong: AwaitedError<Promise<Int, ErrA> | Boolean> = true
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn computes_awaited_types_for_non_promises_and_never_errors() {
    resolve_ok(
        r#"
import type { Awaited } from "std/types"

type Plain = Awaited<Int>
const value: Plain = 1
"#,
    );

    assert_code(
        r#"
import type { AwaitedError } from "std/types"
const impossible: AwaitedError<Int> = 1
"#,
        "initializer-type-mismatch",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn computes_awaited_types_through_standard_namespace_imports() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
import * as stdAsync from "std/async"
import { Error } from "std"

class ErrA extends Error {}

const value: stdAsync.Awaited<Promise<Int, ErrA>> = 1
const rejection: stdAsync.AwaitedError<Promise<Int, ErrA>> = new ErrA()
"#,
    );
}

#[test]
fn distributes_awaited_types_over_transparent_enum_members() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
import type { Awaitable } from "std/types"
import { Error } from "std"
import type { Awaited, AwaitedError } from "std/types"

class ErrA extends Error {}
class ErrB extends Error {}

type Nested = Awaitable<Promise<Int, ErrA>, ErrB>

const value: Awaited<Nested> = 1
const innerError: AwaitedError<Nested> = new ErrA()
const outerError: AwaitedError<Nested> = new ErrB()
"#,
    );

    assert_code(
        r#"
import type { Awaitable } from "std/types"
import { Error } from "std"
import type { AwaitedError } from "std/types"
class ErrA extends Error {}
const wrong: AwaitedError<Awaitable<Int, ErrA>> = true
"#,
        "initializer-type-mismatch",
    );
}
