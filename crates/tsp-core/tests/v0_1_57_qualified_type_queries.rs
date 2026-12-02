use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, ProjectCheckDiagnostic};

fn assert_resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {diagnostics:#?}"
    );
}

fn assert_project_ok(files: &[(&str, &str)]) {
    let diagnostics = project_diagnostics(files);
    assert!(
        diagnostics.is_empty(),
        "expected project to resolve:\n{files:#?}\ndiagnostics: {diagnostics:#?}"
    );
}

fn project_diagnostics(files: &[(&str, &str)]) -> Vec<ProjectCheckDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
}

#[test]
fn qualified_typeof_preserves_namespace_value_member_types() {
    assert_resolve_ok(
        r#"
namespace Members {
  export const count: Number = 1
  export function make(value: Number): String {
    return "ok"
  }
  export enum Kind {
    First = 0,
    Second,
  }
  export class Item {
    constructor(public name: String) {}
  }
  export namespace Nested {
    export const label: String = "nested"
    export class Node {
      constructor() {}
    }
  }
}

type Count = typeof Members.count
type Make = typeof Members.make
type Kind = typeof Members.Kind
type ItemConstructor = typeof Members.Item
type NestedLabel = typeof Members.Nested.label
type NodeConstructor = typeof Members.Nested.Node

const count: Count = 1
const make: Make = Members.make
const text: String = make(1)
const kind: Kind = Members.Kind
const ctor: ItemConstructor = Members.Item
const item: Members.Item = new ctor("item")
const label: NestedLabel = "nested"
const nodeCtor: NodeConstructor = Members.Nested.Node
const node: Members.Nested.Node = new nodeCtor()
"#,
    );
}

#[test]
fn qualified_typeof_does_not_widen_namespace_value_members_to_object() {
    let diagnostics = check(
        r#"
namespace Members {
  export const count: Number = 1
  export enum Kind {
    First = 0,
  }
  export class Item {}
}

const count: typeof Members.count = Members.Item
const kind: typeof Members.Kind = Members.Item
"#,
    )
    .diagnostics;
    let mismatches = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("initializer-type-mismatch")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        2,
        "both namespace member types must remain narrower than Object: {diagnostics:#?}"
    );
}

#[test]
fn qualified_typeof_missing_namespace_member_is_diagnosed() {
    let diagnostics = check(
        r#"
namespace Members {
  export namespace Nested {
    export const value: Number = 1
  }
}

type Missing = typeof Members.missing
type MissingNested = typeof Members.Nested.missing
"#,
    )
    .diagnostics;
    let missing = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("namespace-member-missing")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        missing.len(),
        2,
        "each missing namespace member must be diagnosed: {diagnostics:#?}"
    );
    assert!(
        missing
            .iter()
            .all(|diagnostic| diagnostic.diagnostic.message.contains("missing")),
        "the diagnostic must identify the missing member: {diagnostics:#?}"
    );
}

#[test]
fn import_star_typeof_preserves_linked_value_member_types_and_class_identity() {
    assert_project_ok(&[
        (
            "src/item.tsp",
            r#"
export const count: Number = 1
export function make(value: Number): String {
  return "ok"
}
export class Item {
  constructor(public name: String) {}
}
"#,
        ),
        (
            "src/models/index.tsp",
            r#"
export * from "../item"
"#,
        ),
        (
            "src/main.tsp",
            r#"
import * as Lib from "./item"
import * as Models from "./models"

type Count = typeof Lib.count
type Make = typeof Lib.make

const count: Count = 1
const make: Make = Lib.make
const text: String = make(1)
const ctor: typeof Lib.Item = Lib.Item
const item: Lib.Item = new ctor("item")

const throughReexport: typeof Lib.Item = Models.Item
const backThroughDirectPath: typeof Models.Item = Lib.Item
const reexportedItem: Models.Item = new throughReexport("reexported")
"#,
        ),
    ]);
}

#[test]
fn import_star_typeof_does_not_widen_module_values_to_object() {
    let diagnostics = project_diagnostics(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
export function make(value: Number): String {
  return "ok"
}
export class Item {}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import * as Lib from "./lib"

const count: typeof Lib.count = Lib.Item
const make: typeof Lib.make = Lib.Item
"#,
        ),
    ]);
    let mismatches = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("initializer-type-mismatch")
        })
        .count();
    assert_eq!(
        mismatches, 2,
        "module const and function queries must not widen to Object: {diagnostics:#?}"
    );
}

#[test]
fn import_star_typeof_missing_member_is_diagnosed() {
    let diagnostics = project_diagnostics(&[
        ("src/lib.tsp", "export const count: Number = 1"),
        (
            "src/main.tsp",
            r#"
import * as Lib from "./lib"
type Missing = typeof Lib.missing
"#,
        ),
    ]);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.diagnostic.code.as_deref(),
                Some("namespace-member-missing" | "module-export-missing")
            ) && diagnostic.diagnostic.message.contains("missing")
        }),
        "the missing module export must be diagnosed explicitly: {diagnostics:#?}"
    );
}
