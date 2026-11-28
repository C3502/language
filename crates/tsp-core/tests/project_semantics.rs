use std::path::PathBuf;
use tsp::project::{check_modules, ProjectSource};

#[test]
fn reports_missing_namespace_reexport_source_once() {
    let diagnostics = check_modules(&[ProjectSource::new(
        "src/main.tsp",
        r#"export * as Models from "./missing""#,
    )]);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.path, PathBuf::from("src/main.tsp"));
    assert_eq!(
        diagnostic.diagnostic.code.as_deref(),
        Some("module-not-found")
    );
    assert!(
        diagnostic
            .diagnostic
            .message
            .contains("cannot resolve module `./missing`"),
        "{diagnostic:?}"
    );
}

#[test]
fn accepts_namespace_reexport_with_existing_source() {
    let diagnostics = check_modules(&[
        ProjectSource::new("src/main.tsp", r#"export * as Models from "./models""#),
        ProjectSource::new("src/consumer.tsp", r#"import { Models } from "./main""#),
        ProjectSource::new("src/models.tsp", "export interface Model {}"),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

fn diagnostic_codes(sources: &[ProjectSource]) -> Vec<(PathBuf, String)> {
    check_modules(sources)
        .into_iter()
        .map(|diagnostic| {
            (
                diagnostic.path,
                diagnostic
                    .diagnostic
                    .code
                    .unwrap_or_else(|| "<none>".to_owned()),
            )
        })
        .collect()
}

#[test]
fn type_only_namespace_reexport_is_not_a_value_export() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Types } from "./barrel"
import type { Types as TypeTypes } from "./barrel"
"#,
        ),
        ProjectSource::new(
            "src/barrel.tsp",
            r#"export type * as Types from "./models""#,
        ),
        ProjectSource::new("src/models.tsp", "export interface Model {}"),
    ]);

    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "module-export-kind")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn star_export_ambiguity_uses_the_original_export_identity() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new("src/main.tsp", r#"import { shared } from "./barrel""#),
        ProjectSource::new(
            "src/barrel.tsp",
            r#"
export * from "./left"
export * from "./right"
"#,
        ),
        ProjectSource::new("src/left.tsp", r#"export * from "./base""#),
        ProjectSource::new("src/right.tsp", r#"export * from "./base""#),
        ProjectSource::new("src/base.tsp", "export const shared = 1"),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn star_export_ambiguity_distinguishes_different_original_bindings() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new("src/main.tsp", r#"import { shared } from "./barrel""#),
        ProjectSource::new(
            "src/barrel.tsp",
            r#"
export * from "./left"
export * from "./right"
"#,
        ),
        ProjectSource::new("src/left.tsp", "export const shared = 1"),
        ProjectSource::new("src/right.tsp", "export const shared = 2"),
    ]);

    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "ambiguous-export")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn star_export_value_and_type_namespaces_are_queried_separately() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { mixed } from "./barrel"
import type { mixed as MixedType } from "./barrel"
"#,
        ),
        ProjectSource::new(
            "src/barrel.tsp",
            r#"
export * from "./values"
export * from "./types"
"#,
        ),
        ProjectSource::new("src/values.tsp", "export const mixed = 1"),
        ProjectSource::new("src/types.tsp", "export interface mixed {}"),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn direct_value_and_type_exports_with_the_same_name_remain_distinct() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Same } from "./types"
import type { Same as SameType } from "./types"
"#,
        ),
        ProjectSource::new(
            "src/types.tsp",
            r#"
export type Same = Number
export const Same = 1
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn namespace_import_members_use_the_project_export_table() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import * as Models from "./models"

const validValue = Models.value
type ValidType = Models.Model
const missingValue = Models.missing
type WrongType = Models.value
"#,
        ),
        ProjectSource::new(
            "src/models.tsp",
            r#"
export const value = 1
export interface Model {}
"#,
        ),
    ]);

    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "module-export-missing")
            .count(),
        1,
        "{diagnostics:?}"
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "module-export-kind")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn namespace_import_members_are_read_only() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import * as Models from "./models"
Models.value = 2
"#,
        ),
        ProjectSource::new("src/models.tsp", "export let value = 1"),
    ]);

    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "readonly-assignment")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn type_only_namespace_import_cannot_be_used_as_a_value() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import type * as Models from "./models"
const value = Models.value
"#,
        ),
        ProjectSource::new("src/models.tsp", "export const value = 1"),
    ]);

    assert_eq!(
        diagnostics
            .iter()
            .filter(|(_, code)| code == "module-export-kind")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn namespace_reexports_can_be_traversed_in_type_positions() {
    let diagnostics = diagnostic_codes(&[
        ProjectSource::new(
            "src/main.tsp",
            r#"
import * as Modules from "./barrel"
type Model = Modules.Models.Model
"#,
        ),
        ProjectSource::new("src/barrel.tsp", r#"export * as Models from "./models""#),
        ProjectSource::new("src/models.tsp", "export interface Model {}"),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
