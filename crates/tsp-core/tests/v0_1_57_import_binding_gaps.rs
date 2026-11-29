use tsp::project::ProjectSource;
use tsp::{check, check_project_sources};

fn contains_message(diagnostics: &[tsp::CheckDiagnostic], expected: &str) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.diagnostic.message.contains(expected))
}

fn project_messages(files: &[(&str, &str)]) -> Vec<String> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

#[test]
fn namespace_imports_are_unique_bindings() {
    let std_diagnostics = check(
        r#"
import * as N from "std"
import * as N from "std/collections"
"#,
    )
    .diagnostics;
    assert!(
        contains_message(&std_diagnostics, "duplicate binding `N`"),
        "{std_diagnostics:#?}"
    );

    let linked_messages = project_messages(&[
        ("src/a.tsp", "export const a = 1"),
        ("src/b.tsp", "export const b = 2"),
        (
            "src/main.tsp",
            r#"
import * as N from "./a"
import * as N from "./b"
"#,
        ),
    ]);
    assert!(
        linked_messages
            .iter()
            .any(|message| message.contains("duplicate binding `N`")),
        "{linked_messages:#?}"
    );
}

#[test]
fn linked_function_imports_do_not_merge_with_local_functions() {
    let messages = project_messages(&[
        (
            "src/a.tsp",
            "export function f(value: Number): Number { return value }",
        ),
        (
            "src/main.tsp",
            r#"
import { f } from "./a"
function f(value: String): String { return value }
"#,
        ),
    ]);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("duplicate binding `f`")),
        "{messages:#?}"
    );
}

#[test]
fn linked_function_imports_remain_callable() {
    let sources = [
        ProjectSource::new(
            "src/a.tsp",
            "export function f(value: Number): Number { return value }",
        ),
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { f } from "./a"
const result = f(1)
const bad: String = f(1)
"#,
        ),
    ];
    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("initializer-type-mismatch")
        }),
        "{diagnostics:#?}"
    );
    assert!(
        !diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.diagnostic.code.as_deref(),
                Some("unknown-name" | "not-callable")
            )
        }),
        "{diagnostics:#?}"
    );
}
