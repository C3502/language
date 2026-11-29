use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn exposes_interface_default_methods_on_implementing_classes() {
    resolve_ok(
        r#"
interface Equatable<Operand> {
  equals(operand: Operand): Boolean

  notEquals(operand: Operand): Boolean {
    return !this.equals(operand)
  }
}

class User implements Equatable<User> {
  constructor(public id: Number) {}

  equals(operand: User): Boolean {
    return this.id == operand.id
  }
}

const first = new User(1)
const second = new User(2)
const different: Boolean = first.notEquals(second)
"#,
    );
}

#[test]
fn inherits_default_methods_through_interface_extends() {
    resolve_ok(
        r#"
interface Base<T> {
  accept(value: T): Boolean {
    return true
  }
}

interface Child<T> extends Base<T> {}

class Value implements Child<Number> {}

const accepted: Boolean = new Value().accept(1)
"#,
    );
}

#[test]
fn class_methods_override_interface_defaults() {
    resolve_ok(
        r#"
interface Defaulted {
  value(): Number {
    return 1
  }
}

class Custom implements Defaulted {
  value(): Number {
    return 2
  }
}

const value: Number = new Custom().value()
"#,
    );
}

#[test]
fn merges_distinct_default_method_overloads() {
    resolve_ok(
        r#"
interface NumberFormatter {
  format(value: Number): String {
    return String(value)
  }
}

interface StringFormatter {
  format(value: String): String {
    return value
  }
}

class Combined implements NumberFormatter, StringFormatter {}

const number: String = new Combined().format(1)
const string: String = new Combined().format("value")
"#,
    );
}

#[test]
fn requires_class_implementation_for_conflicting_default_methods() {
    assert_code(
        r#"
interface Left {
  value(): Number {
    return 1
  }
}

interface Right {
  value(): Number {
    return 2
  }
}

class Combined implements Left, Right {}
"#,
        "implements-default-method-conflict",
    );

    resolve_ok(
        r#"
interface Left {
  value(): Number {
    return 1
  }
}

interface Right {
  value(): Number {
    return 2
  }
}

class Combined implements Left, Right {
  value(): Number {
    return 3
  }
}

const value: Number = new Combined().value()
"#,
    );
}

#[test]
fn deduplicates_the_same_default_method_reached_through_a_diamond() {
    resolve_ok(
        r#"
interface Base<T> {
  format(value: T): String {
    return String(value)
  }
}

interface Left extends Base<Number> {}
interface Right extends Base<Number> {}

class Combined implements Left, Right {}

const formatted: String = new Combined().format(1)
"#,
    );
}
