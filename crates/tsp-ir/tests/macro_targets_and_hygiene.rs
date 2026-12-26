//! Focused macro-expansion tests for import/export/interface targets,
//! multi-node pending-macro diagnostics, hygienic identifiers, and dynamic
//! diagnostic codes.

use tsp_diagnostics::Severity;
use tsp_ir::{
    eval_named, expand_file_with_target, lower_program, EvalCapabilities, ExpandedModel,
    RuntimeValue,
};
use tsp_sema::{ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget};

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

// ----------------------------------------------------------------------
// Macro targets: interface members, imports, and exports
// ----------------------------------------------------------------------

#[test]
fn macro_on_interface_member_replaces_the_member() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro addDimension(member: Node): Node {
  return quote { extra(): Int; }
}

interface Shape {
  @addDimension
  placeholder(): Int;
  width(): Int;
}

class Box implements Shape {
  width(): Int { return 2 }
  extra(): Int { return 40 }
}

function main(): Int {
  const box: Shape = new Box();
  return box.width() + box.extra();
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@addDimension"), "{source}");
    assert!(!source.contains("placeholder"), "{source}");
    assert!(source.contains("extra(): Int;"), "{source}");
    expect_main_int(&expanded, 42);
}

#[test]
fn macro_on_interface_member_body_visits_nested_statements() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro replaceBody(statement: Node): Node {
  const prefix = ""
  return quote { ${prefix}return 7; }
}

interface Value {
  get(): Int {
    @replaceBody
    const placeholder = 0;
    // the rewritten statement above keeps the remaining body intact
  }
}

function main(): Int {
  return 7;
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@replaceBody"), "{source}");
    assert!(source.contains("return 7;"), "{source}");
    expect_main_int(&expanded, 7);
}

#[test]
fn macro_on_interface_declaration_sees_member_metadata() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro addFromMembers(decl: Node): Node {
  const first = decl.members[0]
  const second = decl.members[1]
  return quote {
    interface ${decl.name} {
      ${first.text}
      ${second.text}
      extra(): Int;
    }
  }
}

@addFromMembers
interface Shape {
  width(): Int;
  height(): Int;
}

class Box implements Shape {
  width(): Int { return 2 }
  height(): Int { return 3 }
  extra(): Int { return 5 }
}

function main(): Int {
  const box: Shape = new Box();
  return box.width() + box.height() + box.extra();
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@addFromMembers"), "{source}");
    assert!(source.contains("width(): Int;"), "{source}");
    assert!(source.contains("height(): Int;"), "{source}");
    assert!(source.contains("extra(): Int;"), "{source}");
    expect_main_int(&expanded, 10);
}

#[test]
fn macro_on_import_replaces_the_import() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro replaceImport(node: Node): Node {
  return quote { export function importedValue(): Int { return 9 } }
}

@replaceImport
import { missing } from "./does-not-exist.tsp"

function main(): Int {
  return importedValue();
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@replaceImport"), "{source}");
    assert!(!source.contains("does-not-exist"), "{source}");
    assert!(source.contains("function importedValue"), "{source}");
    expect_main_int(&expanded, 9);
}

#[test]
fn macro_on_export_replaces_the_export_declaration() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro replaceExport(node: Node): Node {
  return quote { export function exportedValue(): Int { return 4 } }
}

@replaceExport
export { placeholder };

function main(): Int {
  return exportedValue();
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@replaceExport"), "{source}");
    assert!(!source.contains("placeholder"), "{source}");
    assert!(source.contains("export function exportedValue"), "{source}");
    expect_main_int(&expanded, 4);
}

#[test]
fn macro_on_export_default_replaces_the_expression() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro replaceDefault(node: Node): Node {
  return quote { export default 13; }
}

@replaceDefault
export default 1;

function main(): Int {
  return 13;
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@replaceDefault"), "{source}");
    assert!(source.contains("export default 13;"), "{source}");
    expect_main_int(&expanded, 13);
}

// ----------------------------------------------------------------------
// Pending-macro rule and diagnostic preservation
// ----------------------------------------------------------------------

#[test]
fn multi_node_array_with_pending_macro_reports_compile_error() {
    let expanded = expand(
        r#"
import { Node } from "std/ast"

macro split(fn: Node): Node[] {
  return [
    quote { function firstHalf(): Int { return 1 } },
    quote { function secondHalf(): Int { return 2 } }
  ]
}

macro noop(fn: Node): void {}

@split
@noop
function base(): Int { return 0 }

function main(): Int {
  return base();
}
"#,
    );

    assert!(expanded.has_errors());
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E5005"))
        .unwrap_or_else(|| panic!("missing E5005: {:?}", expanded.diagnostics));
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(
        diagnostic.message.contains("multiple nodes"),
        "{diagnostic:?}"
    );
    assert!(
        diagnostic
            .message
            .contains("another macro remains on the same target"),
        "{diagnostic:?}"
    );
}

#[test]
fn macro_diagnostic_from_earlier_pass_survives_later_fixed_point_iterations() {
    let expanded = expand(
        r#"
import { Diagnostic, DiagnosticSeverity, Node, useMacroContext } from "std/ast"

macro warnThenRewrite(fn: Node): Node {
  const code = "W" + fn.name.text
  useMacroContext().report(
    Diagnostic.create("dynamic macro warning", DiagnosticSeverity.Warning, code, fn)
  )
  return quote { function fromFirst(): Int { return 1 } }
}

macro second(fn: Node): Node {
  return quote { export function fromSecond(): Int { return 2 } }
}

@warnThenRewrite
@second
function base(): Int { return 0 }

function main(): Int {
  return fromSecond();
}
"#,
    );

    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:?}",
        expanded.all_diagnostics()
    );
    let warning = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message == "dynamic macro warning")
        .unwrap_or_else(|| panic!("missing macro warning: {:?}", expanded.diagnostics));
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.code.as_deref(), Some("Wbase"));
    expect_main_int(&expanded, 2);
}

// ----------------------------------------------------------------------
// Hygienic identifiers
// ----------------------------------------------------------------------

#[test]
fn unique_identifier_creation_suffixes_deterministically() {
    let expanded = expand(
        r#"
import { Identifier, Node } from "std/ast"

macro withLocals(fn: Node): Node {
  const first = Identifier.create("slot", true)
  const second = Identifier.create("slot", true)
  return quote {
    function ${fn.name}(): Int {
      const ${first} = 1
      const ${second} = 2
      return ${first} + ${second}
    }
  }
}

@withLocals
function base(): Int { return 0 }

function main(): Int {
  return base();
}
"#,
    );

    let source = entry_source(&expanded);
    assert!(!source.contains("@withLocals"), "{source}");
    assert!(source.contains("slot__hyg"), "{source}");
    expect_main_int(&expanded, 3);
}
