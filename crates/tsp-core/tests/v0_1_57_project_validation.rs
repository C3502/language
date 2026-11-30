use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase, ProjectCheckDiagnostic};

fn check(source: &str) -> Vec<ProjectCheckDiagnostic> {
    check_project_sources(&[ProjectSource::new("src/main.tsp", source)])
}

fn assert_no_duplicate_diagnostics(diagnostics: &[ProjectCheckDiagnostic]) {
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        assert!(
            !diagnostics[..index].contains(diagnostic),
            "duplicate diagnostic at index {index}: {diagnostic:#?}\nall diagnostics: {diagnostics:#?}"
        );
    }
}

fn assert_single_validation_diagnostic(
    source: &str,
    expected_message: &str,
    expected_code: Option<&str>,
) {
    let diagnostics = check(source);
    assert_no_duplicate_diagnostics(&diagnostics);
    let matching = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.diagnostic.message.contains(expected_message))
        .collect::<Vec<_>>();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly one diagnostic containing {expected_message:?}, got {diagnostics:#?}"
    );
    assert_eq!(matching[0].phase, CheckPhase::Validate, "{diagnostics:#?}");
    assert_eq!(
        matching[0].diagnostic.code.as_deref(),
        expected_code,
        "{diagnostics:#?}"
    );
}

#[test]
fn project_check_reports_mismatched_or_pattern_bindings_once() {
    assert_single_validation_diagnostic(
        r#"
const value = match (input) {
  ((first: Number) || (second: String)) => first,
  _ => 0,
}
"#,
        "all `||` pattern alternatives must bind the same variable names",
        None,
    );
}

#[test]
fn project_check_reports_unreachable_match_arms_once() {
    assert_single_validation_diagnostic(
        r#"
const value = match (input) {
  _ => 0,
  1 => 1,
}
"#,
        "unreachable match arm after an unguarded catch-all pattern",
        Some("unreachable-match-arm"),
    );
}

#[test]
fn project_check_reports_duplicate_default_exports_once() {
    assert_single_validation_diagnostic(
        "export default 1\nexport default 2\n",
        "a module may contain at most one `export default`",
        None,
    );
}

#[test]
fn project_check_reports_interface_inline_arrow_types_once() {
    let source = "interface Handler { callback: () => void }";
    let diagnostics = check(source);
    let [error] = diagnostics.as_slice() else {
        panic!("{diagnostics:?}")
    };
    assert_eq!(error.phase, CheckPhase::Parse);
    assert_eq!(error.diagnostic.code.as_deref(), Some("parse-error"));
    assert_eq!(error.diagnostic.message, "expected a type, found `)`");
    let span = error.diagnostic.span;
    assert_eq!(&source[span.start..span.end], ")");
}

#[test]
fn project_check_does_not_duplicate_annotation_validation_diagnostics() {
    assert_single_validation_diagnostic(
        r#"
annotation Marker {
  constructor(value: Number) {}
}

function getValue(): Number {
  return 42
}

const value = getValue()

@Marker(value)
class Subject {}
"#,
        "annotation values may only call the deterministic Number, String, Boolean, or BigInt conversions",
        Some("annotation-parameter-type"),
    );
}

#[test]
fn project_check_allows_legal_class_namespace_merges() {
    let diagnostics = check(
        r#"
export class HttpClient {
  constructor(config: HttpClient.Config) {}
}

export namespace HttpClient {
  export class Config {
    timeout: Number = 5000
  }
}
"#,
    );
    assert_no_duplicate_diagnostics(&diagnostics);
    assert!(
        diagnostics.is_empty(),
        "legal class/namespace merge must not produce diagnostics: {diagnostics:#?}"
    );
}
