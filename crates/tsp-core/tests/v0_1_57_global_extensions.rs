use tsp::project::ProjectSource;
use tsp::{check_project_sources, ProjectCheckDiagnostic};

fn check(files: &[(&str, &str)]) -> Vec<ProjectCheckDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
}

fn has_code(diagnostics: &[ProjectCheckDiagnostic], code: &str) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some(code))
}

#[test]
fn global_extension_member_is_available_and_typed() {
    let diagnostics = check(&[(
        "src/main.tsp",
        r#"
declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}

const value: Number = 4
const even: Boolean = value.isEven()
"#,
    )]);

    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn global_extension_member_return_type_is_enforced() {
    let diagnostics = check(&[(
        "src/main.tsp",
        r#"
declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}

const value: Number = 4
const wrong: String = value.isEven()
"#,
    )]);

    assert!(
        has_code(&diagnostics, "initializer-type-mismatch"),
        "{diagnostics:#?}"
    );
}

#[test]
fn global_extension_member_is_available_before_its_source_declaration() {
    let diagnostics = check(&[(
        "src/main.tsp",
        r#"
const value: Number = 4
const wrong: String = value.isEven()

declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}
"#,
    )]);

    assert!(
        has_code(&diagnostics, "initializer-type-mismatch"),
        "{diagnostics:#?}"
    );
}

#[test]
fn type_only_static_dependency_contributes_global_extensions() {
    let diagnostics = check(&[
        (
            "src/types.tsp",
            r#"
export interface Contract {}

declare global {
  interface Number {
    label(): String {
      return "number"
    }
  }
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import type { Contract } from "./types"

const value: Number = 4
const wrong: Number = value.label()
"#,
        ),
    ]);

    assert!(
        has_code(&diagnostics, "initializer-type-mismatch"),
        "{diagnostics:#?}"
    );
}

#[test]
fn conflicting_global_extensions_still_report_project_diagnostic() {
    let diagnostics = check(&[
        (
            "src/left.tsp",
            r#"
declare global {
  interface Number {
    value: Number
  }
}
"#,
        ),
        (
            "src/right.tsp",
            r#"
import "./left"

declare global {
  interface Number {
    value: String
  }
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import "./right"

const value: Number = 1
"#,
        ),
    ]);

    assert!(
        has_code(&diagnostics, "global-extension-conflict"),
        "{diagnostics:#?}"
    );
}
