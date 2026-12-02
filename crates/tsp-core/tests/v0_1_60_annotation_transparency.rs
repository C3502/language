use tsp::{check, check_project_sources, project::ProjectSource};

fn check_annotation(declarations: &str, parameter: &str, argument: &str, error: Option<&str>) {
    let source = format!(
        "{declarations}\nannotation Mark {{ constructor(x: {parameter}) {{}} }}\n@Mark({argument}) class C {{}}"
    );
    let single = check(&source);
    let project = check_project_sources(&[ProjectSource::new("main.tsp", &source)]);
    for diagnostics in [
        single
            .diagnostics
            .iter()
            .map(|entry| &entry.diagnostic)
            .collect::<Vec<_>>(),
        project.iter().map(|entry| &entry.diagnostic).collect(),
    ] {
        if let Some(error) = error {
            assert!(
                diagnostics.iter().any(|diagnostic| {
                    diagnostic.code.as_deref() == Some("annotation-parameter-type")
                        && diagnostic.message.contains(error)
                        && &source[diagnostic.span.start..diagnostic.span.end]
                            == if error == "not assignable" {
                                argument
                            } else {
                                parameter
                            }
                }),
                "{source}\n{diagnostics:#?}"
            );
        } else {
            assert!(diagnostics.is_empty(), "{source}\n{diagnostics:#?}");
        }
    }
}

const SCALAR: &str =
    "import { Transparent } from \"std\"\n@Transparent enum Scalar { Number, String }";
const BOTH: &str =
    "import { Transparent } from \"std\"\n@Transparent interface Both<A,B> extends A,B {}";

#[test]
fn transparent_enum_accepts_any_member_and_requires_every_member_to_be_annotation_safe() {
    check_annotation(SCALAR, "Scalar", "1", None);
    check_annotation(SCALAR, "Scalar", "\"ok\"", None);
    check_annotation(SCALAR, "Scalar", "true", Some("not assignable"));
    check_annotation(
        &format!("{SCALAR}\nclass Box {{}}\n@Transparent enum Mixed {{ Scalar, Box }}"),
        "Mixed",
        "1",
        Some("constructor parameter types"),
    );
}

#[test]
fn transparent_interface_requires_the_value_to_satisfy_every_constraint() {
    check_annotation(BOTH, "Both<Number, 1>", "1", None);
    check_annotation(BOTH, "Both<Number, 1>", "2", Some("not assignable"));
    check_annotation(BOTH, "Both<Number, String>", "1", Some("not assignable"));
}

#[test]
fn standard_transparent_types_expand_from_their_declarations() {
    let declarations = "import type { Optional as Maybe, Intersection, Union } from \"std\"";
    for (ty, argument, error) in [
        ("Maybe<Number>", "1", None),
        ("Maybe<Number>", "undefined", None),
        ("Maybe<Number>", "null", Some("not assignable")),
        ("Intersection<Union<String, Number>, 1>", "1", None),
        (
            "Intersection<Union<String, Number>, 1>",
            "\"x\"",
            Some("not assignable"),
        ),
    ] {
        check_annotation(declarations, ty, argument, error);
    }
}

#[test]
fn recursive_transparent_types_validate_nested_elements_without_accepting_unrelated_values() {
    let declarations =
        "import { Transparent } from \"std\"\n@Transparent enum Tree<T> { T, Tree<T>[] }";
    check_annotation(declarations, "Tree<Number>", "[[1], [2]]", None);
    check_annotation(
        declarations,
        "Tree<Number>",
        "[[true]]",
        Some("not assignable"),
    );
}

#[test]
fn imported_annotation_uses_definition_scopes_for_constraints_and_argument_scopes_for_generics() {
    let modules = r#"import * as M from "./macros"
@M.T export enum Either<T> { T, "fallback" }
@M.T export interface Both<A,B> extends A,B {}"#;
    let signature = r#"import type { Either, Both } from "./types"
type Local = 7
export annotation Mark { constructor(x: Both<Either<Local>, Local>) {} }"#;
    for (argument, valid) in [("7", true), ("8", false), ("\"fallback\"", false)] {
        let main = format!(
            "import {{ Mark }} from \"./mark\"\ntype Local = 8\n@Mark({argument}) class C {{}}"
        );
        let diagnostics = check_project_sources(&[
            ProjectSource::new("macros.tsp", "export { Transparent as T } from \"std\""),
            ProjectSource::new("types.d.tsp", modules),
            ProjectSource::new("mark.tsp", signature),
            ProjectSource::new("main.tsp", &main),
        ]);
        if valid {
            assert!(diagnostics.is_empty(), "{diagnostics:#?}");
        } else {
            assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
            let diagnostic = &diagnostics[0];
            assert!(diagnostic.path.ends_with("main.tsp"));
            assert_eq!(
                diagnostic.diagnostic.code.as_deref(),
                Some("annotation-parameter-type")
            );
            assert_eq!(
                &main[diagnostic.diagnostic.span.start..diagnostic.diagnostic.span.end],
                argument
            );
        }
    }
}
