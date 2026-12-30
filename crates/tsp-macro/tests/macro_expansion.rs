//! Integration tests for compile-time user macro expansion.
//!
//! Each test analyzes a real TSP program, runs the fixed-point expansion
//! engine, and checks rewritten source, diagnostics, lowered execution, or
//! cross-module behavior.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_diagnostics::Severity;
use tsp_ir::lower_program;
use tsp_macro::{
    eval_named, expand_file_with_target, expand_model, has_user_macros, map_expanded_offset,
    EvalCapabilities, ExpandedModel, RuntimeValue,
};
use tsp_sema::{
    ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget, SemanticModel,
};

const HOST: CompilationTarget = CompilationTarget {
    platform: PlatformTarget::MacOS,
    architecture: ArchitectureTarget::X64,
    evaluation: EvaluationPhase::Runtime,
};

fn expand(source: &str) -> ExpandedModel {
    expand_file_with_target("main.tsp", source, HOST)
}

fn entry_source(expanded: &ExpandedModel) -> String {
    let model = &expanded.model;
    let entry = model.modules().module(model.modules().entry);
    model.sources().get(entry.source_id).text().to_string()
}

fn expect_main_int(expanded: &ExpandedModel, expected: i64) {
    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:?}",
        expanded.all_diagnostics()
    );
    let program = lower_program(&expanded.model);
    assert!(
        !program.diagnostics.has_errors(),
        "unexpected lowering errors: {:?}",
        program.diagnostics
    );
    let value = eval_named(
        &program,
        "main",
        Vec::new(),
        EvalCapabilities::compile_time(),
    )
    .expect("main should evaluate at compile time");
    assert_eq!(value, RuntimeValue::Int(expected));
}

#[test]
fn single_node_replacement_with_quote_and_spread() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro emit(fn: FunctionDeclaration, value: Int, ...extra: String[]): Node {
  const prefix = "function ";
  return quote {
    ${prefix}${fn.getIdentifier()?.getName() ?? ""}(): Int { return ${value} }
    ${...extra}
  }
}

@emit(5, "function helper(): Int { return 2 }")
function base(): Int { return 0 }

function main(): Int {
  return base() + helper()
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@emit"), "{source}");
    assert!(
        source.contains("function base(): Int { return 5 }"),
        "{source}"
    );
    assert!(
        source.contains("function helper(): Int { return 2 }"),
        "{source}"
    );
    expect_main_int(&expanded, 7);
}

#[test]
fn primitive_literal_nodes_render_into_quotes_and_evaluate() {
    let expanded = expand(
        r#"
import {
  BooleanLiteral,
  FloatLiteral,
  FunctionDeclaration,
  IntLiteral,
  Node,
  NullLiteral,
  StringLiteral,
  UndefinedLiteral
} from "std/ast"

macro emitLiterals(fn: FunctionDeclaration): Node {
  const prefix = "function "
  const target = fn.getIdentifier()?.getName() ?? ""
  const integer = IntLiteral.create(1).setValue(42)
  const text = StringLiteral.create("before").setValue("hello \"quote\"\n")
  const enabled = BooleanLiteral.create(false).setValue(true)
  const ratio = FloatLiteral.create(1.0).setValue(2.5)
  const nothing = NullLiteral.create()
  const missing = UndefinedLiteral.create()
  return quote {
    ${prefix}${target}(): Int {
      const actualText = ${text}
      const actualEnabled = ${enabled}
      const actualRatio = ${ratio}
      const actualNothing = ${nothing}
      const actualMissing = ${missing}
      if (
        actualText !== "hello \"quote\"\n" ||
        !actualEnabled ||
        actualRatio !== 2.5 ||
        actualNothing !== null ||
        actualMissing !== undefined
      ) {
        return 0
      }
      return ${integer}
    }
  }
}

@emitLiterals
function main(): Int { return 0 }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains(r#""hello \"quote\"\n""#), "{source}");
    expect_main_int(&expanded, 42);
}

#[test]
fn type_nodes_construct_render_and_splice_nested_types() {
    let expanded = expand(
        r#"
import {
  ArrayType,
  FunctionDeclaration,
  Identifier,
  LiteralType,
  Node,
  TypeReference,
  UnionType
} from "std/ast"

type Box<T> = readonly T[]

macro emitTypes(fn: FunctionDeclaration): Node {
  const intType = TypeReference.create(Identifier.create("Int"))
  const box = TypeReference.create(Identifier.create("Box"), [intType])
  const payload = UnionType.create([TypeReference.create(Identifier.create("Int")), LiteralType.create("missing")])
  const values = ArrayType.create(TypeReference.create(Identifier.create("Int")))
  return quote {
    type Wrapped = ${box}
    type Payload = ${payload}
    function read(items: ${values}): Payload {
      if (items.length === 0) {
        return "missing"
      }
      return items[0]
    }
    function ${fn.getIdentifier()?.getName() ?? "main"}(): Int {
      const value: Payload = read([42])
      return value === 42 ? 42 : 0
    }
  }
}

@emitTypes
function main(): Int { return 0 }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains("Wrapped = Box<Int>"), "{source}");
    assert!(source.contains("Payload = Int | \"missing\""), "{source}");
    assert!(source.contains("read("), "{source}");
    assert!(source.contains(": Int[]):"), "{source}");
    expect_main_int(&expanded, 42);
}

#[test]
fn pattern_nodes_construct_render_and_splice_into_match_arms() {
    let expanded = expand(
        r#"
import {
  ArrayPattern,
  EnumPattern,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  LiteralPattern,
  Node,
  TypePattern,
  TypeReference,
  WildcardPattern
} from "std/ast"

enum Choice { Value(Int), Other() }

macro emitPatterns(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  const arrayPattern = ArrayPattern.create(
    [
      IdentifierPattern.create(Identifier.create("head")),
      undefined,
      WildcardPattern.create()
    ],
    IdentifierPattern.create(Identifier.create("tail"))
  )
  const typePattern = TypePattern.create(
    TypeReference.create(Identifier.create("Int")),
    Identifier.create("bound")
  )
  const enumPattern = EnumPattern.create(
    Identifier.create("Choice.Value"),
    [LiteralPattern.create(IntLiteral.create(5))],
    true
  )
  return quote {
    function ${name}Result(): Int {
      const values: Int[] = [10, 20, 30, 40, 50]
      const arrayMatch: Int = match (values) {
        ${arrayPattern} => head + tail.length,
        _ => 0
      }
      const typeMatch: Int = match (42) {
        ${typePattern} => bound
      }
      const choice: Choice = Choice.Value(5)
      const enumMatch: Int = match (choice) {
        ${enumPattern} => 5,
        _ => 0
      }
      return arrayMatch + typeMatch + enumMatch
    }
  }
}

@emitPatterns
function seed(): Int { return 0 }

function main(): Int { return seedResult() }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains("[head, , _, ...tail]"), "{source}");
    assert!(source.contains("(bound: Int)"), "{source}");
    assert!(source.contains("Choice.Value(5)"), "{source}");
    expect_main_int(&expanded, 59);
}

#[test]
fn multi_node_array_splice_generates_helper_functions() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro helpers(fn: FunctionDeclaration): Node[] {
  const prefix = "function ";
  const stem = fn.getIdentifier()?.getName() ?? "";
  return [
    quote { ${prefix}${stem}A(): Int { return 20 } },
    quote { ${prefix}${stem}B(): Int { return 22 } }
  ]
}

@helpers
function base(): Int { return 0 }

function main(): Int {
  return baseA() + baseB()
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@helpers"), "{source}");
    assert!(
        source.contains("function baseA(): Int { return 20 }"),
        "{source}"
    );
    assert!(
        source.contains("function baseB(): Int { return 22 }"),
        "{source}"
    );
    expect_main_int(&expanded, 42);
}

#[test]
fn empty_array_removes_annotated_declaration() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro remove(fn: Node): Node[] {
  return []
}

@remove
function gone(): Int { return 99 }

function main(): Int {
  return 5
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@remove"), "{source}");
    assert!(!source.contains("function gone"), "{source}");
    expect_main_int(&expanded, 5);
}

#[test]
fn void_macro_mutates_identifier_in_place() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, Identifier, Node } from "std/ast"

macro replaceIdentifier(fn: FunctionDeclaration): void {
  fn.setIdentifier(Identifier.create("replacementName"))
}

macro renameBySetter(fn: FunctionDeclaration): void {
  fn.getIdentifier()?.setName("fromSetter")
}

macro renameThenQuote(fn: FunctionDeclaration): Node {
  fn.getIdentifier()?.setName("quoted")
  const prefix = "function "
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? ""}Copy(): Int { return 4 } }
}

@replaceIdentifier
function first(): Int { return 11 }

@renameBySetter
function second(): Int { return 31 }

@renameThenQuote
function third(): Int { return 0 }

function main(): Int {
  return replacementName() + fromSetter() + quotedCopy()
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@replaceIdentifier"), "{source}");
    assert!(
        source.contains("function replacementName(): Int"),
        "{source}"
    );
    assert!(source.contains("function fromSetter(): Int"), "{source}");
    assert!(source.contains("function quotedCopy(): Int"), "{source}");
    expect_main_int(&expanded, 46);
}

#[test]
fn multi_annotation_pipeline_and_nested_class_members() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro outer(fn: FunctionDeclaration): Node {
  const prefix = "function "
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? ""}Mid(): Int { return 1 } }
}

macro inner(fn: FunctionDeclaration): Node {
  const prefix = "function "
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? ""}Final(): Int { return 5 } }
}

@outer
@inner
function base(): Int { return 0 }

macro renameMethod(member: Node): Node {
  return quote { renamed(): Int { return this.value } }
}

macro staticHelper(member: Node): Node {
  const prefix = "static "
  return quote { ${prefix}helper(): Int { return 100 } }
}

class Box {
  value: Int = 7;
  @renameMethod
  oldMethod(): Int { return this.value }
  @staticHelper
  placeholder(): Int { return 0 }
}

function main(): Int {
  return baseMidFinal() + Box().renamed() + Box.helper()
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(
        source.contains("function baseMidFinal(): Int { return 5 }"),
        "{source}"
    );
    assert!(source.contains("renamed(): Int"), "{source}");
    assert!(
        source.contains("static helper(): Int { return 100 }"),
        "{source}"
    );
    assert!(!source.contains("@outer"), "{source}");
    assert!(!source.contains("@renameMethod"), "{source}");
    expect_main_int(&expanded, 112);
}

#[test]
fn expression_nodes_construct_render_and_evaluate_in_quotes() {
    let expanded = expand(
        r#"
import {
  BinaryExpression,
  BinaryOperator,
  CallExpression,
  ConditionalExpression,
  FunctionDeclaration,
  Identifier,
  IntLiteral,
  MemberExpression,
  Node,
  ParenthesizedExpression,
  UnaryExpression,
  UnaryOperator
} from "std/ast"

class Box {
  static answer(): Int { return 40 }
}

macro emitExpression(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const one = IntLiteral.create(1)
  const condition = ParenthesizedExpression.create(
    BinaryExpression.create(one, BinaryOperator.Equal, one, true)
  )
  const callee = CallExpression.create(
    MemberExpression.create(Identifier.create("Box"), Identifier.create("answer"))
  )
  const fallback = UnaryExpression.create(
    UnaryOperator.Negation,
    IntLiteral.create(7)
  )
  const choice = ConditionalExpression.create(condition, callee, fallback)
  return quote {
    function ${name}(): Int {
      return ${choice}
    }
  }
}

@emitExpression
function seed(): Int { return 0 }

function main(): Int { return seed() }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains("(1 === 1) ? Box.answer() : -7"), "{source}");
    expect_main_int(&expanded, 40);
}

#[test]
fn wave8_expression_factories_render_splice_and_evaluate_in_quotes() {
    let expanded = expand(
        r#"
import {
  ArrayLiteral,
  ArrowFunctionExpression,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  Interpolation,
  LiteralPattern,
  MatchArm,
  MatchExpression,
  Node,
  Parameter,
  StringLiteral,
  TemplateLiteral,
  TypeReference,
  WildcardPattern
} from "std/ast"

macro emitWave8Expression(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const parameter = Parameter.create(
    IdentifierPattern.create(Identifier.create("value")),
    TypeReference.create(Identifier.create("Int"))
  )
  const arm = MatchArm.create(
    LiteralPattern.create(IntLiteral.create(40)),
    IntLiteral.create(42)
  )
  const fallback = MatchArm.create(WildcardPattern.create(), IntLiteral.create(0))
  const dispatch = MatchExpression.create(
    Identifier.create("value"),
    [arm, fallback]
  )
  const compute = ArrowFunctionExpression.create([parameter], dispatch)
  const values = ArrayLiteral.create([IntLiteral.create(40), IntLiteral.create(2)])
  const template = TemplateLiteral.create(
    ["result: ", ""],
    [Interpolation.create(StringLiteral.create("ok"))]
  )
  return quote {
    function ${name}(): Int {
      const message = ${template}
      const values = ${values}
      const compute = ${compute}
      return compute(values[0])
    }
  }
}

@emitWave8Expression
function seed(): Int { return 0 }

function main(): Int { return seed() }
"#,
    );

    expect_main_int(&expanded, 42);
}

#[test]
fn statement_nodes_construct_render_and_evaluate_in_quotes() {
    let expanded = expand(
        r#"
import {
  BinaryExpression,
  BinaryOperator,
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IfStatement,
  IntLiteral,
  Node,
  ReturnStatement,
  VariableKind,
  VariableStatement
} from "std/ast"

macro emitStatements(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const pattern = IdentifierPattern.create(Identifier.create("value"))
  const declaration = VariableStatement.create(
    VariableKind.Let,
    pattern,
    undefined,
    IntLiteral.create(41)
  )
  const condition = BinaryExpression.create(
    Identifier.create("value"),
    BinaryOperator.Equal,
    IntLiteral.create(41),
    true
  )
  const thenBranch = BlockStatement.create([
    ReturnStatement.create(Identifier.create("value"))
  ])
  const elseBranch = BlockStatement.create([
    ReturnStatement.create(IntLiteral.create(0))
  ])
  const body = BlockStatement.create([
    declaration,
    IfStatement.create(condition, thenBranch, elseBranch)
  ])
  return quote { function ${name}Result(): Int ${body} }
}

@emitStatements
function seed(): Int { return 0 }

function main(): Int { return seedResult() }
"#,
    );

    let source = entry_source(&expanded);
    assert!(
        source.contains("function seedResult(): Int { let value = 41; if (value === 41) { return value; } else { return 0; } }"),
        "{source}"
    );
    expect_main_int(&expanded, 41);
}

#[test]
fn macro_context_target_and_diagnostic_reporting() {
    let source = r#"
import { FunctionDeclaration, Diagnostic, DiagnosticSeverity, Node, useMacroContext } from "std/ast"

macro platformValue(fn: FunctionDeclaration): Node {
  useMacroContext().report(
    Diagnostic.create("macro warning", DiagnosticSeverity.Warning, "W042", fn)
  )
  const prefix = "function "
  const platform = useMacroContext().getPlatformTarget()
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? ""}Value(): Int { return ${platform} } }
}

@platformValue
function placeholder(): Int { return 0 }

function main(): Int {
  return placeholderValue()
}
"#;

    let macos = expand_file_with_target(
        "main.tsp",
        source,
        CompilationTarget {
            platform: PlatformTarget::MacOS,
            architecture: ArchitectureTarget::X64,
            evaluation: EvaluationPhase::Runtime,
        },
    );
    let linux = expand_file_with_target(
        "main.tsp",
        source,
        CompilationTarget {
            platform: PlatformTarget::Linux,
            architecture: ArchitectureTarget::X64,
            evaluation: EvaluationPhase::Runtime,
        },
    );

    let diagnostics = &macos.diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[0].code.as_deref(), Some("W042"));
    assert_eq!(diagnostics[0].message, "macro warning");
    assert!(macos
        .all_diagnostics()
        .iter()
        .any(|diag| diag.code.as_deref() == Some("W042")));

    assert!(entry_source(&macos).contains("return 1"));
    assert!(entry_source(&linux).contains("return 2"));
    expect_main_int(&macos, 1);
    expect_main_int(&linux, 2);
}

#[test]
fn ill_typed_macro_invocation_is_diagnosed_and_not_executed() {
    let source = r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro gate(fn: FunctionDeclaration, value: Int): Node {
  useMacroContext().report(
    Diagnostic.create(
      fn.getIdentifier()?.getName() ?? "missing",
      DiagnosticSeverity.Warning,
      "MACRO_RAN"
    )
  )
  return fn
}

@gate(7)
function valid(): Int { return 1 }

@gate("wrong")
function invalid(): Int { return 2 }
"#;

    let expanded = expand(source);
    let diagnostics = expanded.all_diagnostics();
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E3058")
                && diagnostic.message.contains("no matching call to `gate`")
        }),
        "{diagnostics:#?}"
    );

    let executions: Vec<_> = expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("MACRO_RAN"))
        .collect();
    assert_eq!(
        executions.len(),
        1,
        "invalid invocation executed: {executions:#?}; diagnostics: {diagnostics:#?}"
    );
    assert_eq!(executions[0].message, "valid");
    assert!(expanded.has_errors(), "{diagnostics:#?}");
}

#[test]
fn macro_context_source_file_is_a_stable_snapshot_and_can_splice_a_statement() {
    let source = r#"
import { Node, useMacroContext } from "std/ast"

macro copyMarker(fn: Node): Node {
  const context = useMacroContext()
  const file = context.getSourceFile()
  const statements = file.statements
  const marker = statements[4]
  if (
    file.getSourcePath() !== "/macro-source-file.tsp" ||
    file.getSourceText() !== file.clone().toString() ||
    statements.length !== 6 ||
    marker.toString() !== "marker()"
  ) {
    return fn
  }
  return marker
}

@copyMarker
function placeholder(): void {}
function marker(): Int { return 40 }
marker()
function main(): Int { return 2 }
"#;
    let expanded = expand_file_with_target("/macro-source-file.tsp", source, HOST);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    assert!(
        !entry_source(&expanded).contains("@copyMarker"),
        "{}",
        entry_source(&expanded)
    );
    let entry = expanded
        .model
        .modules()
        .module(expanded.model.modules().entry);
    let marker_expressions = entry
        .ast
        .items
        .iter()
        .filter(|item| {
            matches!(
                item,
                tsp_syntax::ast::ModuleItem::Statement(statement)
                    if matches!(statement.kind, tsp_syntax::ast::StmtKind::Expr { .. })
            )
        })
        .count();
    assert_eq!(marker_expressions, 2);
    expect_main_int(&expanded, 2);
}

#[test]
fn macro_type_checker_queries_render_semantic_types_into_generated_code() {
    let source = r#"
import { Ordering } from "std/operator"
import { FunctionDeclaration, Node, useMacroContext } from "std/ast"

macro inspect(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const inferred = checker.typeOf(fn)
  if (inferred === undefined) return fn
  let result = 0
  if (inferred.toString().length > 0) result += 1
  const repeated = checker.typeOf(fn)
  if (
    repeated !== undefined &&
    inferred.equals(repeated) &&
    inferred.compareTo(repeated) === Ordering.Equal
  ) {
    result += 2
  }
  const identifier = fn.getIdentifier()
  if (identifier !== undefined && checker.resolveDeclaration(identifier) !== undefined) {
    result += 4
  }
  if (checker.getImportedSourceFile("std/ast") !== undefined) {
    result += 8
  }
  const name = fn.getIdentifier()?.getName() ?? ""
  return quote { function ${name}Result(): Int { return ${result} } }
}

@inspect
function probe(): Int { return 0 }

function main(): Int { return probeResult() }
"#;
    let expanded = expand(source);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    assert!(entry_source(&expanded).contains("probeResult(): Int { return 15 }"));
    expect_main_int(&expanded, 15);
}

#[test]
fn macro_type_checker_covers_type_nodes_annotations_and_declaration_flags() {
    let source = r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Identifier,
  Node,
  TypeReference,
  useMacroContext
} from "std/ast"

annotation Marker {}

macro inspect(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const returnType = fn.getReturnType()
  const inferred = returnType === undefined ? undefined : checker.typeOf(returnType)
  const identifier = fn.getIdentifier()
  const resolved =
    identifier !== undefined &&
    checker.resolveDeclaration(identifier) !== undefined
  const annotations = checker.getAnnotations(fn)
  const synthetic = TypeReference.create(Identifier.create("Int"))
  const unresolved = checker.resolveDeclaration(synthetic) === undefined
  const initial =
    !fn.isExported &&
    !fn.isDefaultExport
  fn.isExported = true
  fn.isDefaultExport = false
  const changed =
    fn.isExported &&
    !fn.isDefaultExport

  if (
    inferred?.toString() !== "Int" ||
    !resolved ||
    annotations.length !== 1 ||
    !unresolved ||
    !initial ||
    !changed
  ) {
    useMacroContext().report(
      Diagnostic.create(
        "macro type checker contract query failed",
        DiagnosticSeverity.Error,
        "TYPE_CHECKER_CONTRACT"
      )
    )
  }
  return fn
}

@inspect
@Marker
function target(): Int { return 1 }
"#;
    let expanded = expand(source);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("TYPE_CHECKER_CONTRACT")),
        "{:#?}",
        expanded.all_diagnostics()
    );
    assert!(
        entry_source(&expanded).contains("export function target(): Int"),
        "{}",
        entry_source(&expanded)
    );
}

#[test]
fn infinite_macro_recursion_hits_depth_limit() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro loop(fn: FunctionDeclaration): Node {
  const prefix = "function "
  return quote {
    @loop
    ${prefix}${fn.getIdentifier()?.getName() ?? ""}Again(): Int { return 1 }
  }
}

@loop
function start(): Int { return 0 }
"#,
    );

    assert!(expanded.has_errors());
    let limit = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E5001"))
        .expect("recursion limit diagnostic");
    assert_eq!(limit.severity, Severity::Error);
    assert!(limit.message.contains("maximum recursion depth"));
}

#[test]
fn cross_module_macro_import() {
    let dir = temporary_dir("tsp-macro-cross");
    let macros_path = dir.join("macros.tsp");
    let main_path = dir.join("main.tsp");
    fs::write(
        &macros_path,
        r#"
import { FunctionDeclaration, Identifier, Node } from "std/ast"

export macro rename(fn: FunctionDeclaration): void {
  fn.setIdentifier(Identifier.create("crossRenamed"))
}
"#,
    )
    .expect("write macro module");
    let main_source = r#"
import { rename } from "./macros.tsp"

@rename
function original(): Int { return 23 }

function main(): Int {
  return crossRenamed()
}
"#;
    fs::write(&main_path, main_source).expect("write entry module");

    let initial = SemanticModel::analyze_disk_file(&main_path).expect("analyze project");
    assert!(has_user_macros(&initial));
    let expanded = expand_file_with_target(
        &main_path.to_string_lossy(),
        main_source,
        CompilationTarget::host(),
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@rename"), "{source}");
    assert!(source.contains("function crossRenamed(): Int"), "{source}");
    expect_main_int(&expanded, 23);

    let from_model = expand_model(&initial);
    assert!(
        !from_model.has_errors(),
        "{:?}",
        from_model.all_diagnostics()
    );
    expect_main_int(&from_model, 23);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn declaration_file_macro_implementation_link_expands() {
    let dir = temporary_dir("tsp-macro-dtsp");
    let api_path = dir.join("api.d.tsp");
    let impl_path = dir.join("impl.tsp");
    let main_path = dir.join("main.tsp");
    fs::write(
        &api_path,
        r#"
import { Implementation } from "std"
import type { FunctionDeclaration, Node } from "std/ast"

@Implementation("./impl.tsp")
export macro constant(fn: FunctionDeclaration, value: Int): Node
"#,
    )
    .expect("write declaration module");
    fs::write(
        &impl_path,
        r#"
import type { FunctionDeclaration, Node } from "std/ast"

export macro constant(fn: FunctionDeclaration, value: Int): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  return quote {
    function ${name}(): Int { return ${value} }
  }
}
"#,
    )
    .expect("write macro implementation module");
    let main_source = r#"
import { constant } from "./api.d.tsp"

@constant(42)
function generated(): Int { return 0 }

function main(): Int {
  return generated()
}
"#;
    fs::write(&main_path, main_source).expect("write entry module");

    let initial = SemanticModel::analyze_disk_file(&main_path).expect("analyze project");
    assert!(
        !initial.has_errors(),
        "unexpected semantic errors: {:?}",
        initial.diagnostics()
    );
    assert!(
        initial.implementation_links().iter().any(|link| {
            link.decl_module != link.target_module
                && initial
                    .modules()
                    .module(link.decl_module)
                    .is_declaration_file
        }),
        "expected a declaration-file implementation link"
    );
    assert!(has_user_macros(&initial));

    let expanded = expand_file_with_target(
        &main_path.to_string_lossy(),
        main_source,
        CompilationTarget::host(),
    );
    assert!(
        !expanded.has_errors(),
        "unexpected expansion errors: {:?}",
        expanded.all_diagnostics()
    );
    let source = entry_source(&expanded);
    assert!(!source.contains("@constant"), "{source}");
    assert!(source.contains("function generated(): Int"), "{source}");
    assert!(source.contains("return 42"), "{source}");
    expect_main_int(&expanded, 42);

    let from_model = expand_model(&initial);
    assert!(
        !from_model.has_errors(),
        "{:?}",
        from_model.all_diagnostics()
    );
    expect_main_int(&from_model, 42);
    let _ = fs::remove_dir_all(&dir);
}

fn temporary_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temporary test directory");
    dir
}

#[test]
fn span_mappings_cover_shifted_and_macro_replaced_regions() {
    let source = "\
import { FunctionDeclaration, Node } from \"std/ast\"

macro duplicate(fn: FunctionDeclaration): Node {
  const prefix = \"function \"
  return quote { ${prefix}${fn.getIdentifier()?.getName() ?? \"\"}(): Int { return 7 } }
}

const before: Int = 1

@duplicate
function base(): Int { return 0 }

const after: Int = 2

function main(): Int { return before + after + base() }
";
    let expanded = expand(source);
    let expanded_source = entry_source(&expanded);
    let mappings = expanded.span_mappings_for("main.tsp");
    assert!(!mappings.is_empty(), "expected span mappings for entry");

    // Mappings are sorted, non-empty, gapless, and cover the whole output.
    let mut cursor = 0u32;
    for mapping in mappings {
        assert_eq!(mapping.expanded_start, cursor);
        assert!(mapping.expanded_end > mapping.expanded_start);
        cursor = mapping.expanded_end;
    }
    assert_eq!(cursor as usize, expanded_source.len());

    // An unchanged region after the expansion is shifted in the expanded text
    // but maps byte-for-byte back to its raw source location.
    let needle = "const after: Int = 2";
    let expanded_offset = expanded_source.find(needle).expect("shifted needle") as u32;
    let raw_offset = source.find(needle).expect("raw needle") as u32;
    assert_ne!(expanded_offset, raw_offset);
    assert_eq!(
        map_expanded_offset(mappings, expanded_offset, false),
        raw_offset
    );
    assert_eq!(
        map_expanded_offset(mappings, expanded_offset + needle.len() as u32, true),
        raw_offset + needle.len() as u32
    );

    // Any offset inside the macro-replaced region maps range starts to the
    // invocation start and range ends to the end of the rewritten target.
    let invocation_start = source.find("@duplicate").expect("annotation") as u32;
    let target = "function base(): Int { return 0 }";
    let invocation_end = (source.find(target).expect("target") + target.len()) as u32;
    let before_end = expanded_source
        .find("const before: Int = 1")
        .expect("before")
        + "const before: Int = 1".len();
    // `before_end` is followed by the unchanged `\n\n` separator; skip it to
    // land inside the generated replacement text.
    let inside_replaced = before_end as u32 + 3;
    assert!(
        inside_replaced < expanded_source.find(needle).expect("shifted needle") as u32,
        "expected generated macro text before the unchanged trailing region"
    );
    assert_eq!(
        map_expanded_offset(mappings, inside_replaced, false),
        invocation_start
    );
    assert_eq!(
        map_expanded_offset(mappings, inside_replaced, true),
        invocation_end
    );
}

#[test]
fn wave9_class_members_construct_render_splice_and_evaluate_in_quotes() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  ClassConstructorDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassMethodDeclaration,
  ClassSetterDeclaration,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  Node,
  Parameter,
  ReturnStatement,
  StaticBlockDeclaration,
  TypeReference
} from "std/ast"

macro emitClass(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const count = ClassFieldDeclaration.create(
    Identifier.create("value"),
    TypeReference.create(Identifier.create("Int")),
    IntLiteral.create(40)
  )
  const delta = Parameter.create(
    IdentifierPattern.create(Identifier.create("delta")),
    TypeReference.create(Identifier.create("Int"))
  )
  const add = ClassMethodDeclaration.create(
    Identifier.create("add"),
    [delta],
    BlockStatement.create([ReturnStatement.create(Identifier.create("delta"))]),
    TypeReference.create(Identifier.create("Int"))
  )
  const bonus = ClassGetterDeclaration.create(
    Identifier.create("bonus"),
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(2))]),
    TypeReference.create(Identifier.create("Int"))
  )
  const next = Parameter.create(
    IdentifierPattern.create(Identifier.create("next")),
    TypeReference.create(Identifier.create("Int"))
  )
  const stored = ClassSetterDeclaration.create(
    Identifier.create("stored"),
    [next],
    BlockStatement.create([])
  )
  const base = Parameter.create(
    IdentifierPattern.create(Identifier.create("base")),
    TypeReference.create(Identifier.create("Int"))
  )
  const constructor = ClassConstructorDeclaration.create(
    [base],
    BlockStatement.create([])
  )
  const init = StaticBlockDeclaration.create(BlockStatement.create([]))
  return quote {
    class ${name}Box {
      ${count}
      ${constructor}
      ${add}
      ${bonus}
      ${stored}
      ${init}
    }

    function ${name}Value(): Int {
      const box = ${name}Box(0);
      return box.add(40) + box.bonus;
    }
  }
}

@emitClass
function seed(): Int { return 0 }

function main(): Int { return seedValue() }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains("value: Int = 40;"), "{source}");
    assert!(source.contains("constructor(base: Int) {}"), "{source}");
    assert!(
        source.contains("add(delta: Int): Int { return delta; }"),
        "{source}"
    );
    assert!(
        source.contains("get bonus(): Int { return 2; }"),
        "{source}"
    );
    assert!(source.contains("set stored(next: Int) {}"), "{source}");
    assert!(source.contains("static {}"), "{source}");
    expect_main_int(&expanded, 42);
}

#[test]
fn wave9_interface_members_construct_render_splice_and_compile_in_quotes() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  InterfaceCallSignature,
  InterfaceConstructSignature,
  InterfaceFieldDeclaration,
  InterfaceGetterDeclaration,
  InterfaceMethodDeclaration,
  InterfaceSetterDeclaration,
  Node,
  Parameter,
  ReturnStatement,
  TypeReference
} from "std/ast"

macro emitInterface(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? "main"
  const iface = name + "Adder"
  const field = InterfaceFieldDeclaration.create(
    Identifier.create("label"),
    TypeReference.create(Identifier.create("Int"))
  )
  const value = Parameter.create(
    IdentifierPattern.create(Identifier.create("value")),
    TypeReference.create(Identifier.create("Int"))
  )
  const method = InterfaceMethodDeclaration.create(
    Identifier.create("addOne"),
    [value],
    TypeReference.create(Identifier.create("Int")),
    BlockStatement.create([ReturnStatement.create(Identifier.create("value"))])
  )
  const getter = InterfaceGetterDeclaration.create(
    Identifier.create("bonus"),
    TypeReference.create(Identifier.create("Int")),
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(2))])
  )
  const next = Parameter.create(
    IdentifierPattern.create(Identifier.create("next")),
    TypeReference.create(Identifier.create("Int"))
  )
  const setter = InterfaceSetterDeclaration.create(
    Identifier.create("stored"),
    [next]
  )
  const call = InterfaceCallSignature.create(
    [value],
    TypeReference.create(Identifier.create("Int"))
  )
  const construct = InterfaceConstructSignature.create(
    [value],
    TypeReference.create(Identifier.create(iface))
  )
  return quote {
    interface ${iface} {
      ${field}
      ${method}
      ${getter}
      ${setter}
      ${call}
      ${construct}
    }

    interface ${name}Greeter {
      greeting(value: Int): Int { return value; }
    }

    class ${name}Person implements ${name}Greeter {}

    function ${name}Value(): Int {
      return ${name}Person().greeting(42);
    }
  }
}

@emitInterface
function seed(): Int { return 0 }

function main(): Int { return seedValue() }
"#,
    );

    let source = entry_source(&expanded);
    assert!(source.contains("label: Int;"), "{source}");
    assert!(
        source.contains("addOne(value: Int): Int { return value; }"),
        "{source}"
    );
    assert!(
        source.contains("get bonus(): Int { return 2; }"),
        "{source}"
    );
    assert!(source.contains("set stored(next: Int);"), "{source}");
    assert!(source.contains("(value: Int): Int;"), "{source}");
    assert!(source.contains("new (value: Int): seedAdder;"), "{source}");
    expect_main_int(&expanded, 42);
}

#[test]
fn wave10_declarations_and_import_export_nodes_render_and_evaluate_in_quotes() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  ClassDeclaration,
  ClassFieldDeclaration,
  ExportDeclaration,
  ExportDefaultDeclaration,
  ExportSpecifier,
  FunctionDeclaration,
  Identifier,
  ImportDeclaration,
  ImportSpecifier,
  IntLiteral,
  Node,
  ReturnStatement,
  TypeReference
} from "std/ast"

macro emitDeclarations(fn: FunctionDeclaration): Node {
  const generated = FunctionDeclaration.create(
    Identifier.create("GeneratedValue"),
    [],
    BlockStatement.create([ReturnStatement.create(IntLiteral.create(42))])
  ).setReturnType(TypeReference.create(Identifier.create("Int")))
  const box = ClassDeclaration.create(
    Identifier.create("GeneratedBox"),
    [ClassFieldDeclaration.create(
      Identifier.create("value"),
      TypeReference.create(Identifier.create("Int")),
      IntLiteral.create(1)
    )]
  )
  const imported = ImportDeclaration.create(
    "std/math",
    [ImportSpecifier.create(Identifier.create("clamp"))]
  )
  const namespaceImport = ImportDeclaration.create(
    "std/math",
    undefined,
    undefined,
    Identifier.create("generatedMath")
  )
  const exported = ExportDeclaration.create(
    [ExportSpecifier.create(Identifier.create("clamp"), Identifier.create("bounded"))],
    false,
    false,
    "std/math"
  )
  const defaultExport = ExportDefaultDeclaration.create(IntLiteral.create(7))
  return quote {
    ${imported}
    ${namespaceImport}
    ${exported}
    ${defaultExport}
    ${box}
    ${generated}
  }
}

@emitDeclarations
function placeholder(): Int { return 0 }

function main(): Int {
  return GeneratedValue() + generatedMath.clamp(1, 0, 1)
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(
        source.contains("import { clamp } from \"std/math\";"),
        "{source}"
    );
    assert!(
        source.contains("import * as generatedMath from \"std/math\";"),
        "{source}"
    );
    assert!(
        source.contains("export { clamp as bounded } from \"std/math\";"),
        "{source}"
    );
    assert!(source.contains("export default 7;"), "{source}");
    assert!(
        source.contains("class GeneratedBox { value: Int = 1; }"),
        "{source}"
    );
    assert!(
        source.contains("function GeneratedValue(): Int { return 42; }"),
        "{source}"
    );
    expect_main_int(&expanded, 43);
}

#[test]
fn semantic_subtype_views_are_exercised_by_macro_type_queries() {
    let expanded = expand(
        r#"
import {
  ClassDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  EnumDeclaration,
  FunctionDeclaration,
  InterfaceDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro inspectFunction(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const functionType = checker.typeOf(fn)?.toString() ?? "missing"
  const union = checker.typeOf(fn.parameters[0])?.toString() ?? "missing"
  const tuple = checker.typeOf(fn.parameters[1])?.toString() ?? "missing"
  const classType = checker.typeOf(fn.parameters[2])?.toString() ?? "missing"
  const interfaceType = checker.typeOf(fn.parameters[3])?.toString() ?? "missing"
  const enumType = checker.typeOf(fn.parameters[4])?.toString() ?? "missing"
  const parameterType = checker.typeOf(fn.parameters[5])?.toString() ?? "missing"
  useMacroContext().report(Diagnostic.create(
    `function=${functionType}|union=${union}|tuple=${tuple}|class=${classType}|interface=${interfaceType}|enum=${enumType}|parameter=${parameterType}`,
    DiagnosticSeverity.Info,
    "SEMANTIC_FUNCTION"
  ))
  return fn
}

macro inspectClass(declaration: ClassDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const classType = checker.typeOf(declaration)?.toString() ?? "missing"
  const memberType = checker.typeOf(declaration.members[0])?.toString() ?? "missing"
  useMacroContext().report(Diagnostic.create(
    `class=${classType}|member=${memberType}`,
    DiagnosticSeverity.Info,
    "SEMANTIC_CLASS"
  ))
  return declaration
}

macro inspectInterface(declaration: InterfaceDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(Diagnostic.create(
    `interface=${checker.typeOf(declaration)?.toString() ?? "missing"}`,
    DiagnosticSeverity.Info,
    "SEMANTIC_INTERFACE"
  ))
  return declaration
}

macro inspectEnum(declaration: EnumDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(Diagnostic.create(
    `enum=${checker.typeOf(declaration)?.toString() ?? "missing"}`,
    DiagnosticSeverity.Info,
    "SEMANTIC_ENUM"
  ))
  return declaration
}

@inspectClass
class Box { value: Int = 0 }

@inspectInterface
interface Shape { size: Int }

@inspectEnum
enum Mode { A, B }

@inspectFunction
function target<T extends Int>(
  unionValue: Int | String,
  tupleValue: [Int, Boolean],
  classValue: Box,
  interfaceValue: Shape,
  enumValue: Mode,
  typeParameter: T
): Int { return 0 }
"#,
    );

    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let message = |code: &str| {
        expanded
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code.as_deref() == Some(code))
            .unwrap_or_else(|| panic!("missing {code}: {:#?}", expanded.diagnostics))
            .message
            .as_str()
    };
    assert_eq!(message("SEMANTIC_CLASS"), "class=Box|member=Int");
    assert_eq!(message("SEMANTIC_INTERFACE"), "interface=Shape");
    assert_eq!(message("SEMANTIC_ENUM"), "enum=Mode");
    let function = message("SEMANTIC_FUNCTION");
    for expected in [
        "function=",
        "union=Int | String",
        "tuple=[Int, Boolean]",
        "class=Box",
        "interface=Shape",
        "enum=Mode",
        "parameter=T",
    ] {
        assert!(function.contains(expected), "{function}");
    }
}
