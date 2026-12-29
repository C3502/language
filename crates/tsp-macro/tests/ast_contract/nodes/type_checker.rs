//! Contract coverage for semantic `TypeChecker` queries.

use tsp_macro::expand_model;
use tsp_sema::{MemoryFs, SemanticModel};

fn expand(files: MemoryFs, entry: &str) -> tsp_macro::ExpandedModel {
    let model = SemanticModel::analyze_project(entry, &files);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    expand_model(&model)
}

#[test]
fn queries_type_declaration_resolution_and_imported_source() {
    let main = r#"
import { Diagnostic, DiagnosticSeverity, FunctionDeclaration, Node, useMacroContext } from "std/ast"
import { value } from "./dep"

macro probe(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const identifier = fn.getIdentifier()
  if (identifier === undefined) return fn
  const declaration = checker.resolveDeclaration(identifier)
  const inferred = checker.typeOf(fn)
  const imported = checker.getImportedSourceFile("./dep")
  const missing = checker.getImportedSourceFile("./outside")
  const resolved =
    declaration?.getSourcePosition()?.getStart() ===
    fn.getSourcePosition()?.getStart()
  useMacroContext().report(
    Diagnostic.create(
      `${resolved}|${imported?.getSourcePath() ?? "missing"}|${missing === undefined}|${inferred?.toString() ?? "missing"}`,
      DiagnosticSeverity.Info,
      "TC"
    )
  )
  return fn
}

@probe
function target(): Int { return value() }
"#;
    let expanded = expand(
        MemoryFs::new()
            .with("/dep.tsp", "export function value(): Int { return 1 }")
            .with("/main.tsp", main),
        "/main.tsp",
    );
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("TC"))
        .unwrap_or_else(|| panic!("{:#?}", expanded.all_diagnostics()));
    assert!(
        diagnostic.message.starts_with("true|/dep.tsp|true|"),
        "{}",
        diagnostic.message
    );
    assert!(diagnostic.message.contains("Int"), "{}", diagnostic.message);
}

#[test]
fn type_nodes_references_annotations_and_declaration_flags_are_available_to_macros() {
    let source = r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Identifier,
  Node,
  TypeChecker,
  TypeReference,
  useMacroContext
} from "std/ast"
annotation Marker {}
macro probe(fn: FunctionDeclaration): Node {
  const checker: TypeChecker = useMacroContext().getTypeChecker()
  const returnType = fn.getReturnType()
  const inferred = returnType === undefined ? undefined : checker.typeOf(returnType)
  const synthetic = TypeReference.create(Identifier.create("Dep"))
  const resolved = checker.resolveDeclaration(synthetic)
  const annotations = checker.getAnnotations(fn)
  const exportedBefore = fn.isExported
  const defaultBefore = fn.isDefaultExport
  fn.isExported = true
  fn.isDefaultExport = true
  const exportedAfter = fn.isExported && fn.isDefaultExport
  fn.isExported = exportedBefore
  fn.isDefaultExport = defaultBefore
  useMacroContext().report(
    Diagnostic.create(
      `${inferred?.toString() ?? "missing"}|${resolved !== undefined}|${annotations.length > 0}|${exportedBefore}|${defaultBefore}|${exportedAfter}`,
      DiagnosticSeverity.Info,
      "OVERLOADS"
    )
  )
  return fn
}
@probe
@Marker
function target(): Dep { return Dep.create() }
class Dep {
  static create(): Dep { return Dep() }
}
"#;
    let model = SemanticModel::analyze_file("/type-checker-overloads.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("OVERLOADS"))
        .unwrap_or_else(|| panic!("{:#?}", expanded.all_diagnostics()));
    assert_eq!(diagnostic.message, "Dep|false|true|false|false|true");
}

#[test]
fn class_member_type_queries_use_the_semantic_member_symbol() {
    let source = r#"
import {
  ClassFieldDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  Node,
  useMacroContext
} from "std/ast"

macro inspect(member: ClassFieldDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const inferred = checker.typeOf(member)
  useMacroContext().report(
    Diagnostic.create(
      inferred?.toString() ?? "missing",
      DiagnosticSeverity.Info,
      "FIELD_TYPE"
    )
  )
  return member
}

class Box {
  @inspect
  value: Int = 1
}
"#;
    let expanded = expand_memory(source);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("FIELD_TYPE"))
        .unwrap_or_else(|| panic!("{:#?}", expanded.all_diagnostics()));
    assert_eq!(diagnostic.message, "Int");
}

#[test]
fn declared_member_targets_without_one_type_return_undefined_and_keep_annotations() {
    let source = r#"
import {
  ClassConstructorDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  ExportDeclaration,
  ImportDeclaration,
  InterfaceCallSignature,
  InterfaceConstructSignature,
  Node,
  VariableStatement,
  useMacroContext
} from "std/ast"
import { value } from "./dep"

annotation Marker {}

macro inspectConstructor(target: ClassConstructorDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}|${checker.getAnnotations(target).length}`,
      DiagnosticSeverity.Info,
      "CTOR"
    )
  )
  return target
}

macro inspectCall(target: InterfaceCallSignature): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}|${checker.getAnnotations(target).length}`,
      DiagnosticSeverity.Info,
      "CALL"
    )
  )
  return target
}

macro inspectConstruct(target: InterfaceConstructSignature): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}|${checker.getAnnotations(target).length}`,
      DiagnosticSeverity.Info,
      "CONSTRUCT"
    )
  )
  return target
}

macro inspectVariable(target: VariableStatement): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}`,
      DiagnosticSeverity.Info,
      "VARIABLE"
    )
  )
  return target
}

macro inspectImport(target: ImportDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}|${checker.getAnnotations(target).length}`,
      DiagnosticSeverity.Info,
      "IMPORT"
    )
  )
  return target
}

macro inspectExport(target: ExportDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.typeOf(target) === undefined}|${checker.getAnnotations(target).length}`,
      DiagnosticSeverity.Info,
      "EXPORT"
    )
  )
  return target
}

class Box {
  @inspectConstructor
  constructor() {}
}

interface Factory {
  @inspectCall()
  (): Int
  @inspectConstruct
  new (): Factory
}

@inspectVariable
const [left, right] = [1, 2]

@inspectImport
@Marker
import { helper } from "./other"

@Marker
@inspectExport
export { value }
"#;
    let expanded = expand(
        MemoryFs::new()
            .with("/dep.tsp", "export function value(): Int { return 1 }")
            .with("/other.tsp", "export function helper(): Int { return 2 }")
            .with("/main.tsp", source),
        "/main.tsp",
    );
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let message = |code: &str| {
        expanded
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code.as_deref() == Some(code))
            .unwrap_or_else(|| panic!("missing {code}: {:#?}", expanded.all_diagnostics()))
            .message
            .as_str()
    };
    assert_eq!(message("CTOR"), "true|0");
    assert_eq!(message("CALL"), "true|0");
    assert_eq!(message("CONSTRUCT"), "true|0");
    assert_eq!(message("VARIABLE"), "true");
    assert_eq!(message("IMPORT"), "true|1");
    assert_eq!(message("EXPORT"), "true|2");
}

fn expand_memory(source: &str) -> tsp_macro::ExpandedModel {
    let model = SemanticModel::analyze_file("/member-type.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    expand_model(&model)
}
