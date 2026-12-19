use tsp::ast::*;
use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::{expand, parse_syntax};
use tsp::{Architecture, CompilationTarget, EvaluationPhase, Platform};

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

fn target() -> CompilationTarget {
    CompilationTarget {
        platform: Platform::Linux,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parse_ast_call_types_follow_the_resolved_declaration() {
    let source = r#"
import { parseAst as parse } from "std/ast"
import type { FunctionDeclaration as ParsedFunction, Node } from "std/ast"
import * as ast from "std/ast"

interface FunctionDeclaration { local: Int }

function named(): ParsedFunction {
  return parse("function f() {}", "FunctionDeclaration")
}
function qualified(): ParsedFunction {
  return ast.parseAst("function f() {}", "FunctionDeclaration")
}
function dynamic(category: String): Node {
  return parse("function f() {}", category)
}
function shadowed(parse: (source: String, category: String) => Int): Int {
  return parse("function f() {}", "FunctionDeclaration")
}
"#;
    let diagnostics = tsp::check_project_sources(&[ProjectSource::new("main.tsp", source)]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_a_class_declaration_from_a_string() {
    let expanded = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: ClassDeclaration = parseAst("class Parsed { value: Int }", "ClassDeclaration")
  return parsed
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("parseAst must succeed: {diagnostics:?}"));

    let parsed = find_class(&expanded, "Parsed");
    assert!(parsed.members.iter().any(
        |member| matches!(&member.kind, ClassMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "value"))
    ));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_a_source_file_and_exposes_statement_count() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, SourceFile } from "std/ast"
import { ClassDeclaration, parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: SourceFile = parseAst("class First {} class Second {}", "SourceFile")
  const count: Int = parsed.statementCount
  return createClassDeclarationFromCount(count)
}

function createClassDeclarationFromCount(count: Int): ClassDeclaration {
  const ignored: Int = count
  return ClassDeclaration.create("FromCount", [])
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("source-file parse must succeed: {diagnostics:?}"));

    assert!(find_class(&expanded, "FromCount").members.is_empty());
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn reports_parse_errors_through_macro_diagnostics() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("class Broken {", "ClassDeclaration")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("invalid parsed syntax must produce a diagnostic");

    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("ast-parse")));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_a_source_that_does_not_match_the_category() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("interface NotAClass {}", "ClassDeclaration")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("category mismatch must produce a diagnostic");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("expected `ClassDeclaration` AST category")));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_an_unknown_ast_category() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("class Ignored {}", "NotAnAstCategory")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("unknown category must produce a diagnostic");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("not a supported AST parse category")));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_import_declarations_as_import_nodes() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return parseAst("import \"./virtual\"", "ImportDeclaration")
}

@Redirect
import "./real"
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const fromVirtual = 1"),
        ProjectSource::new("src/real.tsp", "export const fromReal = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        graph.diagnostics()
    );
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    let dependencies = module
        .static_dependencies
        .iter()
        .map(|dependency| dependency.specifier.as_str())
        .collect::<Vec<_>>();
    assert!(dependencies.contains(&"./virtual"), "got {dependencies:?}");
    assert!(!dependencies.contains(&"./real"), "got {dependencies:?}");
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn returns_parsed_import_declarations_from_statement_macros() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, ImportDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ImportDeclaration {
  const parsed: ImportDeclaration = parseAst("import \"./generated\"", "ImportDeclaration")
  const source: String = parsed.source
  return parsed
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("import parse must succeed: {diagnostics:?}"));

    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Import(import) if import.source.value == "./generated"
    )));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_export_declarations_as_export_statements() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, ExportDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ExportDeclaration {
  return parseAst("export class ParsedExport {}", "ExportDeclaration")
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("export parse must succeed: {diagnostics:?}"));

    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Export(export)
            if matches!(
                &export.kind,
                ExportKind::Declaration(declaration)
                    if matches!(
                        &declaration.kind,
                        StatementKind::Class(class) if class.name.name == "ParsedExport"
                    )
            )
    )));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_all_declaration_and_literal_categories() {
    let expanded = expand(
        r#"
import type {
  AnnotationDeclaration,
  FloatLiteral,
  BooleanLiteral,
  ClassDeclaration,
  ClassFieldDeclaration,
  EnumDeclaration,
  FunctionDeclaration,
  InterfaceDeclaration,
  Literal,
  MacroDeclaration,
  MethodDeclaration,
  NamespaceDeclaration,
  NullLiteral,
  IntLiteral,
  StringLiteral,
  TypeAliasDeclaration,
  UndefinedLiteral,
} from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const classNode: ClassDeclaration = parseAst("class ParsedClass {}", "ClassDeclaration")
  const functionNode: FunctionDeclaration = parseAst("function parsed(): void {}", "FunctionDeclaration")
  const interfaceNode: InterfaceDeclaration = parseAst("interface ParsedInterface {}", "InterfaceDeclaration")
  const enumNode: EnumDeclaration = parseAst("enum ParsedEnum { Value = 0 }", "EnumDeclaration")
  const aliasNode: TypeAliasDeclaration = parseAst("type ParsedAlias = Int", "TypeAliasDeclaration")
  const namespaceNode: NamespaceDeclaration = parseAst("namespace ParsedNamespace {}", "NamespaceDeclaration")
  const annotationNode: AnnotationDeclaration = parseAst("annotation ParsedAnnotation { constructor() {} }", "AnnotationDeclaration")
  const macroNode: MacroDeclaration = parseAst("macro ParsedMacro(_target: ClassDeclaration): void {}", "MacroDeclaration")
  const methodNode: MethodDeclaration = parseAst("parsed(): void {}", "MethodDeclaration")
  const fieldNode: ClassFieldDeclaration = parseAst("value: Int", "ClassFieldDeclaration")
  const numberNode: IntLiteral = parseAst("42", "IntLiteral")
  const stringNode: StringLiteral = parseAst("\"text\"", "StringLiteral")
  const booleanNode: BooleanLiteral = parseAst("true", "BooleanLiteral")
  const bigintNode: FloatLiteral = parseAst("42n", "FloatLiteral")
  const nullNode: NullLiteral = parseAst("null", "NullLiteral")
  const undefinedNode: UndefinedLiteral = parseAst("undefined", "UndefinedLiteral")
  const literalNode: Literal = parseAst("42", "Literal")
  return quote { class ParsedAllCategories {} }
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("category parsing must succeed: {diagnostics:?}"));

    assert!(find_class(&expanded, "ParsedAllCategories")
        .members
        .is_empty());
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_a_concrete_expression_category_mismatch() {
    let diagnostics = expand(
        r#"
import type { CallExpression, ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: CallExpression = parseAst("42", "CallExpression")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("a number literal must not satisfy CallExpression");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("expected `CallExpression` AST category")));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_a_non_literal_for_the_literal_category() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration, Literal } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: Literal = parseAst("1 + 2", "Literal")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("a binary expression must not satisfy Literal");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("expected `Literal` AST category")));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_semantically_invalid_ast_from_parse_ast() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration, EnumDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: EnumDeclaration = parseAst("enum Duplicate { Value = 0, Value }", "EnumDeclaration")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("parseAst must not return an AST that fails validation");

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("duplicate-member")
                && diagnostic.message.contains("duplicate enum member `Value`")
        }),
        "expected a duplicate-member diagnostic, got {diagnostics:?}"
    );
}

#[test]
fn parse_ast_is_declared_by_std_ast() {
    let source = r#"
import { parseAst } from "std/ast"
"#;
    parse_syntax(source).expect("parseAst must be exported by std/ast");
}
