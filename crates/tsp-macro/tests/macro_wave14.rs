use tsp_macro::{expand_file_with_target, expand_model, ExpandedModel};
use tsp_sema::{
    ArchitectureTarget, CompilationTarget, EvaluationPhase, MemoryFs, PlatformTarget, SemanticModel,
};

const HOST: CompilationTarget = CompilationTarget {
    platform: PlatformTarget::MacOS,
    architecture: ArchitectureTarget::X64,
    evaluation: EvaluationPhase::Runtime,
};

fn expand(source: &str) -> ExpandedModel {
    expand_file_with_target("main.tsp", source, HOST)
}

fn expand_with_dependency(source: &str, dependency: &str) -> ExpandedModel {
    let fs = MemoryFs::new()
        .with("/dep.tsp", dependency)
        .with("/main.tsp", source);
    let model = SemanticModel::analyze_project("/main.tsp", &fs);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    expand_model(&model)
}

fn assert_clean(expanded: &ExpandedModel) {
    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn parsed_function_children_are_materialized_as_typed_nodes() {
    let expanded = expand(
        r#"
import {
  Annotation,
  ArrayLiteral,
  ArrayPattern,
  BlockStatement,
  CallExpression,
  ClassDeclaration,
  ClassFieldDeclaration,
  ClassMethodDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  ExpressionStatement,
  FunctionDeclaration,
  Identifier,
  IdentifierPattern,
  IntLiteral,
  InterfaceDeclaration,
  InterfaceFieldDeclaration,
  InterfaceMethodDeclaration,
  Node,
  Parameter,
  ReturnStatement,
  TypeReference,
  VariableStatement,
  useMacroContext
} from "std/ast"

annotation Marker {
  constructor(value: Int)
}

macro inspect(fn: Node): Node {
  const context = useMacroContext()
  const functionNode = fn as FunctionDeclaration
  const checker = context.getTypeChecker()
  const invalid = (message: String) => context.report(
    Diagnostic.create(message, DiagnosticSeverity.Error, "W14_PARSED_CHILD")
  )

  const parameter = functionNode.parameters[0]
  const pattern = parameter.getPattern() as IdentifierPattern
  if (pattern.getIdentifier().getName() !== "value") invalid("parameter pattern")

  const parameterType = parameter.getType() as TypeReference
  if (((parameterType.getTarget() as Identifier).getName()) !== "Int") invalid("parameter type")
  if (checker.typeOf(parameterType)?.toString() !== "Int") invalid("type lookup")

  const defaultValue = parameter.getDefaultValue() as IntLiteral
  if (defaultValue.getValue() !== 1) invalid("default value")

  const secondParameter = functionNode.parameters[1]
  const restPattern = secondParameter.getPattern() as IdentifierPattern
  if (!secondParameter.isRest || restPattern.getIdentifier().getName() !== "rest") {
    invalid("rest parameter")
  }

  const typeParameter = functionNode.typeParameters[0]
  const constraint = typeParameter.getConstraint() as TypeReference
  if ((constraint.getTarget() as Identifier).getName() !== "Int") invalid("type constraint")

  const body = functionNode.getBody() as BlockStatement
  const binding = body.statements[0] as VariableStatement
  const arrayPattern = binding.getPattern() as ArrayPattern
  const bound = arrayPattern.elements[0] as IdentifierPattern
  if (bound.getIdentifier().getName() !== "first") invalid("binding pattern")
  const restBinding = arrayPattern.getRest() as IdentifierPattern
  if (restBinding.getIdentifier().getName() !== "others") invalid("rest binding")
  const initializer = binding.getInitializer() as ArrayLiteral
  const firstValue = initializer.elements[0] as IntLiteral
  if (firstValue.getValue() !== 2) invalid("array initializer")

  const callStatement = body.statements[1] as ExpressionStatement
  const call = callStatement.getExpression() as CallExpression
  if (call.getCallee().toString() !== "probe") invalid("call callee")
  if (call.arguments[0].toString() !== "value") invalid("call argument")

  const returned = body.statements[2] as ReturnStatement
  const result = returned.getValue() as IntLiteral
  if (result.getValue() !== 7) invalid("return value")

  return functionNode
}

@inspect
@Marker(9)
function target<T extends Int>(value: Int = 1, ...rest: Int[]): Int {
  const [first, ...others] = [2, 3]
  probe(value)
  return 7
}

function probe(value: Int): Int {
  return value
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_PARSED_CHILD")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn parsed_class_and_interface_members_are_materialized_as_typed_nodes() {
    let expanded = expand(
        r#"
import {
  ClassDeclaration,
  ClassFieldDeclaration,
  ClassMethodDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  Identifier,
  InterfaceDeclaration,
  InterfaceFieldDeclaration,
  InterfaceMethodDeclaration,
  IntLiteral,
  Node,
  Parameter,
  TypeReference,
  useMacroContext
} from "std/ast"

macro inspectInterface(decl: InterfaceDeclaration): void {
  const context = useMacroContext()
  const invalid = () => context.report(
    Diagnostic.create("interface member", DiagnosticSeverity.Error, "W14_INTERFACE_MEMBER")
  )
  const method = decl.members[0] as InterfaceMethodDeclaration
  const methodParameter = method.parameters[0] as Parameter
  if (((methodParameter.getType() as TypeReference).getTarget() as Identifier).getName() !== "Int") {
    invalid()
  }
  if (method.getReturnType()?.toString() !== "Boolean") invalid()
  const field = decl.members[1] as InterfaceFieldDeclaration
  if (((field.getType() as TypeReference).getTarget() as Identifier).getName() !== "String") invalid()
}

macro inspectClass(decl: ClassDeclaration): void {
  const context = useMacroContext()
  const invalid = () => context.report(
    Diagnostic.create("class member", DiagnosticSeverity.Error, "W14_CLASS_MEMBER")
  )
  const field = decl.members[0] as ClassFieldDeclaration
  if (((field.getType() as TypeReference).getTarget() as Identifier).getName() !== "Int") invalid()
  if ((field.getInitializer() as IntLiteral).getValue() !== 1) invalid()
  const method = decl.members[1] as ClassMethodDeclaration
  const methodParameter = method.parameters[0] as Parameter
  if (((methodParameter.getType() as TypeReference).getTarget() as Identifier).getName() !== "String") {
    invalid()
  }
  if (method.getReturnType()?.toString() !== "Int") invalid()
}

@inspectInterface
interface Shape {
  convert(value: Int): Boolean;
  readonly label: String;
}

@inspectClass
class Box {
  count: Int = 1;
  convert(value: String): Int { return 0 }
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded.diagnostics.iter().all(|diagnostic| {
            !matches!(
                diagnostic.code.as_deref(),
                Some("W14_INTERFACE_MEMBER" | "W14_CLASS_MEMBER")
            )
        }),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn source_file_statements_and_checked_ast_casts_use_declared_ancestry() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  Diagnostic,
  DiagnosticSeverity,
  ExpressionStatement,
  FunctionDeclaration,
  IntLiteral,
  Node,
  ReadonlyExpressionStatement,
  Statement,
  useMacroContext
} from "std/ast"

macro inspect(fn: Node): Node {
  const context = useMacroContext()
  const invalid = (message: String) => context.report(
    Diagnostic.create(message, DiagnosticSeverity.Error, "W14_CAST_SOURCE")
  )
  const file = context.getSourceFile()
  const selected = file.statements[file.statements.length - 1] as FunctionDeclaration
  if (selected.getIdentifier()?.getName() !== "target") invalid("source selection")

  const body = selected.getBody() as BlockStatement
  const statement: Statement = body.statements[0]
  const asNode: Node = statement
  const asStatement = asNode as Statement
  const expressionStatement = asStatement as ExpressionStatement
  const readonlyStatement: ReadonlyExpressionStatement = expressionStatement
  const writableAgain = readonlyStatement as ExpressionStatement
  const value = writableAgain.getExpression() as IntLiteral
  if (value.getValue() !== 12) invalid("cast value")

  return fn
}

@inspect
function target(): Int {
  12
  return 12
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_CAST_SOURCE")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn anonymous_default_class_target_exposes_its_contractual_identifier() {
    let expanded = expand(
        r#"
import {
  ClassDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  useMacroContext
} from "std/ast"

macro inspect(target: ClassDeclaration): void {
  const identifier = target.getIdentifier()
  if (identifier.getName() !== "") {
    useMacroContext().report(
      Diagnostic.create(
        "anonymous class identifier should be empty",
        DiagnosticSeverity.Error,
        "W14_ANONYMOUS_CLASS"
      )
    )
  }
}

@inspect
export default class {}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_ANONYMOUS_CLASS")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn generic_macro_target_bounds_apply_inside_the_body_and_at_the_call_site() {
    let expanded = expand(
        r#"
import {
  FunctionDeclaration,
  Node
} from "std/ast"

macro passthrough<T extends FunctionDeclaration>(fn: T): T {
  const asNode: Node = fn
  fn.getIdentifier()?.setName("expanded")
  return fn
}

@passthrough
function valid(): Int { return 1 }

@passthrough
class Invalid {}
"#,
    );
    assert!(
        expanded
            .model
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E3052")),
        "{:#?}",
        expanded.all_diagnostics()
    );
    assert!(
        expanded
            .model
            .sources()
            .files()
            .iter()
            .any(|source| source.text().contains("function expanded()")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn parsed_type_declaration_body_contains_typed_statements() {
    let expanded = expand(
        r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  Identifier,
  ReturnStatement,
  TypeDeclaration,
  TypeReference,
  TypeStatement,
  useMacroContext
} from "std/ast"

macro inspectType(target: TypeDeclaration): void {
  const context = useMacroContext()
  const invalid = (message: String) => context.report(
    Diagnostic.create(message, DiagnosticSeverity.Error, "W14_TYPE_BODY")
  )
  const body = target.getBody()
  if (body.statements.length !== 2) invalid("statement count")

  const alias = body.statements[0] as TypeStatement
  if (alias.getIdentifier().getName() !== "Alias") invalid("alias identifier")
  if (((alias.getType() as TypeReference).getTarget() as Identifier).getName() !== "T") {
    invalid("alias type")
  }

  const returned = body.statements[1] as ReturnStatement
  if (((returned.getValue() as TypeReference).getTarget() as Identifier).getName() !== "Alias") {
    invalid("return type")
  }
}

@inspectType
export type Calc<T> {
  type Alias = T;
  return Alias;
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_TYPE_BODY")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn simple_arrow_parameter_is_exposed_as_immutable() {
    let expanded = expand(
        r#"
import {
  ArrowFunctionExpression,
  BlockStatement,
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  IdentifierPattern,
  VariableStatement,
  useMacroContext
} from "std/ast"

macro inspect(fn: FunctionDeclaration): void {
  const body = fn.getBody() as BlockStatement
  const binding = body.statements[0] as VariableStatement
  const arrow = binding.getInitializer() as ArrowFunctionExpression
  const pattern = arrow.parameters[0].getPattern() as IdentifierPattern
  if (pattern.isMutable) {
    useMacroContext().report(
      Diagnostic.create(
        "simple arrow parameter should be immutable",
        DiagnosticSeverity.Error,
        "W15_ARROW_MUTABLE"
      )
    )
  }
}

@inspect
function target(): Int {
  const identity = value => value
  return identity(1)
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W15_ARROW_MUTABLE")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn ast_nodes_can_be_cast_to_declared_non_node_supertypes() {
    let expanded = expand(
        r#"
import { FunctionDeclaration, useMacroContext } from "std/ast"
import type { Cloneable } from "std/types"
import type { Comparable, Equatable } from "std/operator"

macro inspect(fn: FunctionDeclaration): void {
  const cloneable = fn as Cloneable
  const clone = cloneable.clone()
  const type = useMacroContext().getTypeChecker().typeOf(fn)
  if (type !== undefined) {
    const equatable = type as Equatable
    const comparable = type as Comparable
    equatable.equals(type)
    comparable.compareTo(type)
  }
}

@inspect
function target(): Int {
  return 1
}
"#,
    );

    assert_clean(&expanded);
}

#[test]
fn directly_annotated_members_only_expose_annotations_from_the_current_invocation() {
    let expanded = expand(
        r#"
import {
  ClassFieldDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  InterfaceFieldDeclaration,
  useMacroContext
} from "std/ast"

annotation Marker {}

macro inspectClassField(target: ClassFieldDeclaration, expected: Int): void {
  if (target.annotations.length !== expected) {
    useMacroContext().report(
      Diagnostic.create(
        `class field annotations: ${target.annotations.length}`,
        DiagnosticSeverity.Error,
        "W15_CLASS_MEMBER_ANNOTATIONS"
      )
    )
  }
}

macro inspectInterfaceField(target: InterfaceFieldDeclaration, expected: Int): void {
  if (target.annotations.length !== expected) {
    useMacroContext().report(
      Diagnostic.create(
        `interface field annotations: ${target.annotations.length}`,
        DiagnosticSeverity.Error,
        "W15_INTERFACE_MEMBER_ANNOTATIONS"
      )
    )
  }
}

class Box {
  @Marker
  @inspectClassField(0)
  value: Int = 0
  @inspectClassField(1)
  @Marker
  other: Int = 0
}

interface Shape {
  @Marker
  @inspectInterfaceField(0)
  value: Int
  @inspectInterfaceField(1)
  @Marker
  other: Int
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded.diagnostics.iter().all(|diagnostic| {
            !matches!(
                diagnostic.code.as_deref(),
                Some("W15_CLASS_MEMBER_ANNOTATIONS" | "W15_INTERFACE_MEMBER_ANNOTATIONS")
            )
        }),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn directly_annotated_statements_and_members_are_materialized() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  ClassFieldDeclaration,
  ClassMethodDeclaration,
  Diagnostic,
  DiagnosticSeverity,
  ExpressionStatement,
  ForStatement,
  Identifier,
  IfStatement,
  IntLiteral,
  InterfaceFieldDeclaration,
  InterfaceMethodDeclaration,
  Parameter,
  TypeReference,
  VariableStatement,
  useMacroContext
} from "std/ast"

macro bad(message: String): void {
  useMacroContext().report(
    Diagnostic.create(message, DiagnosticSeverity.Error, "W14_DIRECT_TARGET")
  )
}

macro inspectBlock(target: BlockStatement): void {
  const statement = target.statements[0] as VariableStatement
  if (statement.getInitializer()?.toString() !== "1") bad("block")
}

macro inspectExpr(target: ExpressionStatement): void {
  if (target.getExpression()?.toString() !== "probe()") bad("expression")
}

macro inspectIf(target: IfStatement): void {
  if (target.getCondition()?.toString() !== "true") bad("if")
}

macro inspectFor(target: ForStatement): void {
  if ((target.getInitializer() as VariableStatement).getInitializer()?.toString() !== "0") {
    bad("for initializer")
  }
  if (target.getCondition()?.toString() !== "i < 1") bad("for condition")
}

macro inspectField(target: ClassFieldDeclaration): void {
  if (((target.getType() as TypeReference).getTarget() as Identifier).getName() !== "Int") {
    bad("field type")
  }
  if ((target.getInitializer() as IntLiteral).getValue() !== 2) bad("field initializer")
}

macro inspectMethod(target: ClassMethodDeclaration): void {
  if (target.parameters.length !== 1) bad("method parameters")
}

macro inspectInterfaceField(target: InterfaceFieldDeclaration): void {
  if (((target.getType() as TypeReference).getTarget() as Identifier).getName() !== "String") {
    bad("interface field type")
  }
}

macro inspectInterfaceMethod(target: InterfaceMethodDeclaration): void {
  if ((target.parameters[0] as Parameter).toString() !== "value: Boolean") {
    bad("interface method parameter")
  }
}

@inspectBlock
{
  let value: Int = 1
}
@inspectExpr
probe()
@inspectIf
if (true) { probe() }
@inspectFor
for (let i: Int = 0; i < 1; i += 1) { probe() }

class Box {
  @inspectField
  count: Int = 2
  @inspectMethod
  run(value: Int): void {}
}

interface Shape {
  @inspectInterfaceField
  readonly name: String
  @inspectInterfaceMethod
  test(value: Boolean): void
}

function probe(): void {}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_DIRECT_TARGET")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn literal_spread_arity_is_checked_before_macro_execution() {
    let source = r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro needsTwo(fn: FunctionDeclaration, a: Int, b: Int): Node {
  useMacroContext().report(
    Diagnostic.create(`${a}:${b}`, DiagnosticSeverity.Warning, "W14_SPREAD_RAN")
  )
  return fn
}

@needsTwo(...[1])
function short(): Int { return 1 }

@needsTwo(...[1, 2, 3])
function long(): Int { return 2 }

@needsTwo(...[1, 2])
function valid(): Int { return 3 }
"#;
    let expanded = expand(source);
    let diagnostics = expanded.all_diagnostics();
    let arity_errors: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E3058"))
        .collect();
    assert_eq!(arity_errors.len(), 2, "{diagnostics:#?}");
    let executions: Vec<_> = expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("W14_SPREAD_RAN"))
        .collect();
    assert_eq!(executions.len(), 1, "{diagnostics:#?}");
    assert_eq!(executions[0].message, "1:2");
}

#[test]
fn string_spread_produces_one_macro_argument_per_character() {
    let expanded = expand(
        r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro record(fn: FunctionDeclaration, first: String, second: String): Node {
  useMacroContext().report(
    Diagnostic.create(`${first}${second}`, DiagnosticSeverity.Info, "W14_STRING_SPREAD")
  )
  return fn
}

@record(..."ab")
function target(): Int { return 0 }
"#,
    );
    assert_clean(&expanded);
    let diagnostics: Vec<_> = expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("W14_STRING_SPREAD"))
        .collect();
    let [diagnostic] = diagnostics.as_slice() else {
        panic!(
            "missing string spread diagnostic: {:#?}",
            expanded.all_diagnostics()
        );
    };
    assert_eq!(diagnostic.message, "ab");
}

#[test]
fn expansion_diagnostics_are_normalized_to_raw_source_across_passes() {
    let single = r#"
import { FunctionDeclaration, Node } from "std/ast"

macro wrong(fn: FunctionDeclaration): Int {
  return 41
}

@wrong
function target(): Int { return 1 }
"#;
    let single_expanded = expand(single);
    let failed = single_expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E5002"))
        .unwrap_or_else(|| panic!("{:#?}", single_expanded.all_diagnostics()));
    let span = failed.labels[0].span;
    assert_eq!(
        single_expanded.raw_sources().get(span.source).text(),
        single
    );
    assert_eq!(
        &single[span.start as usize..span.end as usize],
        "@wrong",
        "single-pass failure should point at the original annotation"
    );

    let nested = r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro inner(fn: FunctionDeclaration): Node {
  useMacroContext().report(
    Diagnostic.create("inner warning", DiagnosticSeverity.Warning, "W14_INNER")
  )
  return fn
}

macro outer(fn: FunctionDeclaration): Node {
  return quote {
    @inner
    function generated(): Int { return 1 }
  }
}

@outer
function seed(): Int { return 0 }
"#;
    let nested_expanded = expand(nested);
    let warning = nested_expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("W14_INNER"))
        .unwrap_or_else(|| panic!("{:#?}", nested_expanded.all_diagnostics()));
    let span = warning.labels[0].span;
    assert_eq!(
        nested_expanded.raw_sources().get(span.source).text(),
        nested
    );
    let highlighted = &nested[span.start as usize..span.end as usize];
    assert!(
        highlighted.starts_with("@outer") && highlighted.contains("function seed"),
        "second-pass warning did not retain its raw invocation origin: {highlighted:?}"
    );
}

#[test]
fn anonymous_default_class_members_validate_macro_targets_before_expansion() {
    let expanded = expand(
        r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Node,
  useMacroContext
} from "std/ast"

macro wrongKind(fn: FunctionDeclaration, marker: Int): Node {
  useMacroContext().report(
    Diagnostic.create(`${marker}`, DiagnosticSeverity.Warning, "W14_ANON_EXECUTED")
  )
  return fn
}

export default class {
  @wrongKind(7)
  field: Node
}
"#,
    );
    assert!(expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    assert!(
        expanded
            .all_diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E3058")),
        "{:#?}",
        expanded.all_diagnostics()
    );
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W14_ANON_EXECUTED")),
        "invalid macro invocation executed: {:#?}",
        expanded.diagnostics
    );
}

#[test]
fn callee_expression_types_and_resolved_declarations_cover_named_and_member_calls() {
    let source = r#"
import {
  BlockStatement,
  CallExpression,
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  Identifier,
  ReturnStatement,
  useMacroContext
} from "std/ast"
import { helper as local } from "./dep"

function direct(): Int { return 2 }
class Box {
  method(): Int { return 3 }
  static make(): Int { return 4 }
}

macro inspect(fn: FunctionDeclaration): void {
  const body = fn.getBody() as BlockStatement
  const returned = body.statements[0] as ReturnStatement
  const call = returned.getValue() as CallExpression
  const callee = call.getCallee()
  const checker = useMacroContext().getTypeChecker()
  const name = fn.getIdentifier()?.getName() ?? "missing"
  const ty = checker.typeOf(callee)?.toString() ?? "missing"
  let resolved = "not-applicable"
  if (name === "imported") {
    resolved = checker.resolveDeclaration(callee as Identifier)?.toString() ?? "missing"
  }
  useMacroContext().report(
    Diagnostic.create(`${name}|${ty}|${resolved}`, DiagnosticSeverity.Info, "W14_CALLEE")
  )
}

@inspect
function imported(): Int { return local() }
@inspect
function directCall(): Int { return direct() }
@inspect
function methodCall(): Int { return Box().method() }
@inspect
function staticCall(): Int { return Box.make() }
@inspect
function parenthesized(): Int { return (local)() }
"#;
    let expanded = expand_with_dependency(source, "export function helper(): Int { return 1 }");
    assert_clean(&expanded);
    let messages: Vec<_> = expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("W14_CALLEE"))
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    for expected in [
        "imported|() => Int|",
        "directCall|() => Int|",
        "methodCall|() => Int|",
        "staticCall|() => Int|",
        "parenthesized|() => Int|",
    ] {
        assert!(
            messages.iter().any(|message| message.starts_with(expected)),
            "missing `{expected}` in {messages:#?}"
        );
    }
    let imported = messages
        .iter()
        .find(|message| message.starts_with("imported|"))
        .unwrap();
    assert!(
        imported.contains("function helper") && !imported.ends_with("|missing"),
        "{imported:?}"
    );
}

#[test]
fn intermediate_qualified_type_names_resolve_to_their_namespace_declarations() {
    let expanded = expand(
        r#"
import {
  Diagnostic,
  DiagnosticSeverity,
  FunctionDeclaration,
  QualifiedName,
  TypeReference,
  useMacroContext
} from "std/ast"

namespace Outer {
  namespace Inner {
    export class Item {}
  }
}

macro inspect(fn: FunctionDeclaration): void {
  const reference = fn.getReturnType() as TypeReference
  const full = reference.getTarget() as QualifiedName
  const partial = full.getLeft() as QualifiedName
  const checker = useMacroContext().getTypeChecker()
  useMacroContext().report(
    Diagnostic.create(
      `${checker.resolveDeclaration(full)?.toString() ?? "missing"}@@${checker.resolveDeclaration(partial)?.toString() ?? "missing"}`,
      DiagnosticSeverity.Info,
      "W14_QUALIFIED"
    )
  )
}

@inspect
function target(): Outer.Inner.Item { return Outer.Inner.Item() }
"#,
    );
    assert_clean(&expanded);
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("W14_QUALIFIED"))
        .unwrap_or_else(|| panic!("{:#?}", expanded.all_diagnostics()));
    let (full, partial) = diagnostic
        .message
        .split_once("@@")
        .unwrap_or_else(|| panic!("unexpected message: {}", diagnostic.message));
    assert!(full.contains("class Item"), "{full:?}");
    assert!(partial.contains("namespace Inner"), "{partial:?}");
}
