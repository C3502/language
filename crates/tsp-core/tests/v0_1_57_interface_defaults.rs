use tsp::check;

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
