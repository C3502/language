use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsp::ast::{SourceFile, StatementKind};
use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::{Architecture, CompilationTarget, EvaluationPhase, Platform};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "tsp import macro project {} {}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create temporary project");
        Self { root }
    }

    fn write(&self, relative: &str, source: &str) {
        fs::write(self.root.join(relative), source).expect("write temporary project file");
    }

    fn source(&self, relative: &str) -> ProjectSource {
        let path = self.root.join(relative);
        let source = fs::read_to_string(&path).expect("read temporary project file");
        ProjectSource::new(path, source)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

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

fn variable_spans(file: &SourceFile) -> Vec<(String, usize, usize)> {
    file.statements
        .iter()
        .filter_map(|statement| {
            let StatementKind::Variable(variable) = &statement.kind else {
                return None;
            };
            variable
                .declarations
                .first()
                .and_then(|declaration| declaration.pattern.as_identifier())
                .map(|identifier| {
                    (
                        identifier.name.clone(),
                        statement.span.start,
                        statement.span.end,
                    )
                })
        })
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
import { AnnotationTarget, Target } from "std"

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

#[test]
fn import_macro_rewrite_keeps_surrounding_module_ast() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote { import "./virtual" }
}

const before = 1
// keep me
@Redirect
import "./real"
const after = 2
"#,
        ),
        ProjectSource::new("src/virtual.tsp", "export const fromVirtual = 1"),
        ProjectSource::new("src/real.tsp", "export const fromReal = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    let variables = module
        .ast
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Variable(variable) => variable
                .declarations
                .first()
                .and_then(|declaration| declaration.pattern.as_identifier())
                .map(|identifier| identifier.name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(variables, ["before", "after"]);
}

#[test]
fn import_macro_longer_rewrite_preserves_unrelated_ast_spans() {
    let source = r#"
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote { import "./virtual-module-with-a-long-name" }
}

const before = 1
@Redirect
import "./real"
const after = 2
"#;
    let original = tsp::parse_syntax(source).expect("original source should parse");
    let expected_spans = variable_spans(&original);
    let sources = [
        ProjectSource::new("src/main.tsp", source),
        ProjectSource::new(
            "src/virtual-module-with-a-long-name.tsp",
            "export const fromVirtual = 1",
        ),
        ProjectSource::new("src/real.tsp", "export const fromReal = 2"),
    ];

    let graph = build_module_graph_with_target(&sources, target());
    let module = graph
        .module("src/main.tsp")
        .expect("expected the entry module");
    assert_eq!(
        dependency_specifiers(&module.static_dependencies),
        ["std/ast", "./virtual-module-with-a-long-name"]
    );
    assert_eq!(variable_spans(&module.ast), expected_spans);
}

#[test]
fn macro_import_cycles_surface_in_project_diagnostics() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { FromA } from "./a"

@FromA
class Original {}
"#,
    );
    project.write(
        "a.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { fromB } from "./b"

export macro FromA(target: ClassDeclaration): ClassDeclaration {
  fromB("expand")
  return target
}
"#,
    );
    project.write(
        "b.tsp",
        r#"
import { FromA } from "./a"

@FromA
class RequiresExpansion {}

export function fromB(value: String): String {
  return value
}
"#,
    );

    let sources = [
        project.source("main.tsp"),
        project.source("a.tsp"),
        project.source("b.tsp"),
    ];
    let graph = build_module_graph_with_target(&sources, target());
    assert!(
        graph.diagnostics().iter().any(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("macro-import-cycle")
        }),
        "{:?}",
        graph
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
    );
}
