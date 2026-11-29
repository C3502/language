use tsp::{check, CheckPhase};

fn assert_ok(source: &str) {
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
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn tuple_match_checks_finite_boolean_combinations_recursively() {
    assert_code(
        r#"
function classify(value: [Boolean, Boolean]): Number {
  return match (value) {
    [true, true] => 1,
    [true, false] => 2,
    [false, true] => 3,
  }
}
"#,
        "non-exhaustive-match",
    );

    assert_ok(
        r#"
function classify(value: [Boolean, Boolean]): Number {
  return match (value) {
    [true, true] => 1,
    [true, false] => 2,
    [false, true] => 3,
    [false, false] => 4,
  }
}

function guarded(value: [Boolean, Boolean]): Number {
  return match (value) {
    [_, _] => 0,
  }
}
"#,
    );
}

#[test]
fn tuple_match_does_not_treat_dynamic_sequences_as_finite() {
    assert_ok(
        r#"
import { Array } from "std/collections"

function first(items: Array<Boolean>): Number {
  return match (items) {
    [] => 0,
    _ => 1,
  }
}

function tagged(value: [Number, Boolean]): Number {
  return match (value) {
    [_, true] => 1,
    [_, false] => 2,
  }
}
"#,
    );
}

#[test]
fn rejects_non_exhaustive_open_tuple_matches() {
    assert_code(
        r#"
function choose(value: [Number, Boolean]): Number {
  return match (value) {
    [_, true] => 1,
  }
}
"#,
        "non-exhaustive-match",
    );

    assert_ok(
        r#"
function choose(value: [Number, Boolean]): Number {
  return match (value) {
    [_, true] => 1,
    [_, false] => 2,
  }
}

function ignore(value: [Number, String]): Number {
  return match (value) {
    [_, _] => 1,
  }
}
"#,
    );
}

#[test]
fn promise_reject_requires_an_error_subtype() {
    assert_code(
        r#"
import { Promise } from "std/async"
import { Error } from "std"

const rejected = Promise.reject("not an error")
"#,
        "argument-type",
    );

    assert_ok(
        r#"
import { Promise } from "std/async"
import { Error } from "std"

class NetworkError extends Error {}

const rejected = Promise.reject(new NetworkError())
"#,
    );
}

#[test]
fn type_match_distributes_transparent_union_enum_members() {
    assert_ok(
        r#"
import { Union } from "std"

interface Pick<T> {
  return match (T) {
    Number => String,
    String => Number,
    _ => never,
  }
}

type Result = Pick<Union<Number, String>>

const number: Result = 1
const string: Result = "value"
"#,
    );

    assert_code(
        r#"
import { Union } from "std"

interface Pick<T> {
  return match (T) {
    Number => String,
    String => Number,
    _ => never,
  }
}

type Result = Pick<Union<Number, String>>

const number: Result = 1
const string: Result = "value"
const wrong: Number = string
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn typeof_import_exposes_module_namespace_types() {
    let diagnostics = check(
        r#"
import * as Lib from "./lib"

type Module = typeof import("./lib")

export const count: Module.count = 1
export const box: Module.Box = new Lib.Box()
export type Alias = Module.Alias
"#,
    )
    .diagnostics;
    assert!(
        diagnostics.is_empty(),
        "a type query import must not be treated as an unknown module in single-file resolution: {diagnostics:#?}"
    );
}

#[test]
fn rejects_runtime_calls_to_the_std_macro_context_function() {
    for source in [
        r#"import { useMacroContext } from "std/ast"
const context = useMacroContext()"#,
        r#"import { useMacroContext as context } from "std/ast"
function read(): void { (context)() }"#,
        r#"import * as Ast from "std/ast"
const context = (Ast).useMacroContext()"#,
    ] {
        let diagnostics = check(source).diagnostics;
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.phase == CheckPhase::Validate
                    && diagnostic.diagnostic.code.as_deref() == Some("invalid-macro-context")
            }),
            "{source}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn permits_macro_context_inside_expansion_and_respects_shadowing() {
    assert_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { useMacroContext as context } from "std/ast"

macro Inspect(subject: ClassDeclaration): ClassDeclaration {
  const sourceFile = context().getSourceFile()
  return subject
}

@Inspect
class Subject {}

function useMacroContext(): Number { return 42 }
const value = useMacroContext()

function run(context: () => Number): Number {
  return context()
}
"#,
    );
}
