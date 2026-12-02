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

#[test]
fn object_is_uses_samevalue_without_equatable() {
    resolve_ok(
        r#"
import { Object } from "std"
import type { Equatable } from "std/operator"

const value: Number = 1
const nan: Boolean = Object.is(value, value)
const positiveZero: Boolean = Object.is(0, -0)

class Token implements Equatable<Token> {
  equals(other: Token): Boolean {
    return true
  }
}

const left = new Token()
const right = new Token()
const identity: Boolean = Object.is(left, right)
"#,
    );
}

#[test]
fn hashable_cloneable_and_weakref_use_standard_member_contracts() {
    resolve_ok(
        r#"
import { WeakRef } from "std"
import type { Hashable, Cloneable } from "std"

declare class BoxedNumber {
  value: Number
}

class Key implements Hashable {
  equals(other: Key): Boolean {
    return true
  }

  hashCode(): Number {
    return 1
  }
}

class Copy implements Cloneable<Copy> {
  clone(): Copy {
    return this
  }
}

const key = new Key()
const copy = new Copy()
const hash: Number = key.hashCode()
const cloned: Copy = copy.clone()
const ref = new WeakRef(key)
const dereferenced = ref.deref()
const boxed = new WeakRef(new BoxedNumber())
const maybeBoxed = boxed.deref()
"#,
    );
}

#[test]
fn enforces_standard_library_generic_constraints() {
    for source in [
        r#"
import type { WeakRef } from "std"
let weak: WeakRef<Number>
"#,
        r#"
import { WeakRef } from "std"
const weak = new WeakRef(1)
"#,
        r#"
import { WeakRef } from "std"
const weak = new WeakRef<Number>(1)
"#,
        r#"
import type { Promise } from "std/async"
let promise: Promise<Number, String>
"#,
    ] {
        assert_code(source, "type-argument-constraint");
    }

    resolve_ok(
        r#"
import { Error, SuppressedError, TypeError, WeakRef } from "std"
import type { Promise } from "std/async"

class Token {}

const token = new Token()
let weak: WeakRef<Token>
const ref = new WeakRef(token)
let promise: Promise<Number, Error>
let typedPromise: Promise<Number, TypeError>
let suppressedPromise: Promise<Number, SuppressedError<Error, Error>>
"#,
    );
}

#[test]
fn string_traversal_methods_have_distinct_iteration_types() {
    resolve_ok(
        r#"
const text = "a"
for (const unit of text.codeUnits()) {
  const code: Number = unit
}
for (const point of text.codePoints()) {
  const value: String = point
}
for (const cluster of text.graphemes()) {
  const value: String = cluster
}
"#,
    );
}

#[test]
fn logical_not_protocol_is_used_through_unary_operators() {
    resolve_ok(
        r#"
import type { LogicalNot } from "std/operator"

class Flag implements LogicalNot {
  not(): Boolean {
    return true
  }
}

const flag = new Flag()
const result: Boolean = !flag
"#,
    );
}

#[test]
fn function_values_cannot_be_rebound_via_prototype_helpers() {
    for source in [
        "function run(): void {}\nrun.call(undefined)",
        "function run(): void {}\nrun.apply(undefined, [])",
        "function run(): void {}\nrun.bind(undefined)",
        "const run = () => {}\nrun.bind(undefined)",
    ] {
        assert_code(source, "function-prototype-api");
    }

    resolve_ok(
        r#"
class Runner {
  run(): void {}
}

const runner = new Runner()
const method = runner.run
method()
"#,
    );
}

#[test]
fn unannotated_generators_infer_common_yield_type_and_disposable_identity() {
    resolve_ok(
        r#"
import type { Generator } from "std/collections"

function* values() {
  yield 1
  yield 2
}

const generated = values()
const sequence: Generator<Number> = generated
"#,
    );
}

#[test]
fn unannotated_generators_require_common_yield_type() {
    assert_code(
        r#"
function* values() {
  yield 1
  yield "two"
}
"#,
        "return-type-inference",
    );
}

#[test]
fn annotated_generators_check_each_yield_value() {
    resolve_ok(
        r#"
import type { Generator } from "std/collections"

function* values(): Generator<Number> {
  yield 1
  yield 2
}
"#,
    );
    assert_code(
        r#"
import type { Generator } from "std/collections"

function* values(): Generator<Number> {
  yield 1
  yield "two"
}
"#,
        "yield-type-mismatch",
    );
}
