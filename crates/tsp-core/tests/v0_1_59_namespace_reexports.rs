use std::path::Path;
use tsp::check_project_sources;
use tsp::project::ProjectSource;

fn diagnostics(sources: &[(&str, &str)]) -> Vec<tsp::ProjectCheckDiagnostic> {
    check_project_sources(
        &sources
            .iter()
            .map(|(path, source)| ProjectSource::new(*path, *source))
            .collect::<Vec<_>>(),
    )
}

fn assert_ok(sources: &[(&str, &str)]) {
    let diagnostics = diagnostics(sources);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

fn codes(diagnostics: &[tsp::ProjectCheckDiagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .filter_map(|entry| entry.diagnostic.code.as_deref())
        .collect()
}

#[test]
fn namespace_named_source_reexports_alias_types_and_values() {
    assert_ok(&[
        (
            "model.tsp",
            r#"
export interface Shape {
  value: Number
}
export class Model implements Shape {
  value: Number = 1
}
export const count: Number = 1
"#,
        ),
        (
            "api.tsp",
            r#"
export namespace Api {
  export { Model as Item, count as total } from "./model"
  export type { Shape as Contract } from "./model"
}

const item: Api.Item = new Api.Item()
const value: Number = item.value
const shape: Api.Contract = item
const total: Number = Api.total
"#,
        ),
    ]);
}

#[test]
fn namespace_star_reexports_publish_values_and_types_but_not_default() {
    assert_ok(&[
        (
            "model.tsp",
            r#"
export interface Shape {
  value: Number
}
export class Box implements Shape {
  value: Number = 1
}
export const count: Number = 1
export default class Hidden {}
"#,
        ),
        (
            "api.tsp",
            r#"
export namespace Api {
  export * from "./model"
}

const box: Api.Box = new Api.Box()
const count: Number = Api.count
const shape: Api.Shape = box
"#,
        ),
    ]);

    let diagnostics = diagnostics(&[
        ("model.tsp", "export default class Hidden {}"),
        (
            "api.tsp",
            r#"
export namespace Api {
  export * from "./model"
}
const defaultExport = Api.default
"#,
        ),
    ]);
    assert!(
        diagnostics
            .iter()
            .any(|entry| entry.diagnostic.code.as_deref() == Some("namespace-member-missing")),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_type_only_source_reexports_do_not_publish_values() {
    let diagnostics = diagnostics(&[
        ("model.tsp", "export class Model { value: Number = 1 }"),
        (
            "api.tsp",
            r#"
export namespace Api {
  export type { Model as Shape } from "./model"
}
const shape: Api.Shape = new Api.Shape()
"#,
        ),
    ]);
    assert_eq!(
        codes(&diagnostics),
        ["namespace-member-missing"],
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_source_reexports_report_missing_exports() {
    let diagnostics = diagnostics(&[
        ("model.tsp", "export class Model {}"),
        (
            "api.tsp",
            r#"
export namespace Api {
  export { Missing as Item } from "./model"
}
"#,
        ),
    ]);
    assert!(
        diagnostics.iter().any(|entry| {
            entry.path == Path::new("api.tsp")
                && entry.diagnostic.code.as_deref() == Some("module-export-missing")
        }),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_reexports_reject_conflicts_and_ambiguous_stars() {
    let conflict = diagnostics(&[
        ("model.tsp", "export class Model {}"),
        (
            "api.tsp",
            r#"
export namespace Api {
  export const Item: Number = 1
  export { Model as Item } from "./model"
}
"#,
        ),
    ]);
    assert!(
        conflict.iter().any(|entry| entry
            .diagnostic
            .message
            .contains("namespace member `Api.Item`")
            && entry.diagnostic.message.contains("conflicts")),
        "{conflict:#?}"
    );

    let ambiguous = diagnostics(&[
        ("left.tsp", "export const value: Number = 1"),
        ("right.tsp", "export const value: Number = 2"),
        (
            "api.tsp",
            r#"
export namespace Api {
  export * from "./left"
  export * from "./right"
}
"#,
        ),
    ]);
    assert!(
        ambiguous
            .iter()
            .any(|entry| entry.diagnostic.code.as_deref() == Some("ambiguous-export")),
        "{ambiguous:#?}"
    );
}
