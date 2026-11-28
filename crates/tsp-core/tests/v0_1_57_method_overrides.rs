use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = tsp::resolve_source(source) {
        panic!(
            "expected resolution to pass:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn assert_resolve_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn detects_equivalent_class_method_overloads() {
    assert_resolve_code(
        r#"
class Service {
  convert<T>(value: T): T {
    return value
  }

  convert<U>(item: U): U {
    return item
  }
}
"#,
        "duplicate-method-overload",
    );

    assert_resolve_code(
        r#"
class Service {
  static convert(value: Number): Number {
    return value
  }

  static convert(value: Number): String {
    return "value"
  }
}
"#,
        "duplicate-method-overload",
    );

    assert_resolve_code(
        r#"
class Service {
  convert<T extends Number>(value: Array<T>): void {}
  convert<U extends Number>(value: Array<U>): void {}
}
"#,
        "duplicate-method-overload",
    );
}

#[test]
fn keeps_distinct_method_overloads() {
    resolve_ok(
        r#"
class Service {
  convert(value?: Number): void {}
  convert(value: Number): void {}

  collect(...values: Number[]): void {}
  collect(values: Number[]): void {}

  parse<T>(value: T): T {
    return value
  }

  parse<T, U>(value: T): T {
    return value
  }

  constrained<T extends Number>(value: T): void {}
  constrained<U extends String>(value: U): void {}

  static convert(value: Number): Number {
    return value
  }

  convert(value: String): String {
    return value
  }
}
"#,
    );
}

#[test]
fn accepts_compatible_override_contracts() {
    resolve_ok(
        r#"
import { Union } from "std"

class Animal {
  name: String = ""
}

class Dog extends Animal {}

class Base {
  value: Number = 1
  optional?: Number
  readonly fixed: Number = 1
  pet: Animal = new Animal()

  run(value: Number): Animal {
    return new Animal()
  }

  protected convert(value: String): Number {
    return 1
  }

  map<T>(value: T): T {
    return value
  }
}

class Derived extends Base {
  override value: Number = 2
  override optional: Number = 1
  override fixed: Number = 2
  override pet: Dog = new Dog()
  override run(value: Union<Number, String>): Dog {
    return new Dog()
  }
  override convert(value: String): Number {
    return 2
  }
  override map<U>(value: U): U {
    return value
  }
}
"#,
    );
}

#[test]
fn rejects_incompatible_override_members() {
    assert_resolve_code(
        r#"
class Base {
  run(): void {}
}

class Derived extends Base {
  override run: Number = 1
}
"#,
        "override-member-kind",
    );

    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override value(): void {}
}
"#,
        "override-member-kind",
    );

    assert_resolve_code(
        r#"
class Base {
  public run(): void {}
}

class Derived extends Base {
  override protected run(): void {}
}
"#,
        "override-access-tightened",
    );

    assert_resolve_code(
        r#"
class Base {
  protected run(): void {}
}

class Derived extends Base {
  override private run(): void {}
}
"#,
        "override-access-tightened",
    );
}

#[test]
fn rejects_incompatible_override_properties_and_methods() {
    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override value: String = "value"
}
"#,
        "override-property-type",
    );

    assert_resolve_code(
        r#"
class Base {
  static value: Number = 1
}

class Derived extends Base {
  override static value: String = "value"
}
"#,
        "override-property-type",
    );

    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override value?: Number
}
"#,
        "override-property-optionality",
    );

    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override readonly value: Number = 2
}
"#,
        "override-property-readonly",
    );

    assert_resolve_code(
        r#"
class Base {
  run(value: Number): Number {
    return value
  }
}

class Derived extends Base {
  override run(value: String): Number {
    return 1
  }
}
"#,
        "override-method-signature",
    );

    assert_resolve_code(
        r#"
class Base {
  run(): Number {
    return 1
  }
}

class Derived extends Base {
  override run(): String {
    return "value"
  }
}
"#,
        "override-method-signature",
    );
}

#[test]
fn rejects_incompatible_override_generics() {
    assert_resolve_code(
        r#"
class Base {
  convert<T extends Number>(value: T): T {
    return value
  }
}

class Derived extends Base {
  override convert<U extends String>(value: U): U {
    return value
  }
}
"#,
        "override-generic-signature",
    );

    assert_resolve_code(
        r#"
class Base {
  convert<T>(value: T): T {
    return value
  }
}

class Derived extends Base {
  override convert<U, V>(value: U): U {
    return value
  }
}
"#,
        "override-generic-signature",
    );
}
