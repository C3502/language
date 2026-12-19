use tsp::ast::*;

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn expand_ok(source: &str) -> SourceFile {
    tsp::expand(source).unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)))
}

fn class_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn readonly_types_factories_mutation_clone_positions_and_diagnostics_work() {
    let expanded = expand_ok(
        r#"
import type {
  ClassDeclaration,
  ReadonlyClassDeclaration,
  ReadonlyIdentifier,
} from "std/ast"
import {
  ClassDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  Identifier,
  useMacroContext,
} from "std/ast"

function readIdentifierName(identifier: ReadonlyIdentifier): String {
  return identifier.getName()
}

macro Rewrite(target: ReadonlyClassDeclaration): ClassDeclaration {
  const identifier = target.getIdentifier()
  const originalName = readIdentifierName(identifier)

  const cloneId = identifier.clone()
  cloneId.setName("Changed")
  const cloneIsolated = cloneId.getName() === "Changed" && identifier.getName() === originalName

  const renamed: String = target.setName("Renamed").getName()

  const position = target.getSourcePosition()
  const line: Int = position?.getLine() ?? 0
  const column: Int = position?.getColumn() ?? 0
  const end: Int = position?.getEnd() ?? 0
  const hasText = target.toString().length > 0

  const uniqueName: String = Identifier.create("Unique", true).getName()
  const uniqueHygienic = uniqueName !== "Unique" && uniqueName.length > 6

  const diagnostic = Diagnostic.create("original", DiagnosticSeverity.Warning, "demo")
  const chained = diagnostic
    .setMessage("updated")
    .setSeverity(DiagnosticSeverity.Error)
    .setCode("demo-code")
  const diagnosticOk = chained.getMessage() === "updated" && chained.getSeverity() === 1 && chained.getCode() === "demo-code"

  const factoryId = Identifier.create("Factory")
  const factoryClass = ClassDeclaration.create(factoryId, [])
  const factoryOk = factoryClass.getName() === "Factory" && factoryClass.toString().length > 0

  const context = useMacroContext()
  const sourceFile = context.getSourceFile()
  const sourceOk = sourceFile.getSourcePath().length > 0 && sourceFile.getSourceText().length > 0

  const ok = originalName === "Subject"
    && cloneIsolated
    && renamed === "Renamed"
    && line >= 1
    && column >= 1
    && end > 0
    && hasText
    && uniqueHygienic
    && diagnosticOk
    && factoryOk
    && sourceOk
  return ClassDeclaration.create(Identifier.create(ok ? "ReadonlyVerified" : "ReadonlyBroken"), [])
}

@Rewrite
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["ReadonlyVerified"]);
}

#[test]
fn declaration_statement_and_expression_factories_build_nodes() {
    let expanded = expand_ok(
        r#"
import type {
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  ExpressionStatement,
  FunctionDeclaration,
  Identifier,
  IntLiteral,
  ReturnStatement,
} from "std/ast"
import {
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  ExpressionStatement,
  FunctionDeclaration,
  Identifier,
  IntLiteral,
  ReturnStatement,
} from "std/ast"

macro Build(target: ClassDeclaration) {
  const number: IntLiteral = IntLiteral.create(42)
  const returned: ReturnStatement = ReturnStatement.create(number)
  const body: BlockStatement = BlockStatement.create([returned])
  const fn: FunctionDeclaration = FunctionDeclaration.create(Identifier.create("answer"), [], body)
  const call: CallExpression = CallExpression.create(Identifier.create("answer"), [])
  const statement: ExpressionStatement = ExpressionStatement.create(call)
  const generated: ClassDeclaration = ClassDeclaration.create(Identifier.create("FactoryVerified"), [])
  return [generated, fn, statement]
}

@Build
class Original {}
"#,
    );
    assert_eq!(class_names(&expanded), ["FactoryVerified"]);
    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Function(function) if function.name.name == "answer"
    )));
    assert!(expanded.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Expression(expression) if matches!(expression.expression.kind, ExpressionKind::Call { .. })
    )));
}

#[test]
fn multi_macro_pipeline_void_drop_and_multi_node_error_behave() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Rename(node: ClassDeclaration): void { node.setName("Renamed") }
macro Drop(node: ClassDeclaration) { return [] }
macro SkipAfterDrop(node: ClassDeclaration): ClassDeclaration { return ClassDeclaration.create(Identifier.create("ShouldNotAppear"), []) }
macro Keep(node: ClassDeclaration): ClassDeclaration { return node }

@Rename
@Keep
class Subject {}

@Drop
@SkipAfterDrop
class Removed {}
"#,
    );
    assert_eq!(class_names(&expanded), ["Renamed"]);

    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Two(node: ClassDeclaration) {
  return [node, ClassDeclaration.create(Identifier.create("Extra"), [])]
}
macro Pass(node: ClassDeclaration): ClassDeclaration { return node }

@Two
@Pass
class Multi {}
"#,
    )
    .expect_err("multi-node result with a follow-up macro must fail");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-expansion")),
        "{diagnostics:?}"
    );
}

#[test]
fn async_macro_await_resolve_reject_and_is_async_work() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration, MacroDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Inspect(declaration: MacroDeclaration): ClassDeclaration {
  if (declaration.isAsync) {
    return ClassDeclaration.create(Identifier.create("AsyncDetected"), [])
  }
  return ClassDeclaration.create(Identifier.create("SyncDetected"), [])
}

@Inspect
async macro Marked(node: ClassDeclaration): Promise<ClassDeclaration> {
  const copy = await Promise.resolve(node)
  return Promise.resolve(copy)
}

async macro Rename(node: ClassDeclaration): Promise<ClassDeclaration> {
  const copy = await Promise.resolve(node)
  return ClassDeclaration.create(Identifier.create("Awaited"), [])
}
"#,
    );
    assert!(class_names(&expanded).contains(&"AsyncDetected"));

    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { Error } from "std"
import type { Promise } from "std/async"

async macro Reject(node: ClassDeclaration): Promise<ClassDeclaration> {
  return Promise.reject(new Error("rejected-macro"))
}

@Reject
class Subject {}
"#,
    )
    .expect_err("rejected async macro must produce a diagnostic");
    assert!(
        messages(&diagnostics).contains("rejected-macro"),
        "{diagnostics:?}"
    );
}

fn function_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Function(function) => Some(function.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn informational_and_warning_diagnostics_never_abort_expansion() {
    let expanded = expand_ok(
        r#"
import type { FunctionDeclaration } from "std/ast"
import { Diagnostic, DiagnosticSeverity, useMacroContext } from "std/ast"

macro ReportInfo(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("macro ran", DiagnosticSeverity.Info))
}

macro ReportWarning(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("macro warned", DiagnosticSeverity.Warning))
}

@ReportInfo
function InfoSubject() {}

@ReportWarning
function WarningSubject() {}
"#,
    );
    assert_eq!(function_names(&expanded), ["InfoSubject", "WarningSubject"]);
}

#[test]
fn in_place_array_mutations_are_written_back() {
    let expanded = expand_ok(
        r#"
import type { FunctionDeclaration } from "std/ast"
import { ExpressionStatement, IntLiteral } from "std/ast"

macro AppendStatement(target: FunctionDeclaration): void {
  target.getBody().statements.push(ExpressionStatement.create(IntLiteral.create(42)))
}

@AppendStatement
function Subject() {}
"#,
    );
    let body = expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Function(function) => Some(&function.body),
            _ => None,
        })
        .expect("the macro target function must survive expansion");
    assert_eq!(
        body.statements.len(),
        1,
        "the pushed statement must be written back onto the function body"
    );
}

#[test]
fn every_ast_node_factory_is_callable_at_macro_runtime() {
    let diagnostics = tsp::expand(
        r#"import type { ClassDeclaration } from "std/ast"
import {
  ClassDeclaration,
  AnnotationDeclaration,
  AwaitExpression,
  BlockStatement,
  ClassConstructorDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassMethodDeclaration,
  ClassSetterDeclaration,
  ConditionalType,
  DeclareGlobalDeclaration,
  GeneratorFunctionExpression,
  Identifier,
  IdentifierPattern,
  ImportExpression,
  IndexedAccessType,
  InferType,
  InterfaceCallSignature,
  InterfaceConstructSignature,
  InterfaceFieldDeclaration,
  InterfaceGetterDeclaration,
  InterfaceMethodDeclaration,
  InterfaceSetterDeclaration,
  MatchArm,
  MatchExpression,
  IntLiteral,
  Parameter,
  ParenthesizedType,
  QuoteExpression,
  StaticBlockDeclaration,
  TypeMatch,
  TypeMatchArm,
  TypeQuery,
  TypeReference,
  YieldExpression,
} from "std/ast"

macro BuildAnnotationDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = AnnotationDeclaration.create(Identifier.create("Marker"), [Parameter.create(Identifier.create("value"))])
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok0" : "Bad0"), [])
}

@BuildAnnotationDeclaration
class Subject0 {}

macro BuildDeclareGlobalDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = DeclareGlobalDeclaration.create([])
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok1" : "Bad1"), [])
}

@BuildDeclareGlobalDeclaration
class Subject1 {}

macro BuildClassFieldDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = ClassFieldDeclaration.create(Identifier.create("field"), TypeReference.create("Int"), IntLiteral.create(1))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok2" : "Bad2"), [])
}

@BuildClassFieldDeclaration
class Subject2 {}

macro BuildClassMethodDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = ClassMethodDeclaration.create(Identifier.create("run"), [Parameter.create(Identifier.create("value"))], BlockStatement.create([]), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok3" : "Bad3"), [])
}

@BuildClassMethodDeclaration
class Subject3 {}

macro BuildClassGetterDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = ClassGetterDeclaration.create(Identifier.create("value"), BlockStatement.create([]), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok4" : "Bad4"), [])
}

@BuildClassGetterDeclaration
class Subject4 {}

macro BuildClassSetterDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = ClassSetterDeclaration.create(Identifier.create("value"), [Parameter.create(Identifier.create("value"))], BlockStatement.create([]))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok5" : "Bad5"), [])
}

@BuildClassSetterDeclaration
class Subject5 {}

macro BuildClassConstructorDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = ClassConstructorDeclaration.create([Parameter.create(Identifier.create("value"))], BlockStatement.create([]))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok6" : "Bad6"), [])
}

@BuildClassConstructorDeclaration
class Subject6 {}

macro BuildStaticBlockDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = StaticBlockDeclaration.create(BlockStatement.create([]))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok7" : "Bad7"), [])
}

@BuildStaticBlockDeclaration
class Subject7 {}

macro BuildInterfaceFieldDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceFieldDeclaration.create(Identifier.create("field"), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok8" : "Bad8"), [])
}

@BuildInterfaceFieldDeclaration
class Subject8 {}

macro BuildInterfaceMethodDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceMethodDeclaration.create(Identifier.create("run"), [Parameter.create(Identifier.create("value"))], TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok9" : "Bad9"), [])
}

@BuildInterfaceMethodDeclaration
class Subject9 {}

macro BuildInterfaceGetterDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceGetterDeclaration.create(Identifier.create("value"), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok10" : "Bad10"), [])
}

@BuildInterfaceGetterDeclaration
class Subject10 {}

macro BuildInterfaceSetterDeclaration(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceSetterDeclaration.create(Identifier.create("value"), [Parameter.create(Identifier.create("value"))])
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok11" : "Bad11"), [])
}

@BuildInterfaceSetterDeclaration
class Subject11 {}

macro BuildInterfaceCallSignature(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceCallSignature.create([Parameter.create(Identifier.create("value"))], TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok12" : "Bad12"), [])
}

@BuildInterfaceCallSignature
class Subject12 {}

macro BuildInterfaceConstructSignature(node: ClassDeclaration): ClassDeclaration {
  const built = InterfaceConstructSignature.create([Parameter.create(Identifier.create("value"))], TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok13" : "Bad13"), [])
}

@BuildInterfaceConstructSignature
class Subject13 {}

macro BuildGeneratorFunctionExpression(node: ClassDeclaration): ClassDeclaration {
  const built = GeneratorFunctionExpression.create([Parameter.create(Identifier.create("value"))], BlockStatement.create([]), [], false)
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok14" : "Bad14"), [])
}

@BuildGeneratorFunctionExpression
class Subject14 {}

macro BuildMatchExpression(node: ClassDeclaration): ClassDeclaration {
  const built = MatchExpression.create(IntLiteral.create(1), [])
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok15" : "Bad15"), [])
}

@BuildMatchExpression
class Subject15 {}

macro BuildMatchArm(node: ClassDeclaration): ClassDeclaration {
  const built = MatchArm.create(IdentifierPattern.create("value"), IntLiteral.create(1))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok16" : "Bad16"), [])
}

@BuildMatchArm
class Subject16 {}

macro BuildAwaitExpression(node: ClassDeclaration): ClassDeclaration {
  const built = AwaitExpression.create(IntLiteral.create(1))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok17" : "Bad17"), [])
}

@BuildAwaitExpression
class Subject17 {}

macro BuildYieldExpression(node: ClassDeclaration): ClassDeclaration {
  const built = YieldExpression.create(IntLiteral.create(1), false)
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok18" : "Bad18"), [])
}

@BuildYieldExpression
class Subject18 {}

macro BuildImportExpression(node: ClassDeclaration): ClassDeclaration {
  const built = ImportExpression.create("./module")
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok19" : "Bad19"), [])
}

@BuildImportExpression
class Subject19 {}

macro BuildQuoteExpression(node: ClassDeclaration): ClassDeclaration {
  const built = QuoteExpression.create(IntLiteral.create(1))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok20" : "Bad20"), [])
}

@BuildQuoteExpression
class Subject20 {}

macro BuildTypeQuery(node: ClassDeclaration): ClassDeclaration {
  const built = TypeQuery.create(Identifier.create("value"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok21" : "Bad21"), [])
}

@BuildTypeQuery
class Subject21 {}

macro BuildIndexedAccessType(node: ClassDeclaration): ClassDeclaration {
  const built = IndexedAccessType.create(TypeReference.create("Tuple"), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok22" : "Bad22"), [])
}

@BuildIndexedAccessType
class Subject22 {}

macro BuildInferType(node: ClassDeclaration): ClassDeclaration {
  const built = InferType.create(Identifier.create("Element"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok23" : "Bad23"), [])
}

@BuildInferType
class Subject23 {}

macro BuildTypeMatch(node: ClassDeclaration): ClassDeclaration {
  const built = TypeMatch.create(TypeReference.create("T"), [])
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok24" : "Bad24"), [])
}

@BuildTypeMatch
class Subject24 {}

macro BuildTypeMatchArm(node: ClassDeclaration): ClassDeclaration {
  const built = TypeMatchArm.create(TypeReference.create("Int"), TypeReference.create("Int"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok25" : "Bad25"), [])
}

@BuildTypeMatchArm
class Subject25 {}

macro BuildConditionalType(node: ClassDeclaration): ClassDeclaration {
  const built = ConditionalType.create(TypeReference.create("C"), TypeReference.create("E"), TypeReference.create("X"), TypeReference.create("Y"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok26" : "Bad26"), [])
}

@BuildConditionalType
class Subject26 {}

macro BuildParenthesizedType(node: ClassDeclaration): ClassDeclaration {
  const built = ParenthesizedType.create(TypeReference.create("T"))
  return ClassDeclaration.create(Identifier.create(built !== undefined ? "Ok27" : "Bad27"), [])
}

@BuildParenthesizedType
class Subject27 {}

"#,
    );
    assert!(diagnostics.is_ok(), "{diagnostics:?}");
}

#[test]
fn error_diagnostics_abort_expansion() {
    let diagnostics = tsp::expand(
        r#"
import type { FunctionDeclaration } from "std/ast"
import { Diagnostic, DiagnosticSeverity, useMacroContext } from "std/ast"

macro ReportError(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("fatal report", DiagnosticSeverity.Error))
}

@ReportError
function ErrorSubject() {}
"#,
    )
    .expect_err("an error diagnostic must abort macro expansion");
    assert!(
        messages(&diagnostics).contains("fatal report"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity.is_error()),
        "{diagnostics:?}"
    );
}
