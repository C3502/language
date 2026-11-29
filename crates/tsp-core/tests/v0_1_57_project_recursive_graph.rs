use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsp::project::ProjectSource;
use tsp::{
    check_project, check_project_sources, Architecture, CompilationTarget, EvaluationPhase,
    Platform,
};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "tsp recursive project {} {}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create temporary project");
        Self { root }
    }

    fn write(&self, relative: &str, source: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temporary project directory");
        }
        fs::write(path, source).expect("write temporary project file");
    }

    fn source(&self, relative: &str) -> ProjectSource {
        let path = self.root.join(relative);
        let source = fs::read_to_string(&path).expect("read temporary project file");
        ProjectSource::new(relative, source)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn check_project_loads_the_whole_relative_module_graph() {
    let project = TempProject::new();
    project.write(
        "src/main.tsp",
        r#"
import { read } from "./lib"
const value: Number = read()
"#,
    );
    project.write(
        "src/lib.tsp",
        r#"
import { nested } from "./nested/value"
export function read(): Number {
  return nested
}
"#,
    );
    project.write("src/nested/value.tsp", "export const nested: Number = 7");

    let checked = check_project(&project.root, "src/main.tsp");
    assert!(
        checked.is_empty(),
        "expected transitive modules to load, got {:#?}",
        checked.diagnostics
    );

    let sources = [
        project.source("src/main.tsp"),
        project.source("src/lib.tsp"),
        project.source("src/nested/value.tsp"),
    ];
    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "expected check_project_sources to share the same project semantics, got {diagnostics:#?}"
    );
}

#[test]
fn check_project_sources_resolves_nested_in_memory_macro_modules() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Redirect } from "./macros"

@Redirect
import { value } from "./missing"

const result: Number = value
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"
import { redirectImport } from "./helpers"

export macro Redirect(_target: ImportDeclaration): ImportDeclaration {
  return redirectImport()
}
"#,
        ),
        ProjectSource::new(
            "src/helpers.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

export function redirectImport(): ImportDeclaration {
  return quote {
    import { value } from "./real"
  }
}
"#,
        ),
        ProjectSource::new("src/real.tsp", "export const value: Number = 1"),
        ProjectSource::new(
            "src/missing.tsp",
            "export const value: String = \"missing\"",
        ),
    ];

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "expected in-memory macro modules to resolve through the project graph, got {diagnostics:#?}"
    );
}

#[test]
fn in_memory_macro_modules_disambiguate_equal_relative_specifiers_by_importer() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { RedirectLeft } from "./left/macros"
import { RedirectRight } from "./right/macros"

@RedirectLeft
import { leftValue } from "./left/missing"

@RedirectRight
import { rightValue } from "./right/missing"

const left: Number = leftValue
const right: Number = rightValue
"#,
        ),
        ProjectSource::new(
            "src/left/macros.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"
import { redirect } from "./helper"

export macro RedirectLeft(_target: ImportDeclaration): ImportDeclaration {
  return redirect()
}
"#,
        ),
        ProjectSource::new(
            "src/left/helper.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

export function redirect(): ImportDeclaration {
  return quote {
    import { leftValue } from "./left/real"
  }
}
"#,
        ),
        ProjectSource::new(
            "src/right/macros.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"
import { redirect } from "./helper"

export macro RedirectRight(_target: ImportDeclaration): ImportDeclaration {
  return redirect()
}
"#,
        ),
        ProjectSource::new(
            "src/right/helper.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"

export function redirect(): ImportDeclaration {
  return quote {
    import { rightValue } from "./right/real"
  }
}
"#,
        ),
        ProjectSource::new("src/left/real.tsp", "export const leftValue: Number = 1"),
        ProjectSource::new("src/right/real.tsp", "export const rightValue: Number = 2"),
        ProjectSource::new(
            "src/left/missing.tsp",
            "export const leftValue: String = \"left\"",
        ),
        ProjectSource::new(
            "src/right/missing.tsp",
            "export const rightValue: String = \"right\"",
        ),
    ];

    let target = CompilationTarget {
        platform: Platform::Linux,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    let graph = tsp::project::build_module_graph_with_target(&sources, target);
    assert!(
        graph.diagnostics().is_empty(),
        "expected contextual macro loading to build the graph, got {:?}",
        graph.diagnostics()
    );
    let main = graph.module("src/main.tsp").expect("main module");
    assert!(
        main.static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./left/real"),
        "left macro should use its local helper, got {:?}",
        main.static_dependencies
    );
    assert!(
        main.static_dependencies
            .iter()
            .any(|dependency| dependency.specifier == "./right/real"),
        "right macro should use its local helper, got {:?}",
        main.static_dependencies
    );

    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.is_empty(),
        "expected equal relative specifiers to resolve by importer, got {diagnostics:#?}"
    );
}
