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
