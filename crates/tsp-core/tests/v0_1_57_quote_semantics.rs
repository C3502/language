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
fn splices_a_type_node_into_a_transparent_enum() {
    let expanded = expand(
        r#"
import { Transparent } from "std"
import type { EnumDeclaration, TypeNode } from "std/ast"
macro Make(_target: EnumDeclaration): EnumDeclaration {
  const alternative: TypeNode = quote { [Number, String] }
  return quote { @Transparent enum Generated { ${alternative}, Boolean } }
}
@Make enum Input { Tag() }
"#,
    )
    .unwrap();
    let generated = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Enum(declaration) if declaration.name.name == "Generated" => {
                Some(declaration)
            }
            _ => None,
        })
        .unwrap();
    assert!(matches!(
        &generated.members[0].member_type.as_ref().unwrap().kind,
        TypeNodeKind::Tuple(elements) if elements.len() == 2
    ));
}

#[test]
fn expands_quote_interpolations_in_interface_declaration_bodies() {
    let expanded = expand(
        r#"
import type {
  InterfaceDeclaration,
  InterfaceFieldDeclaration,
  InterfaceMethodDeclaration,
  TypeNode,
} from "std/ast"
import { createIdentifier } from "std/ast"

annotation FromQuote {}
annotation FromMember {}

macro Generate(_target: InterfaceDeclaration): InterfaceDeclaration {
  const field: InterfaceFieldDeclaration = quote { @FromMember count: Number }
  const method: InterfaceMethodDeclaration = quote { run(input: Number): String }
  const members = [field, method]
  const empty = []
  const single: InterfaceFieldDeclaration = quote { label: String }
  const fieldType: TypeNode = quote { Boolean }
  const marker = createIdentifier("FromQuote")
  return quote {
    interface Example {
      enabled: ${fieldType}
      ${...empty}
      @${marker} ${...members}
      ${single}
    }
  }
}

@Generate
interface Original {}
"#,
    )
    .expect("expected interface member interpolations to expand");

    let interface = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == "Example" => {
                Some(interface)
            }
            _ => None,
        })
        .expect("expected the generated interface");

    let [literal, field, method, single] = interface.members.as_slice() else {
        panic!("expected four ordered members");
    };
    assert!(matches!(
        &literal.kind,
        InterfaceMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "enabled")
                && matches!(&field.type_node.kind, TypeNodeKind::Named { name, .. }
                    if name.name == "Boolean")
    ));
    assert!(matches!(
        &field.kind,
        InterfaceMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "count")
    ));
    assert!(matches!(
        &method.kind,
        InterfaceMemberKind::Method(method)
            if method.name.as_identifier().is_some_and(|name| name.name == "run")
                && method.parameters.len() == 1
    ));
    assert!(matches!(
        &single.kind,
        InterfaceMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "label")
    ));
    assert_eq!(
        field
            .annotations
            .iter()
            .map(|annotation| annotation.name.segments[0].name.as_str())
            .collect::<Vec<_>>(),
        ["FromQuote", "FromMember"]
    );
    assert_eq!(method.annotations.len(), 1);
    assert_eq!(method.annotations[0].name.segments[0].name, "FromQuote");
}

#[test]
fn expands_return_members_in_quoted_type_computation_interfaces() {
    let expanded = expand(
        r#"
import type { InterfaceDeclaration, InterfaceReturnDeclaration } from "std/ast"

macro Generate(_target: InterfaceDeclaration): InterfaceDeclaration {
  const fallback: InterfaceReturnDeclaration = quote { return Number }
  const members = [fallback]
  return quote {
    interface Example<T> {
      if (T instanceof String) { return String }
      ${...members}
    }
  }
}

@Generate
interface Original {}
"#,
    )
    .expect("expected the spliced return to complete the type computation");

    let interface = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == "Example" => {
                Some(interface)
            }
            _ => None,
        })
        .expect("expected the generated interface");
    let [InterfaceMember {
        kind: InterfaceMemberKind::Return(member),
        ..
    }] = interface.members.as_slice()
    else {
        panic!("expected one return member");
    };
    let block = interface
        .type_computation
        .as_ref()
        .expect("expected a type computation");
    let [TypeComputationStatement::If(_), TypeComputationStatement::Return(fallback)] =
        block.statements.as_slice()
    else {
        panic!("expected the fallback after the conditional");
    };
    assert_eq!(fallback, member);
    assert!(matches!(
        &fallback.type_node.kind,
        TypeNodeKind::Named { name, .. } if name.name == "Number"
    ));
}

#[test]
fn rejects_incompatible_interface_member_interpolations() {
    for (interpolation, message) in [
        ("${...method}", "requires an array of interface members"),
        ("${...mixedMembers}", "cannot contain ClassFieldDeclaration"),
        ("${classField}", "cannot contain ClassFieldDeclaration"),
        ("${members}", "cannot contain Array"),
    ] {
        let source = format!(
            r#"
import type {{
  ClassFieldDeclaration, InterfaceDeclaration, InterfaceMethodDeclaration,
}} from "std/ast"

macro Generate(_target: InterfaceDeclaration): InterfaceDeclaration {{
  const classField: ClassFieldDeclaration = quote {{ value: Number }}
  const method: InterfaceMethodDeclaration = quote {{ run(): void }}
  const members = [method]
  const mixedMembers = [method, classField]
  return quote {{
    interface Example {{
      {interpolation}
    }}
  }}
}}

@Generate
interface Original {{}}
"#,
        );
        let diagnostics =
            expand(&source).expect_err("expected the member category mismatch to be rejected");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("macro-quote-interpolation")
                    && diagnostic.message.contains(message)
                    && source.get(diagnostic.span.start..diagnostic.span.end) == Some(interpolation)
            }),
            "{interpolation}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_spread_quote_interpolation_in_a_single_node_position() {
    for (category, body) in [
        ("ClassDeclaration", "${...items}"),
        ("InterfaceMember", "${...items}"),
        (
            "InterfaceDeclaration",
            "interface Example { value: ${...items} }",
        ),
    ] {
        let source = format!(
            r#"
import type {{ {category} }} from "std/ast"

const items = []
const invalid: {category} = quote {{ {body} }}
"#,
        );
        let diagnostics =
            parse_syntax(&source).expect_err("expected a single-node spread to be rejected");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("node list position")),
            "{category}: {diagnostics:?}"
        );
    }
}
