use tsp::ast::*;
use tsp::{expand, parse_syntax};

const MISSING_FACTORY_DIAGNOSTIC: &str =
    "macro V1 can only call std/ast factories, useMacroContext(), user functions, and MacroContext/TypeChecker/SourceFile methods";

fn find_class<'a>(source_file: &'a SourceFile, name: &str) -> &'a ClassDeclaration {
    source_file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => Some(class),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected a generated class named `{name}`"))
}

fn assert_missing_factory(source: &str, factory: &str) {
    let diagnostics = expand(source)
        .err()
        .unwrap_or_else(|| panic!("{factory} must currently fail with a macro diagnostic"));
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == MISSING_FACTORY_DIAGNOSTIC),
        "expected {factory} to be reported as an unavailable std/ast factory, got {diagnostics:?}"
    );
}

#[test]
fn imports_all_confirmed_ast_interface_names_from_std_ast() {
    let source = r#"
import type {
  Node,
  Declaration,
  Statement,
  Expression,
  TypeNode,
  Identifier,
  Literal,
  Annotation,
  Pattern,
  ClassDeclaration,
  FunctionDeclaration,
  TypeReference,
  CallExpression,
  ArrowFunctionExpression,
  ReturnStatement,
  BlockStatement,
} from "std/ast"
"#;
    parse_syntax(source).expect("confirmed std/ast interface names must be importable");
}

#[test]
fn existing_factories_are_independently_importable_and_produce_typed_nodes() {
    let expanded = expand(
        r#"
import type {
  BlockStatement,
  ClassDeclaration,
  FunctionDeclaration,
  Identifier,
} from "std/ast"
import {
  createClassDeclaration,
  createFunctionDeclaration,
  createIdentifier,
} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const name: Identifier = createIdentifier("Generated")
  const methodClass: ClassDeclaration = createClassDeclaration(name, [])
  const body: BlockStatement = quote { {} }
  const helper: FunctionDeclaration = createFunctionDeclaration("helper", [], body)
  const helperName: Identifier = helper.name
  return methodClass
}

@Generate
class Original {}
"#,
    )
    .expect("existing std/ast factories must be callable from a macro");

    let class = find_class(&expanded, "Generated");
    assert_eq!(class.name.name, "Generated");
    assert!(class.members.is_empty());
}

#[test]
fn create_identifier_supports_namespace_import() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, Identifier } from "std/ast"
import * as Ast from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const name: Identifier = Ast.createIdentifier("Namespaced")
  return Ast.createClassDeclaration(name, [])
}

@Generate
class Original {}
"#,
    )
    .expect("namespace-imported std/ast factories must be callable");

    let class = find_class(&expanded, "Namespaced");
    assert_eq!(class.name.name, "Namespaced");
}

#[test]
fn function_factory_preserves_block_statement_body() {
    let expanded = expand(
        r#"
import type {
  BlockStatement,
  ClassDeclaration,
  FunctionDeclaration,
  Identifier,
} from "std/ast"
import { createClassDeclaration, createFunctionDeclaration, createIdentifier } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const body: BlockStatement = quote { { return 1 } }
  const helper: FunctionDeclaration = createFunctionDeclaration("helper", [], body)
  const name: Identifier = createIdentifier(helper.name)
  return createClassDeclaration(name, [])
}

@Generate
class Original {}
"#,
    )
    .expect("function factory must accept a BlockStatement body");

    let class = find_class(&expanded, "helper");
    assert_eq!(class.name.name, "helper");
}

#[test]
fn create_type_reference_factory_produces_typed_type_node() {
    let source = r#"
import type { ClassDeclaration, TypeReference, TypeNode } from "std/ast"
import { createTypeReference } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const type: TypeNode = createTypeReference("User")
  const typed: TypeReference = type
  return quote { class Generated {} }
}

@Generate
class Original {}
"#;
    assert_missing_factory(source, "createTypeReference");
}

#[test]
fn create_call_expression_factory_produces_typed_expression() {
    let source = r#"
import type { CallExpression, ClassDeclaration, Expression } from "std/ast"
import { createCallExpression, createIdentifier } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const callee = createIdentifier("invoke")
  const call: Expression = createCallExpression(callee, [])
  const typed: CallExpression = call
  return quote { class Generated {} }
}

@Generate
class Original {}
"#;
    assert_missing_factory(source, "createCallExpression");
}

#[test]
fn create_arrow_function_expression_factory_produces_typed_expression() {
    let source = r#"
import type { ArrowFunctionExpression, ClassDeclaration, Expression } from "std/ast"
import { createArrowFunctionExpression } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const arrow: Expression = createArrowFunctionExpression([], quote { 1 })
  const typed: ArrowFunctionExpression = arrow
  return quote { class Generated {} }
}

@Generate
class Original {}
"#;
    assert_missing_factory(source, "createArrowFunctionExpression");
}

#[test]
fn create_return_statement_factory_produces_typed_statement() {
    let source = r#"
import type { ClassDeclaration, ReturnStatement, Statement } from "std/ast"
import { createReturnStatement } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const statement: Statement = createReturnStatement(quote { 1 })
  const typed: ReturnStatement = statement
  return quote { class Generated {} }
}

@Generate
class Original {}
"#;
    assert_missing_factory(source, "createReturnStatement");
}

#[test]
fn create_block_statement_factory_produces_typed_statement() {
    let source = r#"
import type { BlockStatement, ClassDeclaration, Statement } from "std/ast"
import { createBlockStatement } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const statement: Statement = createBlockStatement([])
  const typed: BlockStatement = statement
  return quote { class Generated {} }
}

@Generate
class Original {}
"#;
    assert_missing_factory(source, "createBlockStatement");
}

#[test]
fn factory_composition_is_blocked_until_all_confirmed_factories_exist() {
    let diagnostics = expand(
        r#"
import type {
  ArrowFunctionExpression,
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  Expression,
  TypeReference,
} from "std/ast"
import {
  createArrowFunctionExpression,
  createBlockStatement,
  createCallExpression,
  createIdentifier,
  createReturnStatement,
  createTypeReference,
} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const returnStatement = createReturnStatement(quote { 1 })
  const body: BlockStatement = createBlockStatement([returnStatement])
  const arrow: ArrowFunctionExpression = createArrowFunctionExpression([], body)
  const call: CallExpression = createCallExpression(arrow, [])
  const typeNode: TypeReference = createTypeReference("Result")
  return quote { class Generated {} }
}

@Generate
class Original {}
"#,
    )
    .err()
    .expect("composed factories must currently fail with a macro diagnostic");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == MISSING_FACTORY_DIAGNOSTIC),
        "expected composed factories to be blocked by the missing factory diagnostic"
    );
}
