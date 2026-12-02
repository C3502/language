use tsp::ast::*;
use tsp::{check, parse, resolve_source, CheckPhase};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn parse_error_message(source: &str) -> String {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>()
        .join("\n")
}

fn resolve_codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .filter_map(|diagnostic| diagnostic.diagnostic.code)
        .collect()
}

#[test]
fn parses_all_confirmed_enum_member_forms() {
    let source_file = parse_ok(
        r#"
import { Transparent } from "std"
@Transparent
enum Value {
  Number
  String
  Boolean
}

enum Result<T, E> {
  Ok(value: T),
  Err(error: E),
  Empty(),
}

export enum Direction {
  Up = 0,
  Down = 1,
}

@Transparent
export enum Awaitable<T, E extends Error = never> {
  T,
  Promise<T, E>,
}
"#,
    );

    let StatementKind::Enum(value) = &source_file.statements[1].kind else {
        panic!("expected an enum declaration");
    };
    assert_eq!(value.members.len(), 3);
    assert!(value
        .members
        .iter()
        .all(|member| { member.fields.is_none() && member.initializer.is_none() }));

    let StatementKind::Enum(result) = &source_file.statements[2].kind else {
        panic!("expected an enum declaration");
    };
    assert_eq!(result.type_parameters.len(), 2);
    assert_eq!(result.members[0].fields.as_ref().expect("tagged").len(), 1);
    assert!(result.members[2]
        .fields
        .as_ref()
        .expect("tagged without fields")
        .is_empty());

    let StatementKind::Export(export) = &source_file.statements[3].kind else {
        panic!("expected an export declaration");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::Enum(direction) = &declaration.kind else {
        panic!("expected an exported enum");
    };
    assert!(direction
        .members
        .iter()
        .all(|member| { member.fields.is_none() && member.initializer.is_some() }));

    let StatementKind::Export(export) = &source_file.statements[4].kind else {
        panic!("expected an exported enum");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::Enum(awaitable) = &declaration.kind else {
        panic!("expected a transparent union enum");
    };
    assert!(matches!(
        awaitable.members[1].member_type.as_ref().map(|member| &member.kind),
        Some(TypeNodeKind::Named { arguments, .. }) if arguments.len() == 2
    ));
}

#[test]
fn rejects_invalid_enum_member_shapes() {
    let message = parse_error_message(
        r#"
enum Broken {
  Ok(value: Number) = 1
}
"#,
    );
    assert!(message.contains("tagged enum member cannot have an initializer"));
}

#[test]
fn resolves_enum_declarations_and_initializer_names() {
    let source = r#"
const start = 1
enum Direction {
  Up = start,
  Down = start + 1,
}

Direction
"#;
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

    let messages = resolve_source("enum Value { A = missing }\nValue = Value")
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot find name `missing`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("cannot assign to `Value`")));
}

#[test]
fn rejects_unknown_enum_members_in_expressions() {
    let codes = resolve_codes(
        r#"
enum Direction {
  Up = 0,
  Down = 1,
}

Direction.Missing
"#,
    );
    assert!(codes.iter().any(|code| code == "unknown-enum-member"));
}

#[test]
fn checks_tagged_enum_payload_arity() {
    let codes = resolve_codes(
        r#"
enum Result<T> {
  Ok(value: T),
  None(),
}

Result.Ok()
Result.None(1)
"#,
    );
    assert_eq!(
        codes
            .iter()
            .filter(|code| code.as_str() == "enum-payload-arity")
            .count(),
        2
    );

    let codes = resolve_codes(
        r#"
enum Result<T> {
  Ok(value: T),
  None(),
}

enum Direction {
  Up = 0,
  Down = 1,
}

import { Transparent } from "std"
@Transparent
enum Value {
  Number,
  String,
}

Result.Ok(1)
Result.None()
Direction.Up()
Value.Number()
"#,
    );
    assert!(!codes.iter().any(|code| code == "enum-payload-arity"));
    assert!(!codes.iter().any(|code| code == "unknown-enum-member"));
}

#[test]
fn checks_tagged_enum_payload_types_and_pattern_bindings() {
    let codes = resolve_codes(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

const value = Maybe.Some(1)
"#,
    );
    assert!(codes.iter().any(|code| code == "enum-payload-type"));

    let codes = resolve_codes(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

function read(value: Maybe): Number {
  return match (value) {
    Maybe.Some(payload) => {
      const wrong: String = payload
      return 1
    },
    Maybe.None() => 0,
  }
}
"#,
    );
    assert!(codes.iter().any(|code| code == "initializer-type-mismatch"));

    let codes = resolve_codes(
        r#"
enum Maybe {
  Some(value: Boolean),
  None(),
}

enum Direction {
  Up = 0,
  Down = 1,
}

const good: Maybe = Maybe.Some(true)
const bad: Maybe = Direction.Up
"#,
    );
    assert!(codes.iter().any(|code| code == "initializer-type-mismatch"));
    assert!(!codes.iter().any(|code| code == "enum-payload-type"));
}
