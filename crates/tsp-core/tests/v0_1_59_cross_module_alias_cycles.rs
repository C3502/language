use std::path::Path;
use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase, ProjectCheckDiagnostic};

fn check(sources: &[ProjectSource]) -> Vec<ProjectCheckDiagnostic> {
    check_project_sources(sources)
}

fn cycle_diagnostics(diagnostics: &[ProjectCheckDiagnostic]) -> Vec<&ProjectCheckDiagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.phase == CheckPhase::Validate
                && diagnostic.diagnostic.code.as_deref() == Some("cyclic-type-alias")
        })
        .collect()
}

fn cycle_paths(diagnostics: &[ProjectCheckDiagnostic]) -> Vec<String> {
    let mut paths = cycle_diagnostics(diagnostics)
        .into_iter()
        .map(|diagnostic| diagnostic.path.display().to_string())
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn assert_no_diagnostics(diagnostics: &[ProjectCheckDiagnostic]) {
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics, got {diagnostics:#?}"
    );
}

#[test]
fn detects_a_two_file_type_only_alias_cycle() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import type { B } from "./b"
export type A = B
const one: A = 1
const text: A = "bad"
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import type { A } from "./a"
export type B = A
"#,
        ),
    ]);

    assert_eq!(
        cycle_paths(&diagnostics),
        vec!["src/a.tsp".to_owned(), "src/b.tsp".to_owned()],
        "{diagnostics:#?}"
    );
    assert!(
        cycle_diagnostics(&diagnostics)
            .iter()
            .all(|diagnostic| { diagnostic.diagnostic.message.contains("type alias cycle:") }),
        "{diagnostics:#?}"
    );
}

#[test]
fn detects_a_three_file_alias_cycle() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import type { B } from "./b"
export type A = B
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import type { C } from "./c"
export type B = C
"#,
        ),
        ProjectSource::new(
            "src/c.tsp",
            r#"
import type { A } from "./a"
export type C = A
"#,
        ),
    ]);

    assert_eq!(
        cycle_paths(&diagnostics),
        vec![
            "src/a.tsp".to_owned(),
            "src/b.tsp".to_owned(),
            "src/c.tsp".to_owned()
        ],
        "{diagnostics:#?}"
    );
}

#[test]
fn follows_type_only_reexports_back_to_the_declaration() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import type { B } from "./b"
export type A = B
"#,
        ),
        ProjectSource::new("src/b.tsp", "export type { A as B } from \"./a\"\n"),
    ]);

    assert_eq!(
        cycle_paths(&diagnostics),
        vec!["src/a.tsp".to_owned()],
        "{diagnostics:#?}"
    );
}

#[test]
fn leaves_non_cyclic_cross_module_aliases_usable() {
    let diagnostics = check(&[
        ProjectSource::new("src/a.tsp", "export type Identifier = Number\n"),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import type { Identifier } from "./a"
export type Alias = Identifier
const value: Alias = 1
"#,
        ),
    ]);

    assert_no_diagnostics(&diagnostics);
}

#[test]
fn follows_inline_type_only_imports_and_qualified_exports() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import { type Types as BTypes } from "./b"
export namespace Types {
  export type A = BTypes.B
}
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import { type Types as ATypes } from "./a"
export namespace Types {
  export type B = ATypes.A
}
"#,
        ),
    ]);

    assert_eq!(
        cycle_paths(&diagnostics),
        vec!["src/a.tsp".to_owned(), "src/b.tsp".to_owned()],
        "{diagnostics:#?}"
    );
}

#[test]
fn keeps_the_existing_same_file_cycle_diagnostic() {
    let diagnostics = check(&[ProjectSource::new(
        "src/main.tsp",
        r#"
export type A = B
export type B = A
"#,
    )]);

    assert_eq!(
        cycle_paths(&diagnostics),
        vec!["src/main.tsp".to_owned(), "src/main.tsp".to_owned()],
        "{diagnostics:#?}"
    );
}

#[test]
fn ignores_recursive_aliases_through_nominal_types_and_type_parameters() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/tree.tsp",
            r#"
import type { Array } from "std/collections"
export type Tree = Array<Tree>
type Name = String
type Identity<Name> = Name
export type Named = Identity<String>
"#,
        ),
        ProjectSource::new(
            "src/use-tree.tsp",
            r#"
import type { Tree } from "./tree"
const tree: Tree = []
"#,
        ),
    ]);

    assert_no_diagnostics(&diagnostics);
}

#[test]
fn leaves_value_only_imports_out_of_the_alias_graph() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import { value } from "./b"
export type A = Number
const number: A = value
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
export const value = 1
export type B = Number
"#,
        ),
    ]);

    assert_no_diagnostics(&diagnostics);
}

#[test]
fn reports_each_alias_in_a_cross_module_cycle_once() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/a.tsp",
            r#"
import type { B } from "./b"
export type A = B
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import type { A } from "./a"
export type B = A
"#,
        ),
    ]);

    let mut spans = cycle_diagnostics(&diagnostics)
        .into_iter()
        .map(|diagnostic| {
            (
                diagnostic.path.display().to_string(),
                diagnostic.diagnostic.span.start,
                diagnostic.diagnostic.span.end,
            )
        })
        .collect::<Vec<_>>();
    spans.sort();
    spans.dedup();
    assert_eq!(
        spans.len(),
        cycle_diagnostics(&diagnostics).len(),
        "duplicate cycle diagnostic: {diagnostics:#?}"
    );
}

#[test]
fn cycle_diagnostics_use_normalized_source_paths() {
    let diagnostics = check(&[
        ProjectSource::new(
            "src/./a.tsp",
            r#"
import type { B } from "./b"
export type A = B
"#,
        ),
        ProjectSource::new(
            "src/b.tsp",
            r#"
import type { A } from "./a"
export type B = A
"#,
        ),
    ]);

    assert!(
        cycle_diagnostics(&diagnostics)
            .iter()
            .all(|diagnostic| diagnostic.path == Path::new("src/a.tsp")
                || diagnostic.path == Path::new("src/b.tsp")),
        "{diagnostics:#?}"
    );
}
