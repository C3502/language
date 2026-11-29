use tsp::{parse_syntax, validate_source, Diagnostic};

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
