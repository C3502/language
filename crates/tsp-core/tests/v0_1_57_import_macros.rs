use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::{Architecture, CompilationTarget, EvaluationPhase, Platform};

fn target() -> CompilationTarget {
    CompilationTarget {
        platform: Platform::Linux,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    }
}

fn dependency_specifiers(dependencies: &[tsp::project::ModuleDependency]) -> Vec<&str> {
    dependencies
        .iter()
        .map(|dependency| dependency.specifier.as_str())
        .collect()
}

#[test]
fn import_macro_rewrites_the_source_before_dependency_resolution() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote { import "./virtual" }
}

@Redirect
import "./real"
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const fromVirtual = 1"),
        ProjectSource::new("src/real.tsp", "export const fromReal = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    let dependencies = dependency_specifiers(&module.static_dependencies);
    assert!(
        dependencies.contains(&"./virtual"),
        "expected the rewritten import to enter the graph, got {dependencies:?}"
    );
    assert!(
        !dependencies.contains(&"./real"),
        "expected the original import to leave the graph, got {dependencies:?}"
    );
}

#[test]
fn import_macro_can_delete_a_conditional_import() {
    let sources = [ProjectSource::new(
        "src/main.tsp",
        r#"
import type { ImportDeclaration } from "std/ast"

macro Skip(target: ImportDeclaration): void {}

@Skip
import "./absent"
"#,
    )];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        graph.diagnostics()
    );
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    assert_eq!(
        module
            .static_dependencies
            .iter()
            .map(|dependency| dependency.specifier.as_str())
            .collect::<Vec<_>>(),
        ["std/ast"]
    );
}

#[test]
fn ordinary_annotations_still_cannot_modify_imports() {
    let sources = [
        ProjectSource::new(
            "annotation.tsp",
            r#"
import { AnnotationTarget } from "std"

@Target(AnnotationTarget.ImportDeclaration)
export annotation NotAMacro {
  constructor() {}
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { NotAMacro } from "./annotation"

@NotAMacro
import "./missing"
"#,
        ),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    assert!(graph.diagnostics().iter().any(|diagnostic| diagnostic
        .diagnostic
        .message
        .contains("ordinary annotation `@NotAMacro` cannot modify an import")));
}
