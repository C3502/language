use tsp::parse;

fn parse_error_messages(source: &str) -> Vec<String> {
    parse(source)
        .expect_err("expected source to be rejected")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_error_contains(source: &str, expected: &str) {
    let messages = parse_error_messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn rejects_duplicate_type_parameters() {
    assert_error_contains(
        "interface Box<T, T> { return T }",
        "duplicate type parameter `T`",
    );
    assert_error_contains(
        "type Pair<T, U, T> = [T, U]",
        "duplicate type parameter `T`",
    );
    assert_error_contains(
        "function copy<T, T>(value: T): T { return value }",
        "duplicate type parameter `T`",
    );
}

#[test]
fn rejects_duplicate_inherited_types() {
    assert_error_contains(
        "interface Combined extends First, First {}",
        "duplicate inherited type `First` in `Combined`",
    );
    assert_error_contains(
        "class Combined implements First, First {}",
        "duplicate inherited type `First` in `Combined`",
    );
}

#[test]
fn rejects_circular_class_and_interface_inheritance() {
    assert_error_contains("class A extends A {}", "circular inheritance involving `A`");
    assert_error_contains(
        "class A extends B {}\nclass B extends A {}",
        "circular inheritance involving",
    );
    assert_error_contains(
        "interface A extends B {}\ninterface B extends A {}",
        "circular inheritance involving",
    );
    assert_error_contains(
        "namespace Models {\n  export interface A extends B {}\n  export interface B extends A {}\n}",
        "circular inheritance involving",
    );
}

#[test]
fn accepts_non_circular_inheritance() {
    parse(
        r#"
interface Root {}
interface Child extends Root {}
class Base implements Root {}
class Derived extends Base implements Child {}

interface A {}
interface ShadowsParameter<A> extends A {}
"#,
    )
    .expect("acyclic inheritance should parse");
}

#[test]
fn rejects_kind_mismatched_extends() {
    let diagnostics = parse(
        r#"
class Base {}
interface Bad extends Base {}
"#,
    )
    .expect_err("an interface must not extend a class");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("interface-extends-class"))
        .expect("expected interface-extends-class");
    assert!(
        diagnostic
            .message
            .contains("interface `Bad` cannot extend class `Base`"),
        "{diagnostic:?}"
    );

    let diagnostics = parse(
        r#"
interface Shape {}
class Bad extends Shape {}
"#,
    )
    .expect_err("a class must not extend an interface");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("class-extends-interface"))
        .expect("expected class-extends-interface");
    assert!(
        diagnostic
            .message
            .contains("class `Bad` cannot extend interface `Shape`"),
        "{diagnostic:?}"
    );
}

#[test]
fn checks_kind_mismatched_extends_in_namespaces() {
    let diagnostics = parse(
        r#"
namespace Models {
  class Base {}
  interface Bad extends Base {}
}
"#,
    )
    .expect_err("nested interfaces must not extend classes");

    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("interface-extends-class")),
        "{diagnostics:?}"
    );
}

#[test]
fn skips_unknown_or_parameterized_extends_targets() {
    parse(
        r#"
interface Local extends ExternalInterface {}
class LocalClass extends ExternalClass {}
interface ShadowsParameter<Parent> extends Parent {}
class AlsoSkipsParameter<Parent> extends Parent {}
"#,
    )
    .expect("unknown and type-parameter heritage must be accepted");
}
