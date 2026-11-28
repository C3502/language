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
interface Box<T extends unknown = unknown> {
  value: T
}

namespace Models {
  export interface User extends Box<String> {}
}

type Mapper<T> = T extends Promise<infer V, infer E extends Error>
  ? V
  : T

interface AwaitError<T> {
  type Result = T extends Promise<infer _, infer E extends Error> ? E : never
  return match (T) {
    Promise<infer V, infer E extends Error> => E,
    _ => never,
  }
}

type Model = Models.User
const model: Box<Model> = []
const user: Models.User = model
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
fn parses_constrained_infer_types() {
    let source_file =
        parse("type ErrorOf<T> = T extends Promise<infer V, infer E extends Error> ? E : never")
            .expect("expected constrained infer syntax to parse");
    let StatementKind::TypeAlias(type_alias) = &source_file.statements[0].kind else {
        panic!("expected a type alias");
    };
    let TypeNodeKind::Conditional { extends_type, .. } = &type_alias.type_node.kind else {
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
