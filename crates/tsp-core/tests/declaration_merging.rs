use tsp::resolve_source;

fn resolve_ok(source: &str) {
    resolve_source(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
}

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let diagnostics = resolve_source(source).expect_err("expected resolution to fail");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains(expected)),
        "expected an error containing {expected:?}, got {diagnostics:?}"
    );
}

#[test]
fn merges_interfaces_and_class_instance_contracts() {
    resolve_ok(
        r#"
interface Box {
  value: Number
}

interface Box {
  label: String
}

class User {}
interface User {
  name: String
}
"#,
    );
}

#[test]
fn merges_namespaces_with_classes_functions_and_enums() {
    resolve_ok(
        r#"
class HttpClient {}
namespace HttpClient {
  export const timeout = 5000
}

function configure(): void {}
namespace configure {
  export const enabled = true
}

enum Mode { Fast = 0, Safe }
namespace Mode {
  export const Default = Mode.Fast
}

namespace Utilities {}
namespace Utilities {
  export const version = "1"
}
"#,
    );
}

#[test]
fn parses_exported_value_and_namespace_merges() {
    tsp::parse_for_path(
        r#"
export class HttpClient {}
export namespace HttpClient {
  export interface Config {
    timeout: Number
  }
}

export function configure(): void {}
export namespace configure {
  export const enabled = true
}
"#,
        "src/http.tsp",
    )
    .expect("exported value/namespace merges must pass single-file validation");
}

#[test]
fn rejects_non_mergeable_or_conflicting_declarations() {
    assert_resolve_error_contains(
        "class Value {}\nclass Value {}",
        "duplicate binding `Value`",
    );
    assert_resolve_error_contains(
        "type Value = Number\ninterface Value {}",
        "duplicate type declaration `Value`",
    );
    assert_resolve_error_contains(
        "const Value = 1\nnamespace Value {}",
        "duplicate binding `Value`",
    );
}
