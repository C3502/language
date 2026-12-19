use tsp::ast::*;
use tsp::{expand, parse_syntax};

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
  ClassDeclaration,
  FunctionDeclaration,
  Identifier,
} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const name: Identifier = Identifier.create("Generated")
  const methodClass: ClassDeclaration = ClassDeclaration.create(name, [])
  const body: BlockStatement = quote { {} }
  const helper: FunctionDeclaration = FunctionDeclaration.create("helper", [], body)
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
  const name: Identifier = Ast.Identifier.create("Namespaced")
  return Ast.ClassDeclaration.create(name, [])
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
import { ClassDeclaration, FunctionDeclaration, Identifier } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const body: BlockStatement = quote { { return 1 } }
  const helper: FunctionDeclaration = FunctionDeclaration.create("helper", [], body)
  const name: Identifier = Identifier.create(helper.name)
  return ClassDeclaration.create(name, [])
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
import { ClassDeclaration, TypeReference } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const type: TypeNode = TypeReference.create("User")
  const typed: TypeReference = type
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#;
    expand(source).unwrap_or_else(|diagnostics| panic!("factory must compile: {diagnostics:?}"));
}

#[test]
fn create_call_expression_factory_produces_typed_expression() {
    let source = r#"
import type { CallExpression, ClassDeclaration, Expression } from "std/ast"
import { CallExpression, ClassDeclaration, Identifier } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const callee = Identifier.create("invoke")
  const call: Expression = CallExpression.create(callee, [])
  const typed: CallExpression = call
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#;
    expand(source).unwrap_or_else(|diagnostics| panic!("factory must compile: {diagnostics:?}"));
}

#[test]
fn create_arrow_function_expression_factory_produces_typed_expression() {
    let source = r#"
import type { ArrowFunctionExpression, ClassDeclaration, Expression } from "std/ast"
import { ArrowFunctionExpression, ClassDeclaration, Identifier } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const arrow: Expression = ArrowFunctionExpression.create([], Identifier.create("one"))
  const typed: ArrowFunctionExpression = arrow
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#;
    expand(source).unwrap_or_else(|diagnostics| panic!("factory must compile: {diagnostics:?}"));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn create_return_statement_factory_produces_typed_statement() {
    let source = r#"
import type { ClassDeclaration, ReturnStatement, Statement } from "std/ast"
import { ClassDeclaration, Identifier, ReturnStatement } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const statement: Statement = ReturnStatement.create(Identifier.create("one"))
  const typed: ReturnStatement = statement
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#;
    expand(source).unwrap_or_else(|diagnostics| panic!("factory must compile: {diagnostics:?}"));
}

#[test]
fn create_block_statement_factory_produces_typed_statement() {
    let source = r#"
import type { BlockStatement, ClassDeclaration, Statement } from "std/ast"
import { BlockStatement, ClassDeclaration } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const statement: Statement = BlockStatement.create([])
  const typed: BlockStatement = statement
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#;
    expand(source).unwrap_or_else(|diagnostics| panic!("factory must compile: {diagnostics:?}"));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn factory_composition_builds_typed_nodes() {
    let expanded = expand(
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
  ArrowFunctionExpression,
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  Identifier,
  ReturnStatement,
  TypeReference,
} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const returnStatement = ReturnStatement.create(Identifier.create("one"))
  const body: BlockStatement = BlockStatement.create([returnStatement])
  const arrow: ArrowFunctionExpression = ArrowFunctionExpression.create([], body)
  const call: CallExpression = CallExpression.create(arrow, [])
  const typeNode: TypeReference = TypeReference.create("Result")
  return ClassDeclaration.create("Generated", [])
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("composed factories must compile: {diagnostics:?}"));
    assert_eq!(find_class(&expanded, "Generated").name.name, "Generated");
}
