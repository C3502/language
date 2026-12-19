use tsp::stdlib::{export, StdExportKind};

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn std_ast_no_longer_exports_syntax_kind_or_parse_ast() {
    assert!(export("std/ast", "SyntaxKind").is_none());
    assert!(export("std/ast", "parseAst").is_none());
    let found = export("std/ast", "Type").unwrap_or_else(|| panic!("missing std/ast.Type"));
    assert_eq!(found.kind, StdExportKind::TypeAndValue);
    assert!(found.has_value());
    assert!(found.has_type());
}

#[test]
fn type_checker_queries_return_semantic_type_values() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration, Declaration, Type } from "std/ast"
import { Identifier, useMacroContext } from "std/ast"

function acceptType(value: Type): void {}

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const declarationType = checker.typeOf(target)
  if (declarationType === undefined) { return quote { class Missing {} } }
  acceptType(declarationType)
  const same: Boolean = declarationType.equals(declarationType)
  const ordered: Boolean = declarationType <= declarationType && declarationType >= declarationType && !(declarationType < declarationType)
  const missing = checker.getImportedSourceFile("./not-imported")
  const missingRelative = checker.getImportedSourceFile("./not-imported", checker.getSourceFile())
  const annotationCount = checker.getAnnotations(target).length
  const name = Identifier.create("Subject")
  const resolved: Declaration | undefined = checker.resolveDeclaration(name)
  const text = declarationType.toString()
  if (same && ordered && missing === undefined && missingRelative === undefined && annotationCount === 0 && resolved !== undefined) {
    return target
  }
  return quote { class Failed {} }
}

@Inspect
class Subject {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, tsp::ast::StatementKind::Class(d) if d.name.name == "Subject")));
}

#[test]
fn semantic_type_is_not_an_ast_macro_target() {
    let diagnostics = tsp::expand(
        r#"
import type { Type } from "std/ast"

macro KeepType(target: Type): Type {
  return target
}

@KeepType
class Demo {}
"#,
    )
    .expect_err("semantic Type must not be an AST macro target");
    assert!(
        messages(&diagnostics).contains("first macro parameter must be a std/ast AST node type"),
        "{}",
        messages(&diagnostics)
    );
}

#[test]
fn ast_factories_node_methods_context_and_reporting_work() {
    let source = r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { ClassDeclaration, Diagnostic, DiagnosticSeverity, Identifier, useMacroContext } from "std/ast"

macro Rewrite(target: ClassDeclaration): ClassDeclaration {
  const id = Identifier.create("Renamed")
  const label: String = id.getName()
  const rendered: String = id.toString()
  const copy = id.clone()
  const context = useMacroContext()
  const platform = context.getPlatformTarget()
  const architecture = context.getArchitectureTarget()
  const diagnostic: Diagnostic = Diagnostic.create("renamed", DiagnosticSeverity.Warning, "demo-code")
  const message: String = diagnostic.getMessage()
  const severity = diagnostic.getSeverity()
  const code: String = diagnostic.getCode() ?? ""
  diagnostic.setMessage("updated").setSeverity(DiagnosticSeverity.Error).setCode("demo-code")
  context.report(diagnostic)
  const file = context.getSourceFile()
  const path: String = file.getSourcePath()
  const text: String = file.getSourceText()
  const count = file.statements.length
  return ClassDeclaration.create(id, [], undefined, undefined)
}

@Rewrite
class Original {}
"#;
    let diagnostics = tsp::expand(source).expect_err("reported diagnostic must fail expansion");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == "updated"
                && diagnostic.code.as_deref() == Some("demo-code")),
        "{:?}",
        diagnostics
    );
}

#[test]
fn semantic_type_objects_expose_members_and_type_checks() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration, Type } from "std/ast"
import { useMacroContext } from "std/ast"

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const type = checker.typeOf(target)
  if (type === undefined) { return quote { class Missing {} } }
  const same: Boolean = type == type && type.equals(type)
  const text: String = type.toString()
  const declaration = type.getDeclaration()
  return target
}

@Inspect
class Subject {
  value: Int
  method(): String { return "" }
}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));
    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        tsp::ast::StatementKind::Class(class) if class.name.name == "Subject"
    )));
}

#[test]
fn type_operators_compare_normalized_aliases_and_subtyping() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration, TypeStatement } from "std/ast"
import { Identifier, useMacroContext } from "std/ast"
import { Ordering } from "std/operator"

type NumberAlias = Int
type StringAlias = String
type UnionAlias = Int | String
type ReorderedUnion = String | Int

macro Inspect(target: TypeStatement): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const unionType = checker.typeOf(target)
  if (unionType === undefined) { return quote { class MissingUnion {} } }
  const numberDecl = checker.resolveDeclaration(Identifier.create("NumberAlias"))
  const stringDecl = checker.resolveDeclaration(Identifier.create("StringAlias"))
  const otherDecl = checker.resolveDeclaration(Identifier.create("ReorderedUnion"))
  if (numberDecl === undefined || stringDecl === undefined || otherDecl === undefined) {
    return quote { class MissingResolved {} }
  }
  const numberType = checker.typeOf(numberDecl as TypeStatement)
  const stringType = checker.typeOf(stringDecl as TypeStatement)
  const otherType = checker.typeOf(otherDecl as TypeStatement)
  if (numberType === undefined || stringType === undefined || otherType === undefined) {
    return quote { class MissingBranch {} }
  }
  const aliasExpanded = numberType == numberType
  const unionEqual = unionType == otherType && unionType === otherType && unionType.equals(otherType)
  const numberLess = numberType < unionType && numberType <= unionType
  const unionGreater = unionType > numberType && unionType >= numberType
  const unordered = numberType.compareTo(stringType) === Ordering.Unordered
  const unorderedComparisons = !(numberType < stringType) && !(numberType <= stringType) && !(numberType > stringType) && !(numberType >= stringType)
  const strictness = !(numberType < numberType) && !(unionType < numberType)
  if (aliasExpanded && unionEqual && numberLess && unionGreater && unordered && unorderedComparisons && strictness) {
    return quote { class Verified {} }
  }
  return quote { class Failed {} }
}

@Inspect
type UnionAlias = Int | String
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, tsp::ast::StatementKind::Class(class) if class.name.name == "Verified")), "{expanded:#?}");
}

#[test]
fn type_checker_reports_undefined_for_valueless_declarations() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration, NamespaceDeclaration, MacroDeclaration } from "std/ast"
import { Identifier, useMacroContext } from "std/ast"

namespace Helpers { export const value = 1 }
macro Unused(target: ClassDeclaration): ClassDeclaration { return target }

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const ns = checker.resolveDeclaration(Identifier.create("Helpers"))
  const macroDecl = checker.resolveDeclaration(Identifier.create("Unused"))
  if (ns === undefined || macroDecl === undefined) { return quote { class Missing {} } }
  const nsType = checker.typeOf(ns as NamespaceDeclaration)
  const macroType = checker.typeOf(macroDecl as MacroDeclaration)
  if (nsType === undefined && macroType === undefined) { return quote { class UndefinedVerified {} } }
  return quote { class Unexpected {} }
}

@Inspect
class Subject {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, tsp::ast::StatementKind::Class(class) if class.name.name == "UndefinedVerified")), "{expanded:#?}");
}

#[test]
fn type_checker_annotations_include_inherited_annotations() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { Inherited } from "std"
import { useMacroContext } from "std/ast"

@Inherited
annotation Marker {}

@Marker
class Base {}

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const annotations = checker.getAnnotations(target)
  if (annotations.length === 1) { return quote { class InheritedVerified {} } }
  return quote { class Unexpected {} }
}

@Inspect
class Child extends Base {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, tsp::ast::StatementKind::Class(class) if class.name.name == "InheritedVerified")), "{expanded:#?}");
}
