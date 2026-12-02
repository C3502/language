use tsp::ast::{EnumCategory, EnumMemberForm, StatementKind, TypeNodeKind};
use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, parse_syntax};

fn codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|entry| entry.diagnostic.code.unwrap_or(entry.diagnostic.message))
        .collect()
}

fn project_codes(sources: &[(&str, &str)]) -> Vec<String> {
    check_project_sources(
        &sources
            .iter()
            .map(|(path, source)| ProjectSource::new(*path, *source))
            .collect::<Vec<_>>(),
    )
    .into_iter()
    .map(|entry| entry.diagnostic.code.unwrap_or(entry.diagnostic.message))
    .collect()
}

fn enum_declaration(source: &str, name: &str) -> tsp::ast::EnumDeclaration {
    let file = parse_syntax(source).unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    file.statements
        .into_iter()
        .find_map(|statement| match statement.kind {
            StatementKind::Enum(declaration) if declaration.name.name == name => Some(declaration),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing enum `{name}`"))
}

#[test]
fn parses_type_members_with_the_full_type_node_surface() {
    let declaration = enum_declaration(
        r#"
import { Transparent } from "std"
@Transparent
enum Values {
  Types.Promise<Box<[Number, String]>>,
  "literal",
  [Number, String],
  Number[],
  null,
  undefined,
  Box<Box<Number>>,
  true,
  42,
  3n,
}
"#,
        "Values",
    );
    let members = declaration.type_members().collect::<Vec<_>>();
    assert_eq!(members.len(), 10);
    assert!(members.iter().all(|(_, member_type)| matches!(
        member_type.kind,
        TypeNodeKind::Qualified { .. }
            | TypeNodeKind::Named { .. }
            | TypeNodeKind::Literal(_)
            | TypeNodeKind::Tuple { .. }
            | TypeNodeKind::Array(_)
    )));
    assert_eq!(declaration.members[0].form(), EnumMemberForm::Type);
    assert_eq!(declaration.members[1].form(), EnumMemberForm::Type);
    assert_eq!(declaration.members[4].name.name, "null");
    assert_eq!(declaration.members[5].name.name, "undefined");
}

#[test]
fn resolves_direct_alias_and_reexported_transparent_macro_identity() {
    for source in [
        r#"
import { Transparent } from "std"
@Transparent enum Value { String, Number }
const text: Value = "ok"
"#,
        r#"
import { Transparent as Builtin } from "std"
@Builtin enum Value { String, Number }
const text: Value = "ok"
"#,
    ] {
        assert!(
            codes(source).is_empty(),
            "unexpected diagnostics: {:#?}",
            check(source).diagnostics
        );
    }

    let found = project_codes(&[
        ("macros.tsp", r#"export { Transparent } from "std""#),
        (
            "value.tsp",
            r#"
import { Transparent as Builtin } from "./macros"
@Builtin
export enum Value { String, Number }
"#,
        ),
        (
            "api.tsp",
            r#"
export type { Value } from "./value"
"#,
        ),
        (
            "use.tsp",
            r#"
import type { Value } from "./api"
const text: Value = "ok"
"#,
        ),
    ]);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn same_named_user_annotation_does_not_grant_transparent_permission() {
    let found = codes(
        r#"
annotation Transparent {}
@Transparent
enum Value { String, Number }
"#,
    );
    assert!(
        found.iter().any(|code| code == "enum-category"),
        "{found:#?}"
    );
}

#[test]
fn requires_an_explicit_category_for_bare_constant_like_members() {
    let found = codes("enum Ambiguous { Number, String }");
    assert!(
        found.iter().any(|code| code == "enum-category"),
        "{found:#?}"
    );

    for source in [
        "enum Direction { Up = 0, Down }",
        "enum Direction { Up, Down = 1 }",
        "enum Direction { First, Second = 2, Third }",
    ] {
        let declaration = enum_declaration(source, "Direction");
        assert!(declaration.is_constant_enum_syntax());
        assert_eq!(declaration.category(false), EnumCategory::Constant);
        assert!(declaration.type_members().next().is_none());
        assert!(declaration
            .members
            .iter()
            .all(|member| member.member_type.is_none()));
        assert!(
            codes(source).is_empty(),
            "unexpected diagnostics for {source}: {:#?}",
            check(source).diagnostics
        );
    }
}

#[test]
fn rejects_transparent_constant_tagged_and_mixed_forms() {
    for source in [
        r#"
import { Transparent } from "std"
@Transparent enum Invalid { Up = 0, Down = 1 }
"#,
        r#"
import { Transparent } from "std"
@Transparent enum Invalid<T> { Some(value: T), None() }
"#,
    ] {
        let found = codes(source);
        assert!(
            found.iter().any(|code| code == "enum-category"),
            "{found:#?}"
        );
    }

    let mixed = codes("enum Invalid { A = 1, Promise<Number> }");
    assert!(
        mixed.iter().any(|code| code == "enum-category"),
        "{mixed:#?}"
    );
}

#[test]
fn exported_enum_values_follow_the_declaration_category() {
    let declarations = r#"import * as Macros from "./macros"
annotation Other {}
@Other @Macros.Mark export enum Scalar { Number, String }
export enum Code { First, Second = 2 }
export enum Maybe { Some(n: Number), None() }"#;
    for (use_site, allowed) in [
        ("import type { Scalar } from './api'\nconst scalar: Scalar = 1", true),
        ("import { Code, Maybe } from './api'\nconst code = Code.First\nconst value = Maybe.Some(1)", true),
        ("import { Scalar } from './api'\nconst fake = Scalar", false),
        ("import * as Api from './api'\nconst fake = Api.Scalar.Number", false),
        ("import * as Api from './api'\nconst fake = Api.Scalar.Number()", false),
        ("import * as Api from './api'\nconst fake = Api.Maybe.Some", false),
        ("import { Code } from './api'\nconst fake = Code.First()", false),
    ] {
        let found = project_codes(&[
            ("macros.tsp", "export { Transparent as Mark } from 'std'"),
            ("enums.d.tsp", declarations),
            ("api.tsp", "export * from './enums'"),
            ("use.tsp", use_site),
        ]);
        assert_eq!(found.is_empty(), allowed, "{use_site}\n{found:#?}");
    }
}

#[test]
fn type_only_and_same_named_bindings_do_not_select_the_builtin() {
    for import in [
        "import type { Transparent } from 'std'",
        "import { Transparent } from 'std/ast'",
        "import { Transparent } from './user'",
    ] {
        let declaration =
            format!("{import}\n@Transparent export enum Ambiguous {{ Missing, Number }}");
        let found = project_codes(&[
            ("user.tsp", "export annotation Transparent {}"),
            ("enums.tsp", &declaration),
            (
                "use.tsp",
                "import { Transparent } from 'std'\nimport type { Ambiguous } from './enums'",
            ),
        ]);
        assert!(
            found.iter().any(|code| code == "enum-category"),
            "{import}\n{found:#?}"
        );
        assert!(
            !found
                .iter()
                .any(|message| message.contains("unknown type `Missing`")),
            "{found:#?}"
        );
    }
}

#[test]
fn transparent_members_are_types_not_fake_runtime_values() {
    let found = codes(
        r#"
import { Transparent } from "std"
@Transparent enum Value { String, Number }
const fake = Value.String
Value.String()
"#,
    );
    assert!(
        found.iter().any(|code| code == "enum-member-value"),
        "{found:#?}"
    );

    let found = codes(
        r#"
enum Maybe { Some(value: Number), None() }
const fake = Maybe.Some
const good = Maybe.Some(1)
"#,
    );
    assert!(
        found.iter().any(|code| code == "enum-member-value"),
        "{found:#?}"
    );

    let found = codes(
        r#"
enum Direction { Up = 0, Down }
const good = Direction.Up
"#,
    );
    assert!(found.is_empty(), "unexpected diagnostics: {found:#?}");
}
