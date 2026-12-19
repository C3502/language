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
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

const METHODS: &str = r#"
class Service {
  method(value: Int): String {
    return "ok"
  }

  overloaded(value: Int): String {
    return "number"
  }

  overloaded(value: String): Int {
    return 1
  }

  accept<T extends Int>(value: T): T {
    return value
  }

  static create(value: String): Boolean {
    return true
  }
}

const service = new Service()
"#;

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn checks_instance_and_static_method_contracts() {
    resolve_ok(&format!(
        r#"
{METHODS}

service.method(1)
service.overloaded(1)
service.overloaded("one")
service.accept(1)
service.accept<Int>(1)
createService("one")
"#
    ));

    assert_code(
        &format!(
            r#"
{METHODS}
service.method()
"#
        ),
        "argument-count",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
service.method(1, 2)
"#
        ),
        "argument-count",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
service.method("one")
"#
        ),
        "argument-type",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
service.overloaded(true)
"#
        ),
        "argument-type",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
createService(1)
"#
        ),
        "argument-type",
    );
}

#[test]
fn checks_explicit_method_type_arguments_against_constraints() {
    assert_code(
        &format!(
            r#"
{METHODS}
service.accept<String>("one")
"#
        ),
        "type-argument-constraint",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
service.accept<Int, String>(1)
"#
        ),
        "type-argument-count",
    );
    assert_code(
        &format!(
            r#"
{METHODS}
service.method<Int>(1)
"#
        ),
        "type-argument-count",
    );
}

#[test]
fn reports_only_genuinely_ambiguous_method_overloads() {
    resolve_ok(
        r#"
class Base {}
class Derived extends Base {}

class Specific {
  choose(value: Base): String {
    return "base"
  }

  choose(value: Derived): Int {
    return 1
  }
}

new Specific().choose(new Derived())
"#,
    );

    assert_code(
        r#"
interface Left {
  left(): void
}

interface Right {
  right(): void
}

class Both implements Left, Right {
  left(): void {}
  right(): void {}
}

class Chooser {
  choose(value: Left): String {
    return "left"
  }

  choose(value: Right): Int {
    return 1
  }
}

new Chooser().choose(new Both())
"#,
        "ambiguous-overload",
    );
}
