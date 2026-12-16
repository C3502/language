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
fn parses_union_and_intersection_types_with_full_type_node_surface() {
    let file = parse_syntax(
        r#"
type Values =
  | Types.Promise<Box<[Number, String]>>
  | "literal"
  | [Number, String]
  | Number[]
  | null
  | undefined
  | Box<Box<Number>>
  | true
  | 42
  | 3n

type Combined = Left & Right | Fallback
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));

    let StatementKind::TypeAlias(values) = &file.statements[0].kind else {
        panic!("expected Values type alias");
    };
    let TypeNodeKind::Union(members) = &values.alias_type().expect("expected an alias").kind else {
        panic!("expected union type node");
    };
    assert_eq!(members.len(), 10);
    assert!(members.iter().all(|member_type| matches!(
        member_type.kind,
        TypeNodeKind::Qualified { .. }
            | TypeNodeKind::Named { .. }
            | TypeNodeKind::Literal(_)
            | TypeNodeKind::Tuple { .. }
            | TypeNodeKind::Array(_)
    )));

    let StatementKind::TypeAlias(combined) = &file.statements[1].kind else {
        panic!("expected Combined type alias");
    };
    let TypeNodeKind::Union(branches) = &combined.alias_type().expect("expected an alias").kind
    else {
        panic!("expected outer union");
    };
    assert_eq!(branches.len(), 2);
    assert!(matches!(&branches[0].kind, TypeNodeKind::Intersection(parts) if parts.len() == 2));
}

#[test]
fn bare_members_are_constant_enum_members() {
    for source in [
        "enum Direction { Up, Down }",
        "enum Direction { Up = 0, Down }",
        "enum Direction { Up, Down = 1 }",
        "enum Direction { First, Second = 2, Third }",
    ] {
        let declaration = enum_declaration(source, "Direction");
        assert_eq!(declaration.category(), EnumCategory::Constant);
        assert!(declaration
            .members
            .iter()
            .all(|member| member.form() == EnumMemberForm::Constant));
        assert!(
            codes(source).is_empty(),
            "{source}: {:#?}",
            check(source).diagnostics
        );
    }

    let declaration = enum_declaration("enum Named { Number, String }", "Named");
    assert_eq!(declaration.category(), EnumCategory::Constant);
    assert!(codes("enum Named { Number, String }").is_empty());
}

#[test]
fn rejects_removed_transparent_import_and_mixed_enum_members() {
    let removed = codes(r#"import { Transparent } from "std""#);
    assert!(!removed.is_empty());

    let mixed = codes("enum Invalid { A = 1, Some(value: Number) }");
    assert!(!mixed.is_empty());
}

#[test]
fn exported_enum_and_type_alias_values_follow_their_declaration_kind() {
    let declarations = r#"export type Scalar = Number | String
export enum Code { First, Second }
export enum Maybe { Some(n: Number), None() }"#;
    for (use_site, allowed) in [
        ("import type { Scalar } from './api'\nconst scalar: Scalar = 1", true),
        (
            "import { Code, Maybe } from './api'\nconst code = Code.First\nconst value = Maybe.Some(1)",
            true,
        ),
        ("import { Scalar } from './api'\nconst fake = Scalar", false),
        ("import * as Api from './api'\nconst fake = Api.Scalar.Number", false),
        ("import * as Api from './api'\nconst fake = Api.Maybe.Some", false),
        ("import { Code } from './api'\nconst fake = Code.First()", false),
    ] {
        let found = project_codes(&[
            ("enums.d.tsp", declarations),
            ("api.tsp", "export * from './enums'"),
            ("use.tsp", use_site),
        ]);
        assert_eq!(found.is_empty(), allowed, "{use_site}\n{found:#?}");
    }
}

#[test]
fn tagged_enum_members_require_call_and_constant_members_are_values() {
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
