use tsp_macro::{expand_file_with_target, ExpandedModel};
use tsp_sema::{ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget};

const HOST: CompilationTarget = CompilationTarget {
    platform: PlatformTarget::MacOS,
    architecture: ArchitectureTarget::X64,
    evaluation: EvaluationPhase::Runtime,
};

fn expand(source: &str) -> ExpandedModel {
    expand_file_with_target("main.tsp", source, HOST)
}

fn expanded_source(expanded: &ExpandedModel) -> &str {
    expanded
        .model
        .sources()
        .files()
        .iter()
        .find(|file| file.path() == "main.tsp")
        .expect("expanded source")
        .text()
}

#[test]
fn tagged_template_type_arguments_survive_tag_replacement() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  ReturnStatement,
  TemplateLiteral,
  VariableStatement
} from "std/ast"

function other<T, U>(value: String): String {
  return value
}

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const variable = body.statements[0] as VariableStatement
  const template = variable.getInitializer() as TemplateLiteral
  const tag = template.getTag() as Identifier
  tag.setName("other")
  template.setTag(tag)
  return fn
}

@rewrite
function run(): String {
  const value = tag<Int, String>`old`
  return value
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("other<Int, String>`old`"),
        "tagged template type arguments were dropped:\n{source}"
    );
}

#[test]
fn cloned_tagged_templates_detach_tags_and_keep_type_arguments() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  TemplateLiteral,
  VariableStatement
} from "std/ast"

function left<T, U>(value: String): String {
  return value
}

function right<T, U>(value: String): String {
  return value
}

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const first = body.statements[0] as VariableStatement
  const second = body.statements[1] as VariableStatement
  const original = first.getInitializer() as TemplateLiteral
  const copy = original.clone() as TemplateLiteral
  original.setTag(Identifier.create("left"))
  copy.setTag(Identifier.create("right"))
  first.setInitializer(original)
  second.setInitializer(copy)
  return fn
}

@rewrite
function run(): String {
  const first = seed<Int, String>`value`
  const second = seed<Int, String>`value`
  return first
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("left<Int, String>`value`"),
        "original template lost type arguments:\n{source}"
    );
    assert!(
        source.contains("right<Int, String>`value`"),
        "cloned template lost type arguments or shared its tag:\n{source}"
    );
}

#[test]
fn tagged_template_type_arguments_follow_tag_precedence() {
    let expanded = expand(
        r#"
import {
  BinaryExpression,
  BinaryOperator,
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  StringLiteral,
  TemplateLiteral,
  VariableStatement
} from "std/ast"

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const variable = body.statements[0] as VariableStatement
  const template = variable.getInitializer() as TemplateLiteral
  const comparison = BinaryExpression.create(
    Identifier.create("left"),
    BinaryOperator.Equal,
    Identifier.create("right"),
    true
  )
  template.setTag(comparison)
  variable.setInitializer(StringLiteral.create(template.toString()))
  return fn
}

@rewrite
function run(): String {
  const rendered = seed<Int, String>`value`
  return rendered
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("(left === right)<Int, String>`value`"),
        "tagged template tag was not parenthesized at call precedence:\n{source}"
    );
}

#[test]
fn source_backed_template_snapshot_preserves_original_spelling() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  StringLiteral,
  TemplateLiteral,
  VariableStatement
} from "std/ast"

macro capture(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const variable = body.statements[0] as VariableStatement
  const template = variable.getInitializer() as TemplateLiteral
  variable.setInitializer(StringLiteral.create(template.toString()))
  return fn
}

@capture
function run(): String {
  const value = seed < Int , String >`old`
  return value
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("const value = \"seed < Int , String >`old`\";"),
        "unchanged source-backed template was not returned verbatim:\n{source}"
    );
}

#[test]
fn factory_template_tag_defaults_and_set_tag_render_without_type_arguments() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  StringLiteral,
  TemplateLiteral,
  VariableStatement
} from "std/ast"

function fresh(value: String): String {
  return value
}

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const before = body.statements[0] as VariableStatement
  const after = body.statements[1] as VariableStatement
  const template = TemplateLiteral.create(["fresh"])
  before.setInitializer(StringLiteral.create(template.toString()))
  template.setTag(Identifier.create("fresh"))
  after.setInitializer(template)
  return fn
}

@rewrite
function run(): String {
  const before = "unset"
  const after = "unset"
  return after
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("const before = \"`fresh`\";"),
        "factory template unexpectedly had a tag or type arguments:\n{source}"
    );
    assert!(
        source.contains("const after = fresh`fresh`;"),
        "setTag on a factory template did not render correctly:\n{source}"
    );
}

#[test]
fn nested_annotations_survive_parent_child_mutation() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  IntLiteral,
  VariableStatement
} from "std/ast"

macro outer(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const variable = body.statements[0] as VariableStatement
  variable.setInitializer(IntLiteral.create(2))
  return fn
}

macro inner(stmt: VariableStatement): VariableStatement {
  stmt.setInitializer(IntLiteral.create(42))
  return stmt
}

@outer
function run(): Int {
  @inner
  const x = 1
  return x
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    let source = expanded_source(&expanded);
    assert!(
        source.contains("const x = 42;"),
        "statement annotation was dropped after the parent macro mutated its child:\n{source}"
    );
    assert!(
        !source.contains("@inner"),
        "applied statement annotation was not removed:\n{source}"
    );
}

#[test]
fn declaration_annotations_survive_mutation_without_public_annotation_fields() {
    let expanded = expand(
        r#"
import {
  ExportDeclaration,
  Identifier,
  NamespaceDeclaration,
  TypeDeclaration
} from "std/ast"

macro outerExportNamespace(target: NamespaceDeclaration): NamespaceDeclaration {
  const child = target.statements[0] as ExportDeclaration
  child.isTypeOnly = true
  return target
}

macro outerTypeNamespace(target: NamespaceDeclaration): NamespaceDeclaration {
  const child = target.statements[0] as TypeDeclaration
  child.setIdentifier(Identifier.create("OuterResult"))
  return target
}

macro innerExport(target: ExportDeclaration): ExportDeclaration {
  target.isTypeOnly = false
  return target
}

macro innerType(target: TypeDeclaration): TypeDeclaration {
  target.setIdentifier(Identifier.create("InnerResult"))
  return target
}

@outerExportNamespace
namespace ExportScope {
  @innerExport
  export {}
}

@outerTypeNamespace
namespace TypeScope {
  @innerType
  export type Calc {
    return Int;
  }
}
"#,
    );

    let source = expanded_source(&expanded);
    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
    assert!(
        source.contains("export {};"),
        "deferred export annotation was dropped:\n{source}"
    );
    assert!(
        source.contains("type InnerResult"),
        "deferred type-declaration annotation was dropped:\n{source}"
    );
}
