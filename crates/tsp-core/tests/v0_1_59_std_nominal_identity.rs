use tsp::check;

fn expect_diagnostics(source: &str, expected: &[(&str, &str)]) {
    let diagnostics = check(source).diagnostics;
    let actual = diagnostics
        .iter()
        .map(|entry| {
            let span = entry.diagnostic.span;
            (entry.code(), &source[span.start..span.end])
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{diagnostics:#?}");
}

#[test]
fn local_class_and_enum_do_not_share_standard_declaration_identity() {
    expect_diagnostics(
        r#"
import { Error as StdError, AnnotationRetention as Policy } from "std"
class Error {}
enum AnnotationRetention { Source = 0 }
declare const localError: Error
declare const stdError: StdError
declare const localPolicy: AnnotationRetention
declare const policy: Policy
const bad1: StdError = localError
const bad2: Error = stdError
const bad3: Policy = localPolicy
const bad4: AnnotationRetention = policy
"#,
        &[
            ("initializer-type-mismatch", "localError"),
            ("initializer-type-mismatch", "stdError"),
            ("initializer-type-mismatch", "localPolicy"),
            ("initializer-type-mismatch", "policy"),
        ],
    );
}

#[test]
fn local_collection_name_does_not_disable_array_literal_members_or_import_types() {
    expect_diagnostics(
        r#"
class Map { label: String = "local" }
const values = [1]
const label: String = new Map().label
const length: Int = values.length
const wrong: String = values.length
"#,
        &[("initializer-type-mismatch", "values.length")],
    );
}

#[test]
fn array_literals_and_local_array_instances_have_separate_members() {
    expect_diagnostics(
        r#"
class Array { length: String = "local" }
const values = [1]
const local = new Array()
const localLength: String = local.length
const length: Int = values.length
const wrong: String = values.length
"#,
        &[("initializer-type-mismatch", "values.length")],
    );
}
