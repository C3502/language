use tsp::ast::*;
use tsp::{expand, parse_syntax};

fn quote_for_binding<'a>(source_file: &'a SourceFile, name: &str) -> &'a QuoteExpression {
    source_file
        .statements
        .iter()
        .find_map(|statement| {
            let StatementKind::Variable(variable) = &statement.kind else {
                return None;
            };
            variable.declarations.iter().find_map(|declaration| {
                let BindingPattern::Identifier(identifier) = &declaration.pattern else {
                    return None;
                };
                if identifier.name != name {
                    return None;
                }
                let Some(Expression {
                    kind: ExpressionKind::Quote(quote),
                    ..
                }) = &declaration.initializer
                else {
                    return None;
                };
                Some(quote)
            })
        })
        .unwrap_or_else(|| panic!("expected a quote binding named `{name}`"))
}

#[test]
fn resolves_quote_categories_through_import_and_type_aliases() {
    let source_file = parse_syntax(
        r#"
import type { ClassDeclaration, TypeNode } from "std/ast"
import type { ClassDeclaration as ImportedDecl } from "std/ast"
import type * as Ast from "std/ast"

type LocalDecl = ClassDeclaration
type ChainedDecl = LocalDecl

namespace LocalAst {
  export type Decl = ClassDeclaration
}

const imported: ImportedDecl = quote { class Imported {} }
const local: LocalDecl = quote { class Local {} }
const chained: ChainedDecl = quote { class Chained {} }
const namespaced: Ast.ClassDeclaration = quote { class Namespaced {} }
const localNamespaced: LocalAst.Decl = quote { class LocalNamespaced {} }
const typeNode: TypeNode = quote { Array<String> }
"#,
    )
    .expect("expected quote aliases to parse");

    for name in [
        "imported",
        "local",
        "chained",
        "namespaced",
        "localNamespaced",
    ] {
        let quote = quote_for_binding(&source_file, name);
        assert_eq!(quote.category, QuoteCategory::ClassDeclaration);
        assert!(matches!(
            quote.body.node.as_deref(),
            Some(QuoteNode::Statement(statement))
                if matches!(statement.kind, StatementKind::Class(_))
        ));
    }

    let type_quote = quote_for_binding(&source_file, "typeNode");
    assert_eq!(type_quote.category, QuoteCategory::TypeNode);
    assert!(matches!(
        type_quote.body.node.as_deref(),
        Some(QuoteNode::Type(TypeNode {
            kind: TypeNodeKind::Named { .. },
            ..
        }))
    ));
}

#[test]
fn reports_mismatches_for_aliased_quote_categories() {
    let diagnostics = parse_syntax(
        r#"
import type { ClassDeclaration as Decl } from "std/ast"

const invalid: Decl = quote {
  Array<String>
}
"#,
    )
    .expect_err("expected the aliased category mismatch to be rejected");

    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("invalid quoted syntax")));
}

#[test]
fn expands_spread_quote_interpolations_in_call_arguments_and_array_elements() {
    let expanded = expand(
        r#"
import type {
  CallExpression,
  ClassDeclaration,
  Expression,
} from "std/ast"
import { createIdentifier } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration {
  const args = [createIdentifier("first"), createIdentifier("second")]
  const call: CallExpression = quote {
    invoke(${...args})
  }
  const values = [createIdentifier("alpha"), createIdentifier("beta")]
  const array: Expression = quote {
    [${...values}]
  }
  const declaration: ClassDeclaration = quote {
    class Generated {
      call = ${call}
      array = ${array}
    }
  }
  return declaration
}

@Generate
class Original {}
"#,
    )
    .expect("expected spread quote interpolation to expand");

    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "Generated" => Some(class),
            _ => None,
        })
        .expect("expected the generated class");

    let call = generated
        .members
        .iter()
        .find_map(|member| match &member.kind {
            ClassMemberKind::Field(field)
                if field
                    .name
                    .as_identifier()
                    .is_some_and(|name| name.name == "call") =>
            {
                field.initializer.as_ref()
            }
            _ => None,
        })
        .expect("expected the generated call field");
    let ExpressionKind::Call { arguments, .. } = &call.kind else {
        panic!("expected the field initializer to be a call expression");
    };
    assert_eq!(arguments.len(), 2);
    assert!(arguments.iter().all(|argument| matches!(
        argument,
        CallArgument::Expression(Expression {
            kind: ExpressionKind::Identifier(_),
            ..
        })
    )));

    let array = generated
        .members
        .iter()
        .find_map(|member| match &member.kind {
            ClassMemberKind::Field(field)
                if field
                    .name
                    .as_identifier()
                    .is_some_and(|name| name.name == "array") =>
            {
                field.initializer.as_ref()
            }
            _ => None,
        })
        .expect("expected the generated array field");
    let ExpressionKind::ArrayLiteral(elements) = &array.kind else {
        panic!("expected the field initializer to be an array literal");
    };
    assert_eq!(elements.len(), 2);
    assert!(elements.iter().all(|element| matches!(
        element,
        ArrayElement::Expression(Expression {
            kind: ExpressionKind::Identifier(_),
            ..
        })
    )));
}

#[test]
fn rejects_spread_quote_interpolation_in_a_single_node_position() {
    let diagnostics = parse_syntax(
        r#"
import type { ClassDeclaration } from "std/ast"

const items = []
const invalid: ClassDeclaration = quote {
  ${...items}
}
"#,
    )
    .expect_err("expected a single-node spread to be rejected");

    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("node list position")));
}
