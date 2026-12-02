use tsp::ast::*;
use tsp::parse;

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

fn parse_error_messages(source: &str) -> Vec<String> {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_parse_error_contains(source: &str, expected: &str) {
    let messages = parse_error_messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn enforces_enum_form_separation() {
    assert_parse_error_contains("enum Broken { A, B(value: Number) }", "cannot be mixed");
    assert_parse_error_contains("enum Broken { A = 0, B(value: Number) }", "cannot be mixed");

    parse_ok("enum Constant { A, B = 0, C = \"value\" }");
}

#[test]
fn enforces_a_single_default_export_per_module() {
    assert_parse_error_contains(
        "export default function load(): void {}\nexport default class Loader {}",
        "at most one `export default`",
    );
    assert_parse_error_contains(
        "export default 1\nexport default 2",
        "at most one `export default`",
    );

    parse_ok("export default function load(): void {}\nexport { load }");
}

#[test]
fn enforces_interface_forms_and_member_constraints() {
    assert_parse_error_contains(
        "interface Broken { (): Number; value: Number }",
        "function signature interfaces may only contain call signatures",
    );
    assert_parse_error_contains(
        "interface Broken { new (): Broken; (): Broken }",
        "function signature and constructor signature interfaces cannot be mixed",
    );
    assert_parse_error_contains(
        "interface Broken { return Number; value: Number }",
        "type calculation interfaces may only contain local `type` aliases and `return <Type>` members",
    );
    assert_parse_error_contains(
        "import { Transparent } from \"std\"\n@Transparent interface Broken { value: Number }",
        "must have an empty body",
    );
    assert_parse_error_contains(
        "import { Transparent } from \"std\"\n@Transparent class Broken {}",
        "only allowed on interface declarations",
    );
    assert_parse_error_contains(
        "interface Broken { private value: Number }",
        "cannot use access, static, or abstract modifiers",
    );
    assert_parse_error_contains(
        "interface Broken { readonly method(): void }",
        "`readonly` is only valid on interface fields",
    );
    assert_parse_error_contains(
        "interface Broken { new (): Broken; create(): Broken { return this } }",
        "may only declare static-side member contracts",
    );

    parse_ok(
        r#"
import { Transparent } from "std"

interface Callback {
  (value: Number): String
}

interface Constructor<T> {
  new (value: Number): T
  readonly prototype: T
}

interface Identity<T> {
  return T
}

@Transparent
interface Both<A, B> extends A, B {}
"#,
    );
}

#[test]
fn rejects_inline_function_types_in_interfaces_and_type_match_patterns() {
    for (source, token) in [
        ("interface Broken { callback: () => void }", ")"),
        ("interface Broken<T extends () => void> {}", ")"),
        (
            "interface Broken { method(callback: (value: Number) => String): void }",
            ":",
        ),
        ("interface Broken { method(): () => void }", ")"),
        ("interface Broken { return () => void }", ")"),
        ("interface Broken { callback: <T>(x: T) => T }", "<"),
        ("interface Broken { callback: new () => T }", "new"),
        ("interface Broken { field: `value-${() => T}` }", ")"),
        (
            "type Bad<T> = match (T) { Array<() => String> => never }",
            ")",
        ),
        ("type Bad<T> = match (T) { { (): String } => never }", "("),
        ("type Bad<T> = match (T) { { <U>(x: U): U } => never }", "<"),
        ("type Bad<T> = match (T) { new () => T => never }", "new"),
        ("type Bad<T> = match (T) { { new (): T } => never }", "("),
        (
            "match (input) { (f: { (): String }) => f, _ => input }",
            "(",
        ),
        ("match (input) { (f: () => String) => f, _ => input }", ")"),
        ("try {} catch (f: { new (): Box }) {}", "("),
    ] {
        let errors = tsp::parse_syntax(source).expect_err(source);
        let [error] = errors.as_slice() else {
            panic!("{source}: {errors:?}")
        };
        assert_eq!(error.code, None, "{source}");
        assert!(error.message.starts_with("expected "), "{source}: {error}");
        assert_eq!(&source[error.span.start..error.span.end], token, "{source}");
    }

    parse_ok(
        r#"
interface Callable<P, R> {
  (...args: P): R
}
interface Factory<R> { new (): R }
type Instance<F> = match (F) { Factory<infer R> => R, _ => never }

interface Methods {
  const: String
  let(value: Number): Number
  apply(value: Number): Number { return (x => x)(value) }
}
type Grouped<T> = match (T) { (String) => () => Number, _ => T }
function createCounter(): () => Number { return () => 1 }
const matched = match (input) { (f: Callable<[], Number>) => f(), _ => 0 }

function valid<T>(): match (T) {
  Callable<infer P, infer R> => R,
  _ => T,
} {
  return value
}
"#,
    );
}

#[test]
fn restricts_catch_patterns_and_match_object_patterns() {
    for source in [
        "try {} catch (200) {}",
        "try {} catch ([value]) {}",
        "try {} catch (Result.Ok(value)) {}",
        "try {} catch (NaN) {}",
        "try {} catch ({ error }) {}",
    ] {
        assert!(
            parse(source).is_err(),
            "expected the invalid catch pattern to be rejected: {source}"
        );
    }

    assert_parse_error_contains(
        "const value = match (input) { { name } => name, _ => 0 }",
        "expected a pattern",
    );

    parse_ok(
        r#"
try {
  execute()
} catch (error: IOError) {
  handle(error)
} catch ((error: ParseError) || (error: TypeError)) if (recoverable) {
  handle(error)
} catch (fallback) {
  handle(fallback)
} catch {
  cleanup()
}
"#,
    );
}

#[test]
fn enforces_array_rest_positions_in_match_patterns() {
    assert_parse_error_contains(
        "const value = match (input) { [first, ...rest, last] => first, _ => 0 }",
        "rest pattern must be last",
    );
    assert_parse_error_contains(
        "const value = match (input) { ...[first, last] => first, _ => 0 }",
        "only allowed inside array patterns",
    );
}

#[test]
fn enforces_generator_yield_contexts() {
    assert_parse_error_contains("const value = yield 1", "only allowed in a generator");
    assert_parse_error_contains(
        "function run(): void { yield 1 }",
        "only allowed in a generator",
    );
    assert_parse_error_contains(
        "function run(): void { const callback = () => yield 1 }",
        "only allowed in a generator",
    );
    assert_parse_error_contains(
        "function* run(): void { yield match (value) { _ => { yield* [1] } } }",
        "`yield*` is not allowed in a match branch",
    );
    assert_parse_error_contains(
        "function* run(): void { match (value) { _ => { function inner(): void { yield 1 } } } }",
        "only allowed in a generator",
    );

    parse_ok(
        r#"
function* run(): void {
  yield 1
  yield* [2, 3]
  yield match (value) {
    _ => {
      yield 4
      function* nested(): void {
        yield* [5]
      }
    },
  }
}
"#,
    );
}

#[test]
fn rejects_await_forms_owned_by_trailing_closures() {
    for source in [
        "execute { await load() }",
        "execute { await using resource = load() }",
        "execute { for await (const value of values) {} }",
    ] {
        assert_parse_error_contains(source, "not allowed in a trailing closure");
    }

    parse_ok(
        r#"
execute { load() }
execute {
  const loadLater = async () => await load()
  loadLater()
}
"#,
    );
    parse_ok(
        r#"
execute {
  const loadLater = async () => {
    await load()
  }
  loadLater()
}
"#,
    );
}

#[test]
fn allows_at_most_one_trailing_closure_per_call() {
    assert_parse_error_contains("execute {}{}", "at most one trailing closure");
    assert_parse_error_contains("new Widget {}{}", "at most one trailing closure");

    parse_ok(
        r#"
build {}
  .configure {}
execute {}() {}
"#,
    );
}

#[test]
fn enforces_anonymous_declaration_and_generator_expression_rules() {
    assert_parse_error_contains("function () {}", "function declarations require a name");
    assert_parse_error_contains("class {}", "class declarations require a name");
    assert_parse_error_contains(
        "const generator = function* named() { yield 1 }",
        "expected `(` before parameters, found `named`",
    );

    parse_ok("export default function () {}");
    parse_ok("export default async function* () {}");
    parse_ok("export default class {}");
    parse_ok("export default abstract class {}");
    parse_ok("const generator = function* () { yield 1 }");
}

#[test]
fn enforces_annotation_declaration_shape_and_parses_spread_arguments() {
    assert_parse_error_contains(
        "annotation Broken { constructor() {} constructor() {} }",
        "at most one constructor",
    );
    assert_parse_error_contains(
        "annotation Broken { constructor() { run() } }",
        "must have an empty body",
    );
    assert_parse_error_contains(
        "annotation Broken { value: Number }",
        "may only contain a constructor",
    );
    assert_parse_error_contains(
        "annotation Broken { run(): void }",
        "may only contain a constructor",
    );

    let source_file = parse_ok(
        r#"
annotation Version {
  constructor(public value: BigInt, ...rest: BigInt[]) {}
}

@Version(1n, ...[2n, 3n])
function versioned(): void {}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[1].kind else {
        panic!("expected a function");
    };
    assert!(matches!(
        function.annotations[0].arguments[1],
        AnnotationArgument::Spread(_)
    ));

    assert_parse_error_contains(
        "@Throws(ParseError) function parse(): void {}",
        "unknown annotation or macro `@Throws`",
    );
}

#[test]
fn parses_bigint_contextual_identifiers_for_in_and_semicolon_state() {
    let source_file = parse_ok(
        r#"
type()
type.field

const value = 123n
const literalType: 123n = value
for (key in object) {
  key
}

const result = match (value) {
  123n => true,
  _ => false,
}

function inspect(): void {
  value
  value;
}
"#,
    );

    assert!(matches!(
        &source_file.statements[0].kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Call { callee, .. },
                ..
            },
            ..
        }) if matches!(
            callee.kind,
            ExpressionKind::Identifier(ref identifier) if identifier.name == "type"
        )
    ));

    let StatementKind::Variable(bigint) = &source_file.statements[2].kind else {
        panic!("expected a BigInt variable");
    };
    assert!(matches!(
        bigint.declarations[0].initializer.as_ref().map(|value| &value.kind),
        Some(ExpressionKind::BigIntLiteral(value)) if value == "123n"
    ));

    let StatementKind::Variable(literal_type) = &source_file.statements[3].kind else {
        panic!("expected a BigInt literal type");
    };
    assert!(matches!(
        literal_type.declarations[0].type_node.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Literal(TypeLiteral::BigInt(value))) if value == "123n"
    ));

    let StatementKind::ForIn(for_in) = &source_file.statements[4].kind else {
        panic!("expected a for...in statement");
    };
    assert!(matches!(for_in.binding, ForEachBinding::Expression(_)));

    let StatementKind::Function(function) = &source_file.statements[6].kind else {
        panic!("expected a function");
    };
    let StatementKind::Expression(without_semicolon) = &function.body.statements[0].kind else {
        panic!("expected a bare expression statement");
    };
    let StatementKind::Expression(with_semicolon) = &function.body.statements[1].kind else {
        panic!("expected a semicolon-terminated expression statement");
    };
    assert!(!without_semicolon.has_semicolon);
    assert!(with_semicolon.has_semicolon);

    assert_parse_error_contains(
        "const found = \"value\" in object",
        "expected `;` or a line break, found `in`",
    );
}

#[test]
fn preserves_type_only_export_star_information() {
    let source_file = parse_ok("export type * as Types from \"./types\"");
    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an export");
    };
    assert!(matches!(
        export.kind,
        ExportKind::All {
            is_type_only: true,
            namespace: Some(ref namespace),
            ..
        } if namespace
            .as_identifier()
            .is_some_and(|identifier| identifier.name == "Types")
    ));
}

#[test]
fn parses_class_expressions_and_type_comparisons() {
    let source_file = parse_ok(
        r#"
const Anonymous = class {
  value: Number = 1
}

const Named = class Box<T> extends Base<T> implements Entity<T> {
  constructor(public value: T) {}
}

const Abstract = abstract class {
  abstract run(): void
}

interface Assignable<A, B> {
  return A instanceof B
}

interface Equivalent<A, B> {
  return A == B
}

interface Concrete<A, B> {
  return match (A) {
    _ if (A instanceof B) => true,
    _ => false,
  }
}
"#,
    );

    let StatementKind::Variable(anonymous) = &source_file.statements[0].kind else {
        panic!("expected an anonymous class expression");
    };
    assert!(matches!(
        anonymous.declarations[0].initializer.as_ref().map(|value| &value.kind),
        Some(ExpressionKind::Class(class)) if class.name.is_none()
    ));

    let StatementKind::Variable(named) = &source_file.statements[1].kind else {
        panic!("expected a named class expression");
    };
    assert!(matches!(
        named.declarations[0].initializer.as_ref().map(|value| &value.kind),
        Some(ExpressionKind::Class(class))
            if class.name.as_ref().is_some_and(|name| name.name == "Box")
    ));

    let StatementKind::Interface(assignable) = &source_file.statements[3].kind else {
        panic!("expected a type calculation interface");
    };
    let InterfaceMemberKind::Return(return_type) = &assignable.members[0].kind else {
        panic!("expected a type return");
    };
    assert!(matches!(
        return_type.type_node.kind,
        TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::InstanceOf,
            ..
        }
    ));

    let StatementKind::Interface(equivalent) = &source_file.statements[4].kind else {
        panic!("expected a type calculation interface");
    };
    let InterfaceMemberKind::Return(return_type) = &equivalent.members[0].kind else {
        panic!("expected a type return");
    };
    assert!(matches!(
        return_type.type_node.kind,
        TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::Equal,
            ..
        }
    ));
}
