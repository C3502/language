use tsp::ast::{ModuleExportName, StatementKind};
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
fn import_macro_rewrites_all_named_import_fields() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote {
    import Default, { type Named as Local, plain } from "./virtual"
  }
}

@Redirect
import Original, { old as keep } from "./real"
"#,
        ),
        ProjectSource::new(
            "src/virtual.tsp",
            r#"
export default 1
export interface Named {}
export const plain = 1
"#,
        ),
        ProjectSource::new("src/real.tsp", "export const fromReal = 1"),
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
    let imported = module
        .ast
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Import(import) if import.source.value == "./virtual" => Some(import),
            _ => None,
        })
        .expect("expected the rewritten import");

    assert!(!imported.is_type_only);
    assert_eq!(
        imported
            .default_import
            .as_ref()
            .map(|identifier| identifier.name.as_str()),
        Some("Default")
    );
    assert_eq!(imported.named_imports.len(), 2);
    assert!(imported.named_imports[0].is_type_only);
    assert_eq!(
        match &imported.named_imports[0].imported {
            ModuleExportName::Identifier(identifier) => identifier.name.as_str(),
            ModuleExportName::String(literal) => literal.value.as_str(),
        },
        "Named"
    );
    assert_eq!(
        imported.named_imports[0]
            .local
            .as_ref()
            .map(|identifier| identifier.name.as_str()),
        Some("Local")
    );
    assert_eq!(
        match &imported.named_imports[1].imported {
            ModuleExportName::Identifier(identifier) => identifier.name.as_str(),
            ModuleExportName::String(literal) => literal.value.as_str(),
        },
        "plain"
    );
    assert_eq!(imported.source.value, "./virtual");
    assert!(module
        .static_dependencies
        .iter()
        .any(|dependency| dependency.specifier == "./virtual"));
    assert!(!module
        .static_dependencies
        .iter()
        .any(|dependency| dependency.specifier == "./real"));
}

#[test]
fn import_macro_rewrites_type_only_namespace_imports() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote {
    import type * as Types from "./virtual"
  }
}

@Redirect
import { old } from "./real"
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export interface Model {}"),
        ProjectSource::new("src/real.tsp", "export const old = 1"),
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
    let imported = module
        .ast
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Import(import) if import.source.value == "./virtual" => Some(import),
            _ => None,
        })
        .expect("expected the rewritten import");

    assert!(imported.is_type_only);
    assert!(imported.default_import.is_none());
    assert!(imported.named_imports.is_empty());
    assert_eq!(
        imported
            .namespace_import
            .as_ref()
            .map(|identifier| identifier.name.as_str()),
        Some("Types")
    );
    assert_eq!(imported.source.value, "./virtual");
}

#[test]
fn semantic_checks_use_the_rewritten_import_instead_of_the_original_source() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return quote {
    import { value } from "./virtual"
  }
}

@Redirect
import { value } from "./missing"

const result: Number = value
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Number = 1"),
    ]);

    assert!(
        diagnostics.is_empty(),
        "expected checks to use the rewritten import, got {diagnostics:#?}"
    );
}

#[test]
fn semantic_checks_validate_the_rewritten_binding_list() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return quote {
    import { missing } from "./virtual"
  }
}

@Redirect
import { value } from "./real"

const result = missing
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Number = 1"),
        ProjectSource::new("src/real.tsp", "export const value: Number = 1"),
    ]);

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.path == std::path::Path::new("src/main.tsp")
                && diagnostic.diagnostic.code.as_deref() == Some("module-export-missing")
                && diagnostic
                    .diagnostic
                    .message
                    .contains("does not export `missing`")
        }),
        "expected the rewritten binding to be checked, got {diagnostics:#?}"
    );
}

#[test]
fn local_import_macro_helpers_are_kept_in_the_execution_stub() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

function shouldRedirect(): Boolean {
  return true
}

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  if (shouldRedirect()) {
    return quote {
      import { value } from "./virtual"
    }
  }
  return target
}

@Redirect
import { value } from "./real"

const result: Number = value
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Number = 1"),
        ProjectSource::new("src/real.tsp", "export const value: Number = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().is_empty(),
        "expected local helper functions and constants to remain available, got {:?}",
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
        "expected the helper-produced import to enter the graph, got {:?}",
        module.static_dependencies
    );

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "expected the rewritten project to check, got {diagnostics:#?}"
    );
}

#[test]
fn import_macros_resolve_through_local_reexport_bridges() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Redirect } from "./bridge"

@Redirect
import { value } from "./real"

const result: Number = value
"#,
        ),
        ProjectSource::new(
            "src/bridge.tsp",
            r#"
import { Redirect } from "./macros"
export { Redirect }
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

export macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return quote {
    import { value } from "./virtual"
  }
}
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const value: Number = 1"),
        ProjectSource::new("src/real.tsp", "export const other: Number = 2"),
    ];

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "expected the local re-exported import macro to expand, got {diagnostics:#?}"
    );
}

#[test]
fn reported_import_macro_diagnostics_are_emitted_once() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Report } from "./macros"

@Report(@Diagnostic("reported once"))
import { value } from "./real"

const result: Number = value
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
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
        ProjectSource::new("src/real.tsp", "export const value: Number = 1"),
    ];

    let diagnostics = check_project_sources(&sources);
    let reported = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("macro-reported")
                && diagnostic.diagnostic.message == "reported once"
        })
        .count();
    assert_eq!(reported, 1, "unexpected diagnostics: {diagnostics:#?}");
}
