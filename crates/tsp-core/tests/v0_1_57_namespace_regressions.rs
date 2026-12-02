use tsp::project::ProjectSource;
use tsp::{check, check_project_sources};

fn messages(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

fn assert_ok(source: &str) {
    let diagnostics = messages(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn namespace_types_only_merge_when_their_kinds_allow_it() {
    for source in [
        r#"
namespace N { export type X = Number }
namespace N { export type X = String }
"#,
        r#"
namespace N { export type X = Number }
namespace N { export class X {} }
"#,
    ] {
        let messages = messages(source);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("duplicate type declaration `X`")),
            "{source}\n{messages:#?}"
        );
    }

    assert_ok(
        r#"
namespace N { export interface X { value: Number } }
namespace N { export interface X { name: String } }
namespace N { export class X { value: Number = 1; name: String = "" } }
const value: N.X = new N.X()
const number: Number = value.value
const name: String = value.name
"#,
    );
}

#[test]
fn current_namespaces_can_resolve_nested_relative_paths() {
    assert_ok(
        r#"
namespace Outer {
  export namespace Nested { export const value = 1 }
  export function read(): Number { return Nested.value }
}
"#,
    );

    assert_ok(
        r#"
function read(): Number {
  namespace Local { export const value = 1 }
  return Local.value
}
"#,
    );
}

#[test]
fn merged_namespaces_share_only_exported_members() {
    assert_ok(
        r#"
namespace Models {
  export class User {}
  export type Version = Number
  export const version: Version = 1
  class Hidden {}
  function label(): Number { return 1 }
  export const first: Number = Models.label()
  export const local = new Hidden()
}

namespace Models {
  class Hidden {}
  function label(): String { return "second" }
  export const second: String = Models.label()
  export const status = new Hidden()
  export function readVersion(): Version { return version }
}

const user = new Models.User()
const version: Number = Models.readVersion()
"#,
    );

    for source in [
        r#"
namespace Models { class Hidden {} }
namespace Models {}
new Models.Hidden()
"#,
        r#"
namespace Models { class Hidden {} }
namespace Models {}
type Hidden = Models.Hidden
"#,
        r#"
namespace Models { const hidden = 1 }
namespace Models { const leak = Models["hidden"] }
"#,
        r#"
namespace Models { const hidden = 1 }
namespace Models { type Leak = typeof Models.hidden }
"#,
        r#"
namespace Models {
  export namespace Admin {
    class Role {}
  }
}

function inspect() {
  const role = new Models.Admin.Role()
}
"#,
    ] {
        let messages = messages(source);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("is not exported")),
            "{source}\n{messages:#?}"
        );
    }

    let diagnostics = messages(
        r#"
namespace Models { const hidden = 1 }
namespace Models { const leak = hidden }
"#,
    );
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("cannot find name `hidden`")),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_private_members_are_visible_inside_their_original_block() {
    assert_ok(
        r#"
namespace Models {
  class Hidden {}
  interface Internal { value: Number }
  type Alias = Object

  export const hidden = new Hidden()
  export function create(): Hidden {
    return new Models.Hidden()
  }
  export function read(value: Internal): Alias {
    return value
  }

  export namespace Admin {
    class Role {}
    export const role = new Role()
  }
}

namespace Models.Admin {
  export const extra = 1
}

const extra: Number = Models.Admin.extra
"#,
    );

    let messages = messages(
        r#"
namespace Models {
  class Hidden {}
  type HiddenType = Models.Hidden
  type Constructor = typeof Models.Hidden
  const factory: Constructor = Models["Hidden"]
  const value: HiddenType = new factory()
}

namespace Models {
  export function leak(): Object {
    return new Models.Hidden()
  }
}
"#,
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("is not exported")),
        "{messages:#?}"
    );
}

#[test]
fn merged_namespace_callable_uses_the_private_type_from_its_declaration() {
    let source = r#"
namespace Models {
  type Hidden = Number
  export function read(value: Hidden): Hidden { return value }
}
namespace Models {
  type Hidden = String
  const valid: Number = Models.read(1)
}
"#;
    assert_ok(source);

    let diagnostics = messages(&format!(
        "{source}\nModels.read(\"wrong\")\nconst invalid: String = Models.read(1)\n"
    ));
    assert_eq!(diagnostics.len(), 2, "{diagnostics:#?}");
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("argument 1") && message.contains("expects `Number`")),
        "{diagnostics:#?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("initializer expects `String`")),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_callable_keeps_qualified_and_generic_signature_types() {
    let source = r#"
namespace Models {
  type Hidden = Number
  namespace Internal { export type Item = Hidden }
  export function read(value: Models.Hidden): Internal.Item { return value }
  export function keep<T extends Hidden = Hidden>(value: T): T { return value }
}
namespace Models {
  type Hidden = String
  namespace Internal { export type Item = Hidden }
  const direct: Number = read(1)
  const qualified: Number = Models["read"](1)
  const reader: typeof Models.read = Models.read
  const materialized: Number = reader(1)
  const generic: Number = Models.keep<Number>(1)
}
"#;
    assert_ok(source);

    let diagnostics = messages(&format!("{source}\nModels.read(\"wrong\")\n"));
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert!(
        diagnostics[0].contains("argument 1") && diagnostics[0].contains("expects `Number`"),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_aliases_resolve_in_their_declaration_blocks() {
    let source = r#"
namespace Models {
  type Hidden = Number
  const exemplar: Number = 1
  type PrivateValue = typeof exemplar
  namespace Internal { export type Item = Hidden }
  export type Public = Hidden
  export type Value = PrivateValue
  export type Relative = Internal.Item
  export type Default<T = Hidden> = T
  export namespace Nested { export type ParentType = Hidden }
}
namespace Models {
  type Hidden = String
  const exemplar: String = "sibling"
  const value: Models.Public = 1
  const query: Models.Value = 1
  const relative: Models.Relative = 1
  const defaultValue: Models.Default = 1
  const explicitValue: Models.Default<Hidden> = "explicit"
  const nested: Models.Nested.ParentType = 1
}
const outside: Models.Public = 1
type Wrapper<Hidden> = Models.Public
const genericCaller: Wrapper<String> = 1
"#;
    assert_ok(source);

    let diagnostics = messages(&format!(
        "{source}\nconst wrong: Models.Public = \"wrong\"\nconst wrongQuery: Models.Value = \"wrong\"\n"
    ));
    assert_eq!(diagnostics.len(), 2, "{diagnostics:#?}");
    assert!(
        diagnostics
            .iter()
            .all(|message| message.contains("initializer expects `Number`")),
        "{diagnostics:#?}"
    );

    let diagnostics = messages(&format!("{source}\nconst leak: PrivateValue = 1\n"));
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("cannot find type name `PrivateValue`")),
        "{diagnostics:#?}"
    );
}

#[test]
fn namespace_export_lists_publish_only_the_named_members() {
    let source = r#"
namespace Models {
  export { local, Hidden as PublicClass, type Internal as PublicType, Nested as PublicNamespace }
  const local: Number = 1
  class Hidden {}
  type Internal = Number
  namespace Nested {
    export type Count = Number
    export const count = 1
    const hidden = 2
  }
}
namespace Models {
  const value: Number = Models["local"]
  const instance: Models.PublicClass = new Models.PublicClass()
  const version: Models.PublicType = 1
  const count: Models.PublicNamespace.Count = Models.PublicNamespace.count
}
"#;
    assert_ok(source);

    for (access, expected) in [
        ("new Models.Hidden()", "Models.Hidden` is not exported"),
        (
            "type Leak = Models.Internal",
            "Models.Internal` is not exported",
        ),
        (
            "Models.PublicNamespace.hidden",
            "Nested.hidden` is not exported",
        ),
        (
            "const value = Models.PublicType",
            "namespace `Models` has no member `PublicType`",
        ),
    ] {
        let diagnostics = messages(&format!("{source}\n{access}\n"));
        assert!(
            diagnostics.iter().any(|message| message.contains(expected)),
            "{access}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn namespaces_in_separate_lexical_scopes_do_not_leak() {
    assert_ok(
        r#"
function first(): Number {
  namespace Local {
    export type Value = Number
    export const value: Value = 1
  }
  const value: Local.Value = Local.value
  return value
}

function second(): String {
  namespace Local {
    export type Value = String
    export const value: Value = "second"
  }
  const value: Local.Value = Local.value
  return value
}
"#,
    );

    for (source, expected) in [
        (
            r#"
function first() {
  namespace Local { export const first = 1 }
}

function second() {
  namespace Local {}
  const leaked = Local.first
}
"#,
            "namespace `Local` has no member `first`",
        ),
        (
            r#"
function first() {
  namespace Local { export interface Hidden {} }
}

function second() {
  namespace Local {}
  const leaked: Local.Hidden = 1
}
"#,
            "cannot find type name `Local.Hidden`",
        ),
        (
            r#"
function first() {
  namespace Local { export const first = 1 }
}

const leaked = Local.first
"#,
            "cannot find name `Local`",
        ),
        (
            r#"
namespace Local { export enum Value { Global = 0 } }

function first() {
  namespace Local {
    export type Value = Number
    export const value: Value = 1
  }
  const value: Local.Value = "wrong"
}
"#,
            "initializer expects `Number`",
        ),
    ] {
        let messages = messages(source);
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "{source}\n{messages:#?}"
        );
    }
}

#[test]
fn namespaces_in_nested_blocks_do_not_share_members() {
    let messages = messages(
        r#"
if (true) {
  namespace Local { export const first = 1 }
}

if (true) {
  namespace Local {}
  const leaked = Local.first
}
"#,
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("namespace `Local` has no member `first`")),
        "{messages:#?}"
    );
}

#[test]
fn project_merges_adjacent_exported_namespaces_and_checks_private_signature_types() {
    let library = r#"
export namespace Models {
  type Hidden = Number
  namespace Internal { export type Item = Hidden }
  export type Public = Models.Hidden
  export { type Hidden as Renamed }
  export const first: Number = 1
  export function read(value: Internal.Item): Hidden { return value }
}
export namespace Models {
  type Hidden = String
  export type Label = Hidden
  export const second: String = "second"
}
"#;
    for entry in ["lib", "barrel"] {
        let valid = format!(
            r#"
import {{ Models }} from "./{entry}"
import * as Module from "./{entry}"

const first: Models.Public = Models.first
const second: Module.Models.Label = Models.second
const renamed: Models.Renamed = Models.first
const read: Number = Models.read(1)
const qualified: Number = Module.Models.read(1)
"#
        );
        let invalid = format!(
            r#"{valid}
const wrongPublic: Models.Public = "wrong"
const wrongRenamed: Module.Models.Renamed = "wrong"
const wrongLabel: Models.Label = 1
const wrongResult: String = Models.read(1)
Module.Models.read("wrong")
"#
        );
        let check = |main: &str| {
            check_project_sources(&[
                ProjectSource::new("src/lib.tsp", library),
                ProjectSource::new("src/barrel.tsp", "export { Models } from \"./lib\""),
                ProjectSource::new("src/main.tsp", main),
            ])
        };

        let diagnostics = check(&valid);
        assert!(diagnostics.is_empty(), "{entry}\n{diagnostics:#?}");

        let diagnostics = check(&invalid);
        assert_eq!(diagnostics.len(), 5, "{entry}\n{diagnostics:#?}");
        assert_eq!(
            diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.diagnostic.code.as_deref()
                    == Some("initializer-type-mismatch"))
                .count(),
            4,
            "{entry}\n{diagnostics:#?}"
        );
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.diagnostic.code.as_deref() == Some("argument-type")
            }),
            "{entry}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn project_keeps_namespace_export_conflicts_as_errors() {
    for (source, expected) in [
        (
            "export namespace Models {}\nexport namespace Models {}\nconst other = 0\nexport { other as Models }",
            "duplicate export name `Models`",
        ),
        (
            "export namespace Models { export type Item = Number }\nconst boundary = 0\nexport namespace Models { export type Item = String }",
            "duplicate type declaration `Item`",
        ),
    ] {
        let diagnostics = check_project_sources(&[ProjectSource::new("src/main.tsp", source)]);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.diagnostic.message.contains(expected)),
            "{source}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn project_merges_exported_namespaces_across_intervening_declarations() {
    let diagnostics = check_project_sources(&[ProjectSource::new(
        "src/main.tsp",
        r#"
export namespace Models {
  class Hidden {}
  export const first: Number = 1
}

const boundary = 0

export namespace Models {
  export const second: Number = 2
  export function total(): Number { return Models.first + Models.second }
}

const first: Number = Models.first
const second: Number = Models.second
const total: Number = Models.total()
const boundaryValue: Number = boundary
"#,
    )]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn same_named_namespaces_from_different_modules_do_not_merge() {
    let sources = [
        (
            "src/first.tsp",
            r#"
export namespace Shared {
  export const first: Number = 1
}
"#,
        ),
        (
            "src/second.tsp",
            r#"
export namespace Shared {
  export const second: Number = 2
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { Shared as First } from "./first"
import { Shared as Second } from "./second"
import * as Module from "./first"

const first: Number = First.first
const second: Number = Second.second
const leaked = First.second

function useLocal() {
  namespace Module { export const Shared: String = "local" }
  const value: typeof Module.Shared = "local"
}
"#,
        ),
    ]
    .map(|(path, source)| ProjectSource::new(path, source));
    let diagnostics = check_project_sources(&sources);
    assert!(
        !diagnostics.is_empty()
            && diagnostics.iter().all(|diagnostic| {
                diagnostic.diagnostic.code.as_deref() == Some("namespace-member-missing")
                    && diagnostic.diagnostic.message.contains("First")
            }),
        "{diagnostics:#?}"
    );
}
