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

const PROMISE_ERRORS: &str = r#"
import { Error } from "std"

class NetworkError extends Error {}
class ProtocolError extends Error {}
"#;

fn promise_source(body: &str) -> String {
    format!(
        r#"
import {{ Promise }} from "std/async"
{PROMISE_ERRORS}

function request(): Promise<Number, NetworkError> {{
  return Promise.reject(new NetworkError())
}}

{body}
"#
    )
}

#[test]
fn only_matching_unconditional_catches_handle_awaited_rejections() {
    resolve_ok(&promise_source(
        r#"
async function untypedCatch(): Promise<Number, never> {
  try {
    return await request()
  } catch (error) {
    return 0
  }
}

async function baseClassCatch(): Promise<Number, never> {
  try {
    return await request()
  } catch (error: Error) {
    return 0
  }
}
"#,
    ));

    assert_code(
        &promise_source(
            r#"
async function incompatibleCatch(): Promise<Number, never> {
  try {
    return await request()
  } catch (error: ProtocolError) {
    return 0
  }
}
"#,
        ),
        "promise-error-mismatch",
    );

    assert_code(
        &promise_source(
            r#"
async function guardedCatch(): Promise<Number, never> {
  try {
    return await request()
  } catch (error: NetworkError) if (false) {
    return 0
  }
}
"#,
        ),
        "promise-error-mismatch",
    );
}

#[test]
fn substitutes_generic_interface_parents_for_implements_members() {
    resolve_ok(
        r#"
interface Named {
  name: String
}

interface Aged {
  age: Number
}

interface Combined<A, B> extends A, B {}

class User implements Combined<Named, Aged> {
  name: String = ""
  age: Number = 1
}
"#,
    );

    assert_code(
        r#"
interface Named {
  name: String
}

interface Aged {
  age: Number
}

interface Combined<A, B> extends A, B {}

class User implements Combined<Named, Aged> {
  name: String = ""
}
"#,
        "implements-member-missing",
    );
}

#[test]
fn rejects_non_object_contracts_inside_transparent_implements() {
    assert_code(
        r#"
import { Transparent } from "std/ast"

interface Callback {
  (value: Number): String
}

interface Named {
  name: String
}

@Transparent
interface Both<A, B> extends A, B {}

class Invalid implements Both<Callback, Named> {
  name: String = ""
}
"#,
        "implements-transparent-invalid",
    );

    resolve_ok(
        r#"
import { External } from "./external"
import { Transparent } from "std/ast"

interface Named {
  name: String
}

@Transparent
interface Wrap<T> extends T {}

class ExternalUser implements Wrap<External> {}

class NamedUser implements Wrap<Named> {
  name: String = ""
}
"#,
    );
}

#[test]
fn rejects_arguments_that_only_satisfy_one_side_of_an_intersection() {
    assert_code(
        r#"
import type { Intersection } from "std"

interface A {
  value: String
}

interface B {
  value: Number
}

function accept(value: Intersection<A, B>): void {}

function pass(value: A): void {
  accept(value)
}
"#,
        "argument-type",
    );
}

#[test]
fn resolves_qualified_transparent_interface_constraints() {
    resolve_ok(
        r#"
import { Transparent } from "std/ast"

namespace Contracts {
  export interface Named {
    name: String
  }

  @Transparent
  export interface Shape extends Named {}
}

class User implements Contracts.Shape {
  name: String = ""
}
"#,
    );
}

#[test]
fn finds_for_of_elements_through_interface_inheritance() {
    resolve_ok(
        r#"
import type { Iterable } from "std/collections"

interface Seq<T> extends Iterable<T> {}
interface DeeperSeq<T> extends Seq<T> {}

function first(values: DeeperSeq<Number>): Number {
  for (const value of values) {
    const number: Number = value
    return number
  }
  return 0
}
"#,
    );
}

#[test]
fn promise_resolve_preserves_nested_rejection_types() {
    resolve_ok(&promise_source(
        r#"
const preserved: Promise<Number, NetworkError> = Promise.resolve(request())
const widened: Promise<Number, Error> = Promise.resolve(request())
"#,
    ));

    assert_code(
        &promise_source(
            r#"
const lost: Promise<Number, never> = Promise.resolve(request())
"#,
        ),
        "initializer-type-mismatch",
    );
}
