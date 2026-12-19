use tsp::CheckPhase;

fn parse_error_contains(source: &str, expected: &str) {
    let diagnostics = tsp::check(source).diagnostics;
    let messages = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .map(|diagnostic| diagnostic.diagnostic.message.as_str())
        .collect::<Vec<_>>();
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

fn parses(source: &str) {
    tsp::parse(source)
        .unwrap_or_else(|diagnostics| panic!("expected parsing to pass: {diagnostics:?}"));
}

#[test]
fn rejects_conflicting_class_members() {
    parse_error_contains(
        "class Value { field: Int; field: Int }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "class Value { field: Int; field(): void {} }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "class Value { get value(): Int { return 1 } get value(): Int { return 2 } }",
        "duplicate class accessor `value`",
    );
    parse_error_contains(
        "class Value { set value(input: Int) {} set value(input: Int) {} }",
        "duplicate class accessor `value`",
    );
}

#[test]
fn accepts_overloads_accessors_and_static_instances() {
    parses(
        r#"
class Value {
  value: Int = 0
  static value: Int = 0

  get current(): Int {
    return this.value
  }

  set current(input: Int) {
    this.value = input
  }

  convert(value: String): Int {
    return Int(value)
  }

  convert(value: Int): String {
    return String(value)
  }
}
"#,
    );
}

#[test]
fn rejects_conflicting_interface_members() {
    parse_error_contains(
        "interface Value { field: Int; field: Int }",
        "duplicate interface member `field`",
    );
    parse_error_contains(
        "interface Value { field: Int; field(): void }",
        "duplicate interface member `field`",
    );
    parse_error_contains(
        "interface Value { convert(value: Int): String; convert(value: (Int)): Boolean }",
        "duplicate interface overload `convert`",
    );
    parses("interface Value { convert(value: Int): String; convert(value: String): Int }");
}

#[test]
fn rejects_conflicts_inside_exported_and_nested_declarations() {
    parse_error_contains(
        "export class Value { field: Int; field: Int }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "namespace Nested { export interface Value { field: Int; field: Int } }",
        "duplicate interface member `field`",
    );
}
