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
        "class Value { field: Number; field: Number }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "class Value { field: Number; field(): void {} }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "class Value { get value(): Number { return 1 } get value(): Number { return 2 } }",
        "duplicate class accessor `value`",
    );
    parse_error_contains(
        "class Value { set value(input: Number) {} set value(input: Number) {} }",
        "duplicate class accessor `value`",
    );
}

#[test]
fn accepts_overloads_accessors_and_static_instances() {
    parses(
        r#"
class Value {
  value: Number = 0
  static value: Number = 0

  get current(): Number {
    return this.value
  }

  set current(input: Number) {
    this.value = input
  }

  convert(value: String): Number {
    return Number(value)
  }

  convert(value: Number): String {
    return String(value)
  }
}
"#,
    );
}

#[test]
fn rejects_conflicting_interface_members() {
    parse_error_contains(
        "interface Value { field: Number; field: Number }",
        "duplicate interface member `field`",
    );
    parse_error_contains(
        "interface Value { field: Number; field(): void }",
        "duplicate interface member `field`",
    );
    parse_error_contains(
        "interface Value { convert(value: Number): String; convert(value: (Number)): Boolean }",
        "duplicate interface overload `convert`",
    );
    parses("interface Value { convert(value: Number): String; convert(value: String): Number }");
}

#[test]
fn rejects_conflicts_inside_exported_and_nested_declarations() {
    parse_error_contains(
        "export class Value { field: Number; field: Number }",
        "duplicate class member `field`",
    );
    parse_error_contains(
        "namespace Nested { export interface Value { field: Number; field: Number } }",
        "duplicate interface member `field`",
    );
}
