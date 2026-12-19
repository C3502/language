use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::{check_project_sources, Architecture, CompilationTarget, EvaluationPhase, Platform};

fn target() -> CompilationTarget {
    CompilationTarget {
        platform: Platform::Linux,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    }
}

#[test]
fn import_macro_reports_once_after_project_rewrite() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Report } from "./report"

@Report(@Diagnostic("once"))
import { value } from "./value"

const result: Int = value
"#,
        ),
        ProjectSource::new(
            "src/report.tsp",
            r#"
import type { Diagnostic, ImportDeclaration } from "std/ast"
import { useMacroContext } from "std/ast"

export macro Report(
  target: ImportDeclaration,
  diagnostic: Diagnostic,
): ImportDeclaration {
  useMacroContext().report(diagnostic)
  return target
}
"#,
        ),
        ProjectSource::new("src/value.tsp", "export const value: Int = 1"),
    ]);

    let reported = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some("macro-reported"))
        .map(|diagnostic| diagnostic.diagnostic.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        reported,
        ["once"],
        "the import macro must run exactly once: {diagnostics:#?}"
    );
}

#[test]
fn import_macro_stops_after_deleting_the_import() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Drop, Report } from "./macros"

@Drop
@Report(@Diagnostic("must not run"))
import "./missing"
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
            r#"
import type { Diagnostic, ImportDeclaration } from "std/ast"
import { useMacroContext } from "std/ast"

export macro Drop(_target: ImportDeclaration): void {}

export macro Report(
  target: ImportDeclaration,
  diagnostic: Diagnostic,
): ImportDeclaration {
  useMacroContext().report(diagnostic)
  return target
}
"#,
        ),
    ]);

    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| { diagnostic.diagnostic.code.as_deref() != Some("macro-reported") }),
        "annotations after a deleting import macro must not run: {diagnostics:#?}"
    );
    assert!(
        diagnostics.is_empty(),
        "the deleted import must not be resolved: {diagnostics:#?}"
    );
}

#[test]
fn import_macro_resolves_through_local_reexport_bridge() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { PublicRedirect } from "./bridge"

@PublicRedirect
import { value } from "./real"

const result: Int = value
"#,
        ),
        ProjectSource::new(
            "src/bridge.tsp",
            r#"
import { Redirect } from "./impl"
export { Redirect as PublicRedirect }
"#,
        ),
        ProjectSource::new(
            "src/impl.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

export macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return quote {
    import { value } from "./virtual"
  }
}
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Int = 1"),
        ProjectSource::new("src/real.tsp", "export const value: String = \"real\""),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().is_empty(),
        "unexpected macro graph diagnostics: {:#?}",
        graph.diagnostics()
    );
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    assert!(
        module
            .static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./virtual"),
        "the local re-export bridge must expose the import macro: {:#?}",
        module.static_dependencies
    );
    assert!(
        !module
            .static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./real"),
        "the original import must be rewritten: {:#?}",
        module.static_dependencies
    );

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "the rewritten project must check cleanly: {diagnostics:#?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn import_macro_in_non_entry_module_uses_the_local_world() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { value } from "./feature"
const result: Int = value
"#,
        ),
        ProjectSource::new(
            "src/feature.tsp",
            r#"
import { Redirect } from "./impl"

const localMarker: Int = 1
const secondMarker: Int = 2

@Redirect(@Diagnostic("wrong invocation module"))
import { value } from "./real"

export { value }
"#,
        ),
        ProjectSource::new(
            "src/impl.tsp",
            r#"
import type { Diagnostic, ImportDeclaration } from "std/ast"
import { useMacroContext } from "std/ast"

export macro Redirect(
  target: ImportDeclaration,
  diagnostic: Diagnostic,
): ImportDeclaration {
  const source = useMacroContext().getSourceFile()
  if (source.statementCount != 4) {
    useMacroContext().report(diagnostic)
  }
  return target
}
"#,
        ),
        ProjectSource::new("src/real.tsp", "export const value: Int = 1"),
    ];

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "an import macro in a non-entry module must use world module zero: {diagnostics:#?}"
    );
}

#[test]
fn declaration_import_macro_signatures_never_delete_their_import() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Stop } from "./signatures"

@Stop
import { value } from "./real"

const result: Int = value
"#,
        ),
        ProjectSource::new(
            "src/signatures.d.tsp",
            r#"
import type { ImportDeclaration as ImportNode } from "std/ast"

export macro Stop(target: ImportNode): void
"#,
        ),
        ProjectSource::new("src/real.tsp", "export const value: Int = 1"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().iter().any(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("macro-implementation-missing")
                && diagnostic
                    .diagnostic
                    .message
                    .contains("macro `Stop` has no implementation")
        }),
        "expected a normal missing-implementation diagnostic, got {:#?}",
        graph.diagnostics()
    );
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    assert!(
        module
            .static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./real"),
        "the declaration-only import macro must not delete its target: {:#?}",
        module.static_dependencies
    );
    let diagnostics = check_project_sources(&sources);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0].path, std::path::Path::new("src/main.tsp"));
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("macro-implementation-missing")
    );
}

#[test]
fn import_macro_aliases_use_canonical_std_type_identities() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Redirect } from "./macros"

@Redirect(1, "ok")
import { value } from "./real"

const result: Int = value
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
            r#"
import type { ImportDeclaration as ImportNode } from "std/ast"
import type { Int as Numeric, String as Text } from "std"

export macro Redirect(
  target: ImportNode,
  count: Numeric,
  label: Text,
): ImportNode {
  return quote {
    import { value } from "./virtual"
  }
}
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Int = 1"),
        ProjectSource::new("src/real.tsp", "export const value: Int = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().is_empty(),
        "aliased std identities must be accepted: {:#?}",
        graph.diagnostics()
    );
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    assert!(
        module
            .static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./virtual"),
        "the aliased import target must run the import macro: {:#?}",
        module.static_dependencies
    );
    assert!(
        !module
            .static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./real"),
        "the original import must be rewritten: {:#?}",
        module.static_dependencies
    );
    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "the project must check using the rewritten import: {diagnostics:#?}"
    );
}
