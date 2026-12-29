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

fn expanded_main(expanded: &ExpandedModel) -> &str {
    expanded
        .model
        .sources()
        .files()
        .iter()
        .find(|file| file.path() == "main.tsp")
        .expect("main source")
        .text()
}

fn assert_clean(expanded: &ExpandedModel) {
    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
}

#[test]
fn optional_class_method_marker_survives_child_edit() {
    let expanded = expand(
        r#"
import { ClassDeclaration, ClassMethodDeclaration, Identifier } from "std/ast"

macro rename(cls: ClassDeclaration): ClassDeclaration {
  const method = cls.members[0] as ClassMethodDeclaration
  method.setIdentifier(Identifier.create("renamed"))
  return cls
}

@rename
class C {
  optional?(): void { return }
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded_main(&expanded).contains("renamed?(): void"),
        "{}",
        expanded_main(&expanded)
    );
}

#[test]
fn trailing_closure_body_survives_child_edit() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  CallExpression,
  FunctionDeclaration,
  Identifier,
  ReturnStatement,
  useMacroContext
} from "std/ast"

interface Thunk { (): Int; }
function apply(value: Int, thunk: Thunk): Int { return value + thunk(); }

macro rename(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const stmt = body.statements[1] as ReturnStatement
  const call = stmt.getValue() as CallExpression
  useMacroContext()
  call.setCallee(Identifier.create("runApply"))
  return fn
}

@rename
function run(): Int {
  const x = 5
  return apply(10) { x + 1 }
}

function runApply(value: Int, thunk: Thunk): Int { return value + thunk(); }
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded_main(&expanded).contains("runApply(10) { x + 1 }"),
        "{}",
        expanded_main(&expanded)
    );
}

#[test]
fn source_backed_block_keeps_newline_separated_statements_valid() {
    let expanded = expand(
        r#"
import { BlockStatement, FunctionDeclaration, Identifier, ReturnStatement } from "std/ast"

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const stmt = body.statements[1] as ReturnStatement
  stmt.setValue(Identifier.create("value"))
  return fn
}

@rewrite
function run(value: Int): Int {
  const x = 1
  return x
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded_main(&expanded).contains("const x = 1\nreturn value;"),
        "{}",
        expanded_main(&expanded)
    );
}

#[test]
fn loop_declaration_binding_preserves_kind_and_type_after_child_edit() {
    let expanded = expand(
        r#"
import { BlockStatement, ForOfStatement, FunctionDeclaration, Identifier } from "std/ast"

macro retarget(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const loop = body.statements[1] as ForOfStatement
  loop.setExpression(Identifier.create("ys"))
  return fn
}

@retarget
function run(xs: Int[], ys: Int[]): Int {
  let total = 0
  for (let x: Int of xs) { total += x }
  return total
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded_main(&expanded).contains("for (let x: Int of ys)"),
        "{}",
        expanded_main(&expanded)
    );
}

#[test]
fn loop_expression_binding_materializes_identifier_pattern() {
    let expanded = expand(
        r#"
import {
  BlockStatement,
  Diagnostic,
  DiagnosticSeverity,
  ForOfStatement,
  FunctionDeclaration,
  IdentifierPattern,
  useMacroContext
} from "std/ast"

macro inspect(fn: FunctionDeclaration): void {
  const body = fn.getBody() as BlockStatement
  const loop = body.statements[1] as ForOfStatement
  const binding = loop.getBinding() as IdentifierPattern
  if (binding.getIdentifier().getName() !== "item") {
    useMacroContext().report(
      Diagnostic.create("unexpected loop binding", DiagnosticSeverity.Error, "W16_LOOP_BINDING")
    )
  }
}

@inspect
function run(xs: Int[]): Int {
  let item = 0
  for (item of xs) {}
  return item
}
"#,
    );

    assert_clean(&expanded);
    assert!(
        expanded
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("W16_LOOP_BINDING")),
        "{:#?}",
        expanded.all_diagnostics()
    );
}
