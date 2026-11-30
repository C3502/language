use tsp::ast::*;
use tsp::{parse, resolve_source};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn parse_error_message(source: &str) -> String {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>()
        .join("\n")
}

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
    resolve_source(source)
        .expect_err("expected name resolution to fail")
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
fn parses_loops_and_loop_control() {
    let source_file = parse_ok(
        r#"
function run(items: Number[]): void {
  let total = 0

  while (total < 10) {
    total = total + 1
    if (total == 2) {
      continue
    }
  }

  do {
    total = total - 1
  } while (total > 5)

  for (let index = 0; index < 3; index = index + 1) {
    if (index == 1) {
      break
    }
  }

  for (const value of items) {
    total = total + value
  }

  for (const key in items) {
    total = total + 1
  }
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    assert!(matches!(
        function.body.statements[1].kind,
        StatementKind::While(_)
    ));
    assert!(matches!(
        function.body.statements[2].kind,
        StatementKind::DoWhile(_)
    ));

    let StatementKind::For(for_statement) = &function.body.statements[3].kind else {
        panic!("expected a classic for loop");
    };
    assert!(matches!(
        for_statement.initializer,
        Some(ForInitializer::Variable(_))
    ));

    let StatementKind::ForOf(for_of) = &function.body.statements[4].kind else {
        panic!("expected a for...of loop");
    };
    assert!(!for_of.is_await);
    assert!(matches!(for_of.binding, ForEachBinding::Variable(_)));

    let StatementKind::ForIn(for_in) = &function.body.statements[5].kind else {
        panic!("expected a for...in loop");
    };
    assert!(matches!(for_in.binding, ForEachBinding::Variable(_)));
}

#[test]
fn parses_for_await_of() {
    let source_file = parse_ok(
        r#"
async function run(items: Promise<Number>[]): Promise<void> {
  for await (const value of items) {
    value
  }
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    let StatementKind::ForOf(for_of) = &function.body.statements[0].kind else {
        panic!("expected a for...of loop");
    };
    assert!(for_of.is_await);
}

#[test]
fn parses_try_catch_and_finally() {
    let source_file = parse_ok(
        r#"
function run(): Number {
  try {
    execute()
  } catch (error: Error) {
    return 1
  } catch (fallback) {
    return 2
  } catch {
    return 3
  } finally {
    cleanup()
  }
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    let StatementKind::Try(try_statement) = &function.body.statements[0].kind else {
        panic!("expected a try statement");
    };
    assert_eq!(try_statement.catch_clauses.len(), 3);
    assert!(try_statement.catch_clauses[0].parameter.is_some());
    assert!(try_statement.catch_clauses[2].parameter.is_none());
    assert!(try_statement.finally_body.is_some());
}

#[test]
fn parses_using_and_await_using() {
    let source_file = parse_ok(
        r#"
async function run(): Promise<void> {
  using first = Number("1"), second: Number = Number("2")
  await using resource = Promise.resolve(1)
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    let StatementKind::Using(using_statement) = &function.body.statements[0].kind else {
        panic!("expected a using statement");
    };
    assert!(!using_statement.is_await);
    assert_eq!(using_statement.declarations.len(), 2);

    let StatementKind::Using(await_using) = &function.body.statements[1].kind else {
        panic!("expected an await using statement");
    };
    assert!(await_using.is_await);
}

#[test]
fn rejects_invalid_exception_and_resource_syntax() {
    assert!(parse_error_message("throw Error(\"boom\")")
        .contains("expected an expression, found `throw`"));
    assert!(parse_error_message("try {}").contains("expected `catch` or `finally`"));
    assert_eq!(
        parse_error_message("try {} catch () {}"),
        "expected a pattern"
    );
    assert_eq!(
        parse_error_message("try {} catch (_) {}"),
        "expected a binding, type pattern, or `||` alternative in `catch`"
    );
    assert!(parse_error_message("using value").contains("must be initialized"));
}

#[test]
fn enforces_loop_control_contexts() {
    assert_resolve_error_contains("break", "`break` is only allowed");
    assert_resolve_error_contains("continue", "`continue` is only allowed");
    resolve_ok("while (true) { break }");
    resolve_ok("do { continue } while (false)");
    assert_resolve_error_contains(
        r#"
while (true) {
  function inner(): void {
    break
  }
}
"#,
        "`break` is only allowed",
    );
}

#[test]
fn resolves_for_bindings_and_enforces_immutability() {
    resolve_ok(
        r#"
const values = [1, 2]
for (const value of values) {
  value
}
for (let index in values) {
  index
}
"#,
    );

    assert_resolve_error_contains(
        "for (const value of [1]) { value = 2 }",
        "cannot assign to `value`",
    );
    assert_resolve_error_contains(
        "for (let value = 1 of [1]) {}",
        "cannot have an initializer",
    );
    assert_resolve_error_contains(
        "function run(): void { for await (const value of [1]) {} }",
        "`for await` is only allowed",
    );
    resolve_ok(
        r#"
import { Promise } from "std/async"
async function run(): Promise<void> { for await (const value of [1]) {} }
"#,
    );

    assert_resolve_error_contains(
        "const values = [1, 2, 3]\nfor (1 + 2 of values) {}",
        "invalid assignment target",
    );
    assert_resolve_error_contains(
        r#"
class Box {}
function call(): Number { return 1 }
const object = new Box()
for (call() in object) {}
"#,
        "invalid assignment target",
    );
}

#[test]
fn rejects_for_each_declaration_initializers_during_parsing() {
    for source in [
        "for (let value = 1 of [1]) {}",
        "for (const value = 1 of [1]) {}",
        "for (let key = 1 in object) {}",
        "for (const key = 1 in object) {}",
    ] {
        let message = parse_error_message(source);
        assert!(
            message.contains("cannot have an initializer"),
            "expected an initializer diagnostic for `{source}`, got: {message}"
        );
    }
}

#[test]
fn resolves_try_scopes_and_requires_a_trailing_catch_all() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

try {
  await Promise.reject(new Error())
} catch (error: Error) {
  error
} finally {
  Number("1")
}
"#,
    );

    assert_resolve_error_contains(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

try {
  await Promise.reject(new Error())
} catch (error) {
  error = Error("other")
}
"#,
        "cannot assign to `error`",
    );
    assert_resolve_error_contains(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

try {
  await Promise.reject(new Error())
} catch {
  Number("2")
} catch (error) {
  Number("3")
}
"#,
        "must be the last catch clause",
    );
}

#[test]
fn resolves_resource_bindings_and_await_using_context() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

class SyncResource {
  dispose(): void {}
}

class AsyncResource {
  dispose(): Promise<void> {
    return Promise.resolve()
  }
}

using resource = new SyncResource()
await using asyncResource = new AsyncResource()
"#,
    );

    assert_resolve_error_contains(
        "using resource = Number(\"1\")\nresource = Number(\"2\")",
        "cannot assign to `resource`",
    );
    assert_resolve_error_contains(
        "class Resource { dispose(): void {} }\nfunction run(): void { await using resource = new Resource() }",
        "`await using` is only allowed",
    );
    assert_resolve_error_contains(
        "using resource = Number(\"1\")",
        "using resource type `Number`",
    );
}
