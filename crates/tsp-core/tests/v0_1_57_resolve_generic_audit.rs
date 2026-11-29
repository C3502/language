use tsp::check;

fn diagnostics(source: &str) -> Vec<tsp::Diagnostic> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic)
        .collect()
}

fn assert_ok(name: &str, source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "{name} should pass:\n{source}\n{diagnostics:#?}"
    );
}

fn assert_mismatch(name: &str, source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.code.as_deref(),
                Some("initializer-type-mismatch" | "implements-member-type" | "argument-type")
            )
        }),
        "{name} should fail type checking:\n{source}\n{diagnostics:#?}"
    );
}

fn assert_diagnostic_code(name: &str, source: &str, code: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
        "{name} should report `{code}`:\n{source}\n{diagnostics:#?}"
    );
}

fn assert_heritage_rejected(name: &str, source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic
                .message
                .contains("circular inheritance involving")
                || diagnostic.message.contains("temporal dead zone")
        }),
        "{name} should fail heritage checking:\n{source}\n{diagnostics:#?}"
    );
}

#[test]
fn generic_function_signature_relations_are_not_erased() {
    assert_mismatch(
        "generic return relation",
        r#"
interface Identity {
  <T>(value: T): T
}

function bad<T>(value: T): Number {
  return 1
}

const id: Identity = bad
"#,
    );

    assert_mismatch(
        "generic parameter relation",
        r#"
interface Identity {
  <T>(value: T): T
}

function bad<T>(value: Number): T {
  return 1 as unknown as T
}

const id: Identity = bad
"#,
    );
}

#[test]
fn callable_return_checks_generic_arguments() {
    assert_mismatch(
        "generic interface return covariance",
        r#"
interface Box<T> {
  readonly value: T
}

interface StringBox extends Box<String> {}
interface Producer {
  (): Box<Number>
}

function produce(): StringBox {
  return [] as unknown as StringBox
}

const producer: Producer = produce
"#,
    );
}

#[test]
fn inherited_generic_methods_keep_their_own_type_parameters() {
    assert_ok(
        "inherited method own generic parameter",
        r#"
class Base<T> {
  method<T>(value: T): T {
    return value
  }
}

class Derived extends Base<String> {}

type Method = Derived["method"]
const method: Method = new Derived().method
const value: Number = method(1)
"#,
    );
}

#[test]
fn class_expression_heritage_is_validated_like_class_declarations() {
    assert_diagnostic_code(
        "class expression extends interface",
        r#"
interface Shape {}
const Value = class extends Shape {}
"#,
        "class-extends-interface",
    );
}

#[test]
fn parenthesized_class_expression_self_heritage_is_rejected() {
    assert_heritage_rejected(
        "parenthesized class expression self heritage",
        r#"
const Value = class Loop extends (Loop) {}
"#,
    );
}

#[test]
fn namespace_members_merge_independent_of_declaration_order() {
    assert_ok(
        "namespace then class",
        r#"
namespace Outer {
  export namespace M {}
  export class M {
    static value: Number = 1
  }
}

const value: Number = Outer.M.value
"#,
    );
}
