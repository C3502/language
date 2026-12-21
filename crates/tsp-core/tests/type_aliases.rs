use tsp::ast::*;
use tsp::{parse, resolve_source};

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

fn parse_error_messages(source: &str) -> Vec<String> {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.to_string())
        .collect()
}

#[test]
fn parses_module_namespace_and_generic_type_aliases() {
    let source_file = parse_ok(
        r#"
type Name = String
type Box<T> = Array<T>
type Pair<A, B extends Object = Object> = [first: A, second: B]

namespace Geometry {
  export type Radius = Int
}

export type Result<T, E extends Error = never> = [ok: T, error: E]
"#,
    );

    let StatementKind::TypeAlias(name) = &source_file.statements[0].kind else {
        panic!("expected a module type alias");
    };
    assert_eq!(name.name.name, "Name");
    assert!(name.type_parameters.is_empty());
    assert!(matches!(
        name.alias_type().expect("expected an alias").kind,
        TypeNodeKind::Named { .. }
    ));

    let StatementKind::TypeAlias(box_alias) = &source_file.statements[1].kind else {
        panic!("expected a generic type alias");
    };
    assert_eq!(box_alias.type_parameters.len(), 1);
    let TypeNodeKind::Named { name, arguments } =
        &box_alias.alias_type().expect("expected an alias").kind
    else {
        panic!("expected `Array<T>` to be parsed as a named generic type");
    };
    assert_eq!(name.name, "Array");
    assert_eq!(arguments.len(), 1);

    let StatementKind::TypeAlias(pair) = &source_file.statements[2].kind else {
        panic!("expected a defaulted generic type alias");
    };
    assert_eq!(pair.type_parameters.len(), 2);
    assert!(pair.type_parameters[1].default.is_some());

    let StatementKind::Namespace(namespace) = &source_file.statements[3].kind else {
        panic!("expected a namespace");
    };
    assert!(matches!(namespace.body[0].kind, StatementKind::Export(_)));

    let StatementKind::Export(export) = &source_file.statements[4].kind else {
        panic!("expected an exported type alias");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    assert!(matches!(declaration.kind, StatementKind::TypeAlias(_)));
}

#[test]
fn parses_local_type_aliases_in_type_computation_blocks() {
    let source_file = parse_ok(
        r#"
type Exclude<T, U> {
  type Saved = T
  type Constraint = U extends Error ? U : Error
  return match (T) {
    U => never,
    _ => Saved,
  }
}
"#,
    );

    let StatementKind::TypeAlias(alias) = &source_file.statements[0].kind else {
        panic!("expected a type computation declaration");
    };
    let block = alias
        .computation()
        .expect("expected a type computation block");
    assert_eq!(block.statements.len(), 3);
    assert!(matches!(
        block.statements[0],
        TypeComputationStatement::TypeAlias(_)
    ));
    assert!(matches!(
        block.statements[1],
        TypeComputationStatement::TypeAlias(_)
    ));
    assert!(matches!(
        block.statements[2],
        TypeComputationStatement::Return(_)
    ));
}

#[test]
fn rejects_object_type_literals_as_type_alias_results() {
    for source in [
        "type Shape = {}",
        "type Shape = { value: Int }",
        "type Shape = ({ value: Int })",
        "type Shape = readonly { value: Int }",
        "type Outer<T> {\n  type Shape = { value: T }\n  return Shape\n}",
    ] {
        let diagnostics = parse_error_messages(source);
        assert!(
            diagnostics.iter().any(|message| {
                message.contains(
                    "object type literals cannot be used as type aliases; use an interface declaration"
                )
            }),
            "unexpected diagnostics for {source}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_local_type_aliases_inside_interfaces() {
    let messages = parse_error_messages(
        r#"
interface ObjectContract {
  type Hidden = Int
  value: Int
}
"#,
    );
    assert!(
        !messages.is_empty(),
        "expected the interface to be rejected"
    );
}

#[test]
fn rejects_type_level_variables_and_duplicate_type_declarations() {
    for keyword in ["const", "let"] {
        let source = format!("interface Invalid<T> {{ {keyword} Saved = T; return T }}");
        let errors = tsp::parse_syntax(&source).unwrap_err();
        let [error] = errors.as_slice() else {
            panic!("{errors:?}")
        };
        assert_eq!(error.code, None);
        assert_eq!(
            error.message,
            "expected `:` after the interface field name, found `Saved`"
        );
        assert_eq!(&source[error.span.start..error.span.end], "Saved");
    }

    let diagnostics = resolve_source(
        r#"
type Value = Int
interface Value {}
"#,
    )
    .expect_err("duplicate type declarations must be rejected");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("duplicate type declaration")),
        "unexpected diagnostics: {diagnostics:?}"
    );
}

#[test]
fn keeps_type_available_as_a_contextual_value_identifier() {
    parse_ok(
        r#"
const type = 1
const value = type()
"#,
    );
}

#[test]
fn exports_type_aliases_and_type_only_imports_through_export_lists() {
    resolve_source(
        r#"
type Value = Int
export { Value }
"#,
    )
    .expect("a local type alias should be exportable through a named export list");

    resolve_source(
        r#"
import type { Value } from "./types"
export { Value }
"#,
    )
    .expect("a type-only named import should be re-exportable through a named export list");

    resolve_source(
        r#"
import type * as Models from "./types"
export { Models }
"#,
    )
    .expect("a type-only namespace import should be re-exportable through a named export list");
}

#[test]
fn stores_structured_nodes_for_quote_categories() {
    let source_file = parse_ok(
        r#"
const typeNode: TypeNode = quote {
  Array<String>
}

const alias: TypeAliasDeclaration = quote {
  type ${name}<T> = Array<T>
}
"#,
    );

    let StatementKind::Variable(type_variable) = &source_file.statements[0].kind else {
        panic!("expected a type-node quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(type_quote),
        ..
    }) = type_variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote expression");
    };
    assert!(matches!(
        type_quote.body.node.as_deref(),
        Some(QuoteNode::Type(TypeNode {
            kind: TypeNodeKind::Named { .. },
            ..
        }))
    ));

    let StatementKind::Variable(alias_variable) = &source_file.statements[1].kind else {
        panic!("expected a declaration quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(alias_quote),
        ..
    }) = alias_variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote expression");
    };
    let Some(QuoteNode::Statement(statement)) = alias_quote.body.node.as_deref() else {
        panic!("expected a structured statement node");
    };
    let StatementKind::TypeAlias(type_alias) = &statement.kind else {
        panic!("expected a quoted type alias");
    };
    assert_eq!(type_alias.type_parameters.len(), 1);
}
