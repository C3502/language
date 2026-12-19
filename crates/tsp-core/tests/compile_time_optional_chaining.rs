use tsp::{check, check_project_sources, project::ProjectSource};

const IMPORT: &str = r#"import { Evaluation, EvaluationTarget } from "std""#;
const CT: &str = "@Evaluation(EvaluationTarget.CompileTime)";

fn marker(expression: &str, expected: &str) -> String {
    format!("annotation Marker {{ constructor(value: {expected}) {{}} }}\n@Marker({expression})\nclass Subject {{}}")
}

fn check_expression(
    expression: &str,
    expected: &str,
    in_helper: bool,
) -> Vec<tsp::CheckDiagnostic> {
    let source = if in_helper {
        format!(
            "{IMPORT}\n{CT}\nfunction run() {{ return {expression} }}\n{}",
            marker("run()", expected)
        )
    } else {
        marker(expression, expected)
    };
    check(&source).diagnostics
}

#[test]
fn nullish_links_skip_all_following_operations_until_grouping() {
    for expression in [
        "null?.name[1 / 0](1 / 0).length",
        "undefined?.[1 / 0].method(...(1 / 0))",
        "null?.(1 / 0)[1 / 0].length",
        "[null]?.[0]?.(1 / 0).length",
        "(null?.name)?.[1 / 0]",
    ] {
        for in_helper in [false, true] {
            let diagnostics = check_expression(expression, "undefined", in_helper);
            assert!(
                diagnostics.is_empty(),
                "{expression}, helper={in_helper}: {diagnostics:#?}"
            );
        }
    }
}

#[test]
fn live_links_return_the_exact_constant_and_preserve_evaluation_order() {
    for (expression, expected) in [
        (r#"["ab"]?.[0].length"#, "2"),
        (r#"""?.length"#, "0"),
        ("[false]?.[0]", "false"),
        ("[0, 1]?.length", "2"),
        (r#"String?.(...[7])"#, r#""7""#),
        (r#"String?.(0)?.[0]"#, r#""0""#),
    ] {
        for in_helper in [false, true] {
            let diagnostics = check_expression(expression, expected, in_helper);
            assert!(
                diagnostics.is_empty(),
                "{expression}, helper={in_helper}: {diagnostics:#?}"
            );
        }
    }
    let source = format!(
        r#"{IMPORT}
{CT}
function pair(a: Int, b: Int): Int {{ return 10*a + b }}
{CT}
function run(): Int {{
  let count = 0
  const missing = [null]?.[count++]?.(count++, ...[count++])
  const value = pair?.(count++, ...[count++])
  return value * 10 + count
}}
{}"#,
        marker("run()", "123")
    );
    let diagnostics = check(&source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn grouping_and_live_undefined_do_not_suppress_faults() {
    for (expression, message) in [
        ("(null?.name).length", "length requires"),
        ("(null?.name)[0]", "indexing is not supported"),
        ("(null?.name)(1 / 0)", "Int division by zero"),
        ("[undefined]?.[0].length", "length requires"),
        ("[1]?.[2]", "out of bounds"),
        ("[1]?.[1 / 0]", "Int division by zero"),
        ("String?.(1 / 0)", "Int division by zero"),
        ("0?.(1 / 0)", "Int division by zero"),
        ("[undefined]?.[0](1 / 0)", "Int division by zero"),
    ] {
        for in_helper in [false, true] {
            let diagnostics = check_expression(expression, "undefined", in_helper);
            let code = if in_helper {
                "compile-time-evaluation"
            } else {
                "annotation-parameter-type"
            };
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.code() == code && d.diagnostic.message.contains(message)),
                "{expression}, helper={in_helper}: {diagnostics:#?}"
            );
        }
    }
}

#[test]
fn namespace_helpers_are_callable_through_live_optional_links() {
    let library = ProjectSource::new(
        "lib.tsp",
        format!("{IMPORT}\n{CT}\nexport function id(n: Int): Int {{ return n }}"),
    );
    for expression in ["Lib?.id?.(7)", "(Lib?.id)(7)", r#"Lib?.["id"]?.(7)"#] {
        let main = ProjectSource::new("main.tsp", format!(
            "{IMPORT}\nimport * as Lib from \"./lib\"\n{CT}\nfunction run(): Int {{ return {expression} }}\n{}",
            marker(&format!("{expression} + run()"), "14")
        ));
        let diagnostics = check_project_sources(&[library.clone(), main]);
        assert!(diagnostics.is_empty(), "{expression}: {diagnostics:#?}");
    }
}

#[test]
fn an_optional_call_reads_the_lexically_bound_callee() {
    let source = format!(
        r#"{IMPORT}
const String = null
{CT}
function run(): undefined {{ return String?.(1 / 0).length }}
annotation Marker {{ constructor(first: undefined, second: undefined) {{}} }}
@Marker(String?.(1 / 0).length, run())
class Subject {{}}
"#,
    );
    let diagnostics = check(&source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");

    for in_helper in [false, true] {
        let diagnostics = check_expression("absent?.(1 / 0)", "undefined", in_helper);
        let (code, message) = if in_helper {
            (
                "compile-time-evaluation",
                "unknown compile-time binding `absent`",
            )
        } else {
            (
                "annotation-parameter-type",
                "runtime variables and function values are not allowed",
            )
        };
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code() == code && d.diagnostic.message.contains(message)),
            "unresolved optional callee, helper={in_helper}: {diagnostics:#?}"
        );
    }
}
