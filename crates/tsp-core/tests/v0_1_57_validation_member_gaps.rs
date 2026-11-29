use tsp::{parse, parse_syntax, validate_source, Diagnostic};

fn validation_diagnostics(source: &str) -> Vec<Diagnostic> {
    let source_file = parse_syntax(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source syntax to parse:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    validate_source(&source_file)
}

fn parse_diagnostics(source: &str) -> Vec<Diagnostic> {
    parse(source).expect_err("expected source to fail parsing")
}

#[test]
fn rejects_duplicate_enum_members_and_tagged_fields() {
    for (source, expected) in [
        ("enum E { A, A }", "duplicate enum member `A`"),
        (
            "enum E { A(value: Number, value: String) }",
            "duplicate enum member field `value`",
        ),
    ] {
        let diagnostics = validation_diagnostics(source);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("duplicate-member")
                    && diagnostic.message.contains(expected)
            }),
            "expected {expected:?} for:\n{source}\ngot {diagnostics:#?}"
        );
    }
}

#[test]
fn parse_reports_duplicate_enum_members_and_tagged_fields() {
    for (source, expected) in [
        (
            "enum E { A(value: Number), A(value: String) }",
            "duplicate enum member `A`",
        ),
        (
            "enum E { A(value: Number, value: String) }",
            "duplicate enum member field `value`",
        ),
    ] {
        let diagnostics = parse_diagnostics(source);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("duplicate-member")
                    && diagnostic.message.contains(expected)
            }),
            "expected {expected:?} for:\n{source}\ngot {diagnostics:#?}"
        );
    }

    parse("enum E { A(value: Number), B(value: String) }")
        .expect("payload field names may repeat across different enum members");
}

#[test]
fn rejects_duplicate_non_generic_constructors() {
    let diagnostics = validation_diagnostics(
        r#"
class Value {
  constructor() {}
  constructor() {}
}
"#,
    );
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("duplicate-overload")
                && diagnostic.message.contains("duplicate constructor")
        }),
        "{diagnostics:#?}"
    );
}

#[test]
fn parse_rejects_duplicate_non_generic_constructors() {
    for source in [
        "class Value { constructor() {} constructor() {} }",
        r#"
class Value {
  constructor(first: Number) {}
  constructor(second: Number) {}
}
"#,
    ] {
        let diagnostics = parse_diagnostics(source);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("duplicate-overload")
                    && diagnostic.message.contains("duplicate constructor")
            }),
            "{source}\n{diagnostics:#?}"
        );
    }
}

#[test]
fn allows_equivalent_constructors_with_conditional_annotations() {
    let diagnostics = validation_diagnostics(
        r#"
import { Platform } from "std/ast"
import { PlatformTarget } from "std"

class Value {
  @Platform(PlatformTarget.Windows)
  constructor() {}

  @Platform(PlatformTarget.Linux)
  constructor() {}
}
"#,
    );
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("duplicate-overload")),
        "{diagnostics:#?}"
    );
}

#[test]
fn parse_allows_equivalent_constructors_with_conditional_annotations() {
    parse(
        r#"
import { Platform } from "std/ast"
import { PlatformTarget } from "std"

class Value {
  @Platform(PlatformTarget.Windows)
  constructor(first: Number) {}

  @Platform(PlatformTarget.Linux)
  constructor(second: Number) {}
}
"#,
    )
    .expect("conditional constructor implementations may share a signature");
}
