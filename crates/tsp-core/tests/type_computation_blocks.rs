use tsp::{check, parse, CheckDiagnostic, CheckPhase};

fn diagnostics(source: &str) -> Vec<CheckDiagnostic> {
    check(source).diagnostics
}

fn resolve_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ngot: {:?}",
        diagnostics
            .iter()
            .map(|diagnostic| (
                diagnostic.phase,
                diagnostic.diagnostic.code.as_deref(),
                diagnostic.diagnostic.to_string()
            ))
            .collect::<Vec<_>>()
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some(expected)),
        "expected diagnostic code `{expected}` for:\n{source}\ngot: {:?}",
        diagnostics
            .iter()
            .map(|diagnostic| (
                diagnostic.phase,
                diagnostic.diagnostic.code.as_deref(),
                diagnostic.diagnostic.to_string()
            ))
            .collect::<Vec<_>>()
    );
}

#[test]
fn parses_and_checks_type_computation_blocks() {
    resolve_ok(
        r#"
import { Union } from "std"
import { Promise } from "std/async"

type Select<T> {
  if (T instanceof String) {
    return Number
  } else {
    return String
  }
}

type Unwrap<T> {
  return match (T) {
    Promise<infer V, infer E> => {
      yield Unwrap<V>
    },
    _ => T,
  }
}

type Local<T> {
  type Saved = T
  return Saved
}

const selected: Select<String> = 1
const unwrapped: Unwrap<Promise<Promise<Number>>> = 1
const local: Local<Number> = 1
const union: Union<Number, String> = "value"
"#,
    );
}

#[test]
fn supports_namespace_qualified_and_imported_type_computations() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { Awaited as Unwrap, AwaitedError } from "std/async"

class NetError extends Error {}

namespace Meta {
  export type Unwrap<T> {
    return match (T) {
      Promise<infer V, infer E> => V,
      _ => T,
    }
  }
}

type LocalResult = Meta.Unwrap<Promise<Number, NetError>>
type ImportedResult = Unwrap<Promise<String, NetError>>
type ImportedError = AwaitedError<Promise<Number, NetError>>

const result: LocalResult = 1
const imported: ImportedResult = "value"
const error: ImportedError = new NetError()
"#,
    );
}

#[test]
fn declaration_bound_accepts_provable_return_paths() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

type FromConstraint<T extends Error>: Error {
  return T
}

type NarrowedInstanceOf<T>: Error {
  if (T instanceof Error) {
    return T
  } else {
    return Error
  }
}

type NarrowedEqual<T>: Error {
  if (T == Error) {
    return T
  } else {
    return never
  }
}

type AwaitedError<T>: Error {
  return match (T) {
    Promise<infer V, infer E> => E,
    _ => never,
  }
}

type RecursiveError<T>: Error {
  return match (T) {
    Promise<infer V, infer E> => RecursiveError<V>,
    _ => never,
  }
}
"#,
    );
}

#[test]
fn declaration_bound_rejects_unprovable_return_paths() {
    for source in [
        r#"
import { Error } from "std"

type Bad<T>: Error {
  return String
}
"#,
        r#"
import { Error } from "std"

type Unproven<T>: Error {
  return T
}
"#,
        r#"
import { Error } from "std"

type Partial<T>: Error {
  if (T instanceof Error) {
    return T
  } else {
    return Number
  }
}
"#,
    ] {
        let diagnostics = diagnostics(source);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.diagnostic.code.as_deref() == Some("type-computation-return-bound")
                    && diagnostic.phase == CheckPhase::Resolve
            }),
            "expected type-computation-return-bound for:\n{source}\ngot: {:?}",
            diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.phase,
                    diagnostic.diagnostic.code.as_deref(),
                    diagnostic.diagnostic.to_string()
                ))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn concrete_instantiation_does_not_widen_to_the_declaration_bound() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

class NetError extends Error {}

type AwaitedError<T>: Error {
  return match (T) {
    Promise<infer V, infer E> => E,
    _ => never,
  }
}

type Concrete = AwaitedError<Promise<Number, NetError>>
const concrete: Concrete = new NetError()
"#,
    );

    assert_code(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

class NetError extends Error {}

type AwaitedError<T>: Error {
  return match (T) {
    Promise<infer V, infer E> => E,
    _ => never,
  }
}

type Concrete = AwaitedError<Promise<Number, NetError>>
const concrete: Concrete = new Error("base")
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn unresolved_generic_instantiations_satisfy_the_bound_in_constraints() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { Awaited, AwaitedError } from "std/async"

function handle<T>(value: Promise<Awaited<T>, AwaitedError<T>>): void {}

function nested<T>(value: Promise<T, AwaitedError<T>>): void {}
"#,
    );
}

#[test]
fn rejects_bounds_on_plain_type_aliases() {
    for source in ["type Bad: Error = NetError", "type Bad<T>: Error = T"] {
        let diagnostics = parse(source).expect_err(source);
        assert!(
            diagnostics.iter().any(|diagnostic| diagnostic
                .to_string()
                .contains("a plain type alias cannot declare a return type constraint")),
            "unexpected diagnostics for {source}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_nested_type_computation_blocks() {
    for source in [
        r#"
type Outer<T> {
  type Inner<U> {
    return U
  }
  return Inner<T>
}
"#,
        r#"
type Outer<T> {
  if (T instanceof String) {
    type Inner: Number {
      return Number
    }
    return Inner
  } else {
    return T
  }
}
"#,
    ] {
        let messages = parse(source)
            .expect_err(source)
            .into_iter()
            .map(|diagnostic| diagnostic.to_string())
            .collect::<Vec<_>>();
        assert!(
            messages
                .iter()
                .any(|message| message.contains("nested type computation blocks are not allowed")),
            "unexpected diagnostics for {source}: {messages:?}"
        );
    }
}

#[test]
fn rejects_type_computation_forms_inside_interfaces() {
    for source in [
        "interface Bad<T> { return T }",
        "interface Bad<T> { type Hidden = T; value: Number }",
        "interface Bad<T> { if (T instanceof String) { return String } else { return Number } }",
        "interface Bad<T> { { return T } }",
    ] {
        assert!(
            parse(source).is_err(),
            "expected interface form to be rejected: {source}"
        );
    }
}
