use tsp::ast::*;
use tsp::{parse, resolve_source};

fn diagnostics(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

#[test]
fn resolves_type_names_across_supported_scopes() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

interface Box<T extends unknown = unknown> {
  value: T
}

namespace Models {
  export interface User extends Box<String> {}
}

type Mapper<T> = T extends Promise<infer V, infer E extends Error>
  ? V
  : T

type AwaitError<T> {
  type Result = T extends Promise<infer _, infer E extends Error> ? E : never
  return match (T) {
    Promise<infer V, infer E extends Error> => E,
    _ => never,
  }
}

type Model = Models.User
let model: Box<Model>
let user: Models.User
"#,
    );
}

#[test]
fn regular_imports_expose_both_value_and_type_bindings() {
    resolve_ok(
        r#"
import { Model } from "./models"
import * as Types from "./types"

const first: Model = []
const second: Types.Model = first
"#,
    );
}

#[test]
fn rejects_unknown_types_and_invalid_type_arguments() {
    let messages = diagnostics(
        r#"
import type { Array } from "std/collections"

type Missing<T> = UnknownType
type TooFew = Array
type TooMany = Number<String>
type ParameterArguments<T> = T<String>
type Qualified = MissingNamespace.Type
const queried: typeof missingValue = value
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find type name `UnknownType`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("type `Array` expects 1 type argument")));
    assert!(messages
        .iter()
        .any(|message| message.contains("type `Number` expects 0 type argument")));
    assert!(messages
        .iter()
        .any(|message| message.contains("type parameter `T` cannot receive type arguments")));
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find type name `MissingNamespace`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find name `missingValue`")));
}

#[test]
fn rejects_generic_merge_mismatches() {
    let messages = diagnostics(
        r#"
interface Value<T> {}
interface Value<A, B> {}
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("merges different generic parameter lists")));
}

#[test]
fn validates_type_only_export_lists_against_type_bindings() {
    resolve_ok(
        r#"
type Value = Number
export type { Value }
"#,
    );
    let messages = diagnostics("export type { Missing }");
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find exported type `Missing`")));
}

#[test]
fn resolves_qualified_namespace_types_and_rejects_missing_members() {
    resolve_ok(
        r#"
namespace Models {
  export interface User {
    id: Number
  }
}

namespace Network.Http {
  export interface Config {
    timeout: Number
  }
}

let user: Models.User
let config: Network.Http.Config
"#,
    );

    let messages = diagnostics(
        r#"
namespace Models {
  export interface User {}
}

type Missing = Models.Missing
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find type name `Models.Missing`")));
}

#[test]
fn validates_standard_library_imports_and_arity() {
    resolve_ok(
        r#"
import { Array } from "std/collections"
import type { Promise } from "std/async"
import type { ClassDeclaration, TypeNode } from "std/ast"
import { useMacroContext } from "std/ast"
import { Uint8Array } from "std/binary"

type Values = Array<Number>
let pending: Promise<Number>
let node: TypeNode
let bytes: Uint8Array
macro Inspect(subject: ClassDeclaration): ClassDeclaration {
  const context = useMacroContext()
  return subject
}
"#,
    );

    let messages = diagnostics(
        r#"
import { Missing } from "std"
import { Array } from "std"
import { TypeNode } from "std/ast"
import type { setTimeout } from "std/async"
import { Thing } from "std/core"
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("does not export `Missing`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("does not export `Array`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("`TypeNode` is a type-only export")));
    assert!(messages
        .iter()
        .any(|message| message.contains("`setTimeout` is a value-only export")));
    assert!(messages
        .iter()
        .any(|message| message.contains("unknown standard module `std/core`")));
}

#[test]
fn parses_constrained_infer_types() {
    let source_file =
        parse("type ErrorOf<T> = T extends Promise<infer V, infer E extends Error> ? E : never")
            .expect("expected constrained infer syntax to parse");
    let StatementKind::TypeAlias(type_alias) = &source_file.statements[0].kind else {
        panic!("expected a type alias");
    };
    let TypeNodeKind::Conditional { extends_type, .. } =
        &type_alias.alias_type().expect("expected an alias").kind
    else {
        panic!("expected a conditional type");
    };
    let TypeNodeKind::Named { arguments, .. } = &extends_type.kind else {
        panic!("expected a named Promise type");
    };
    let TypeNodeKind::Infer {
        name,
        constraint: Some(constraint),
    } = &arguments[1].kind
    else {
        panic!("expected a constrained infer");
    };
    assert_eq!(name.name, "E");
    assert!(matches!(constraint.kind, TypeNodeKind::Named { .. }));
}
