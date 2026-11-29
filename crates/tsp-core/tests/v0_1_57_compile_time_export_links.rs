use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase};

const IMPORTS: &str = r#"
import { Evaluation } from "std/ast"
import { EvaluationTarget } from "std"
"#;

#[test]
fn missing_export_filter_only_matches_the_imported_module() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "a.tsp",
            format!(
                r#"
{IMPORTS}

@Evaluation(EvaluationTarget.CompileTime)
export function value(): Number {{ return 1 }}
"#
            ),
        ),
        ProjectSource::new("c.tsp", "export const other = 1"),
        ProjectSource::new("main.tsp", "import { value } from \"./c\""),
    ]);

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.path == std::path::Path::new("main.tsp")
                && diagnostic.diagnostic.code.as_deref() == Some("module-export-missing")
                && diagnostic
                    .diagnostic
                    .message
                    .contains("does not export `value`")
        }),
        "expected the unrelated compile-time export not to hide this error, got {diagnostics:#?}"
    );
}

#[test]
fn namespace_aliased_compile_time_reexport_is_callable() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "lib.tsp",
            format!(
                r#"
{IMPORTS}

@Evaluation(EvaluationTarget.CompileTime)
export function value(): Number {{ return 7 }}
export {{ value as renamed }}
"#
            ),
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import * as Lib from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(Lib.renamed())
class Subject {}
"#,
        ),
    ]);

    assert!(
        diagnostics.iter().all(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() != Some("compile-time-evaluation")
                && !(diagnostic.phase == CheckPhase::Resolve
                    && diagnostic.diagnostic.message.contains("does not export"))
        }),
        "expected the aliased compile-time export to link, got {diagnostics:#?}"
    );
}
