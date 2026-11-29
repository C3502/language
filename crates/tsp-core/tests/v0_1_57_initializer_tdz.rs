use tsp::check;

fn assert_contains(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.message.contains(expected)),
        "expected `{expected}` for:\n{source}\ngot {diagnostics:#?}"
    );
}

fn assert_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn parameter_initializers_reject_await_in_async_callables() {
    for source in [
        r#"
import { Promise } from "std/async"

async function run(value: Number = await Promise.resolve(1)): Promise<Number> {
  return value
}
"#,
        r#"
import { Promise } from "std/async"

class Box {
  async run(value: Number = await Promise.resolve(1)): Promise<Number> {
    return value
  }
}
"#,
        r#"
import { Promise } from "std/async"

const run = async (value: Number = await Promise.resolve(1)): Promise<Number> => value
"#,
    ] {
        assert_contains(source, "`await` is only allowed");
    }
}

#[test]
fn parameter_initializers_follow_parameter_tdz_order() {
    assert_contains(
        "function read(value: Number = value): Number { return value }",
        "temporal dead zone",
    );
    assert_contains(
        "function read(value: Number = next, next: Number = 1): Number { return value }",
        "temporal dead zone",
    );
    assert_ok("function read(first: Number = 1, second: Number = first): Number { return second }");
    assert_ok("function read(next: Number = 1, value: Number): Number { return next + value }");
}

#[test]
fn destructuring_initializers_follow_element_tdz_order() {
    assert_contains("const [value = value] = []", "temporal dead zone");
    assert_contains("const [value = next, next = 1] = []", "temporal dead zone");
    assert_ok("const [first = 1, second = first] = []");
    assert_ok("const [first, second] = [1, 2]");
}

#[test]
fn named_class_expression_body_is_in_tdz_during_heritage() {
    assert_contains(
        "const Wrapper = class Inner extends Inner {}",
        "temporal dead zone",
    );
    assert_ok("class Base {}\nconst Wrapper = class Inner extends Base { value = Inner }");
}
