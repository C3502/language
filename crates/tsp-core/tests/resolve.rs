use tsp::resolve_source;

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn resolve_error_messages(source: &str) -> Vec<String> {
    let diagnostics = resolve_source(source).expect_err("expected name resolution to fail");
    diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let messages = resolve_error_messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn hoists_function_declarations_within_their_block() {
    resolve_ok(
        r#"
callLater()

function callLater(): Number {
  return helper()
}

function helper(): Number {
  return 1
}
"#,
    );
}

#[test]
fn allows_overload_declarations_to_share_a_name() {
    resolve_ok(
        r#"
function convert(value: String): Number {
  return Number(value)
}

function convert(value: Number): String {
  return String(value)
}
"#,
    );
}

#[test]
fn supports_block_scoped_shadowing() {
    resolve_ok(
        r#"
let value = 1

{
  let value = 2
  value = value + 1
}

value = 2
"#,
    );
}

#[test]
fn reports_undefined_names() {
    assert_resolve_error_contains("missing", "cannot find name `missing`");
    assert_resolve_error_contains(
        "function read(): Number { return missing }",
        "cannot find name `missing`",
    );
}

#[test]
fn reports_duplicate_bindings() {
    assert_resolve_error_contains(
        "let value = 1\nconst value = 2",
        "duplicate binding `value`",
    );
}

#[test]
fn rejects_assignment_to_const_bindings() {
    let messages = resolve_error_messages(
        r#"
const value = 1
value = 2

function update(): void {
  value = 3
}
"#,
    );

    assert_eq!(
        messages
            .iter()
            .filter(|message| **message == "cannot assign to `value`")
            .count(),
        2
    );
}

#[test]
fn rejects_immutable_targets_inside_destructuring_assignments() {
    assert_resolve_error_contains(
        "const value = 1;\n[value] = [2]",
        "cannot assign to `value`",
    );
    assert_resolve_error_contains(
        "const [value] = [1];\n[value] = [2]",
        "cannot assign to `value`",
    );
    assert_resolve_error_contains(
        r#"
class Box {
  readonly value: Number = 1
}
const box = new Box();
[box.value] = [2]
"#,
        "cannot assign to readonly field",
    );

    resolve_ok(
        r#"
import { Array } from "std/collections"
let value = 1
let rest: Array<Number> = [];
[value, ...rest] = [2, 3]
"#,
    );
}

#[test]
fn rejects_updates_to_const_bindings() {
    assert_resolve_error_contains("const value = 1\nvalue++", "cannot assign to `value`");
    assert_resolve_error_contains("const value = 1\n++value", "cannot assign to `value`");
    resolve_ok(
        r#"
let value = 1
value++
++value
"#,
    );
}

#[test]
fn allows_parameter_reassignment() {
    resolve_ok(
        r#"
function increment(value: Number): Number {
  value = value + 1
  return value
}
"#,
    );
}

#[test]
fn resolves_all_conditional_expression_branches() {
    resolve_ok(
        r#"
const value = 1
const selected = value > 0 ? value : -value
"#,
    );

    assert_resolve_error_contains(
        "const selected = true ? 1 : missing",
        "cannot find name `missing`",
    );
}

#[test]
fn enforces_await_context_inside_arrow_functions() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
const load = async () => await Promise.resolve(1)
"#,
    );

    assert_resolve_error_contains(
        r#"
import { Promise } from "std/async"
const load = () => await Promise.resolve(1)
"#,
        "`await` is only allowed",
    );
}

#[test]
fn reports_return_and_this_outside_allowed_contexts() {
    assert_resolve_error_contains("return", "`return` is only allowed");
    assert_resolve_error_contains("this", "`this` is only available");
}

#[test]
fn allows_this_in_methods_and_capturing_arrows() {
    resolve_ok(
        r#"
class Box {
  value: Number = 1

  read(): Number {
    const readValue = () => this.value
    return readValue()
  }
}
"#,
    );

    assert_resolve_error_contains(
        r#"
class Box {
  read(): Number {
    function readValue(): Number {
      return this.value
    }

    return readValue()
  }
}
"#,
        "`this` is only available",
    );
}

#[test]
fn resolves_named_class_expressions_inside_their_own_scope() {
    resolve_ok(
        r#"
const Box = class NamedBox {
  static create(): NamedBox {
    return new NamedBox()
  }
}
"#,
    );

    assert_resolve_error_contains(
        "const Box = class NamedBox {}\nNamedBox",
        "cannot find name `NamedBox`",
    );
}

#[test]
fn resolves_anonymous_default_declarations_without_binding_empty_names() {
    resolve_ok("export default function () {}");
    resolve_ok("export default class {}");
}

#[test]
fn enforces_await_context() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

await Promise.resolve(1)

async function load(): Promise<Number> {
  return await Promise.resolve(1)
}
"#,
    );

    assert_resolve_error_contains(
        r#"
import { Promise } from "std/async"
function load(): Number { return await Promise.resolve(1) }
"#,
        "`await` is only allowed",
    );
}

#[test]
fn validates_parameter_order_and_rest_position() {
    assert_resolve_error_contains(
        "function read(first?: Number, second: Number): Number { return 1 }",
        "a required parameter cannot follow an optional parameter",
    );
    assert_resolve_error_contains(
        "function read(...values: Number[], extra: Number): Number { return 1 }",
        "a rest parameter must be the last parameter",
    );
}

#[test]
fn requires_const_initializers() {
    assert_resolve_error_contains(
        "const value: Number",
        "`const` declarations require an initializer",
    );
}

#[test]
fn resolves_value_imports_and_exports() {
    resolve_ok(
        r#"
import { User as Person, type Account } from "./models"

Person
export { Person }
"#,
    );

    assert_resolve_error_contains(
        r#"
import type { Account } from "./models"
Account
"#,
        "cannot find name `Account`",
    );
    assert_resolve_error_contains("export { missing }", "cannot find exported name `missing`");
}
