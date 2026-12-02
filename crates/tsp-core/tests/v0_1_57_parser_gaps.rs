use tsp::ast::{ExpressionKind, SourceFile, StatementKind};
use tsp::{parse, parse_syntax};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse:\n{source}\ndiagnostics: {}",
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

#[test]
fn rejects_escaped_reserved_words_as_binding_identifiers() {
    let diagnostics =
        parse_syntax(r"const \u0069f = 1").expect_err("escaped `if` must not be a binding name");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("reserved")),
        "{diagnostics:#?}"
    );

    parse_ok(
        r#"
const value = 1
value.if
"#,
    );
}

#[test]
fn new_expression_parses_index_member_before_arguments() {
    let source_file = parse_ok("new constructors[key]()");
    let StatementKind::Expression(statement) = &source_file.statements[0].kind else {
        panic!("expected an expression statement");
    };
    let ExpressionKind::New {
        callee, arguments, ..
    } = &statement.expression.kind
    else {
        panic!("expected a new expression");
    };
    assert!(arguments.is_empty());
    let ExpressionKind::Index { object, index, .. } = &callee.kind else {
        panic!("expected the constructor callee to be an index expression");
    };
    assert!(matches!(
        &object.kind,
        ExpressionKind::Identifier(identifier) if identifier.name == "constructors"
    ));
    assert!(matches!(
        &index.kind,
        ExpressionKind::Identifier(identifier) if identifier.name == "key"
    ));
}

#[test]
fn reserved_statement_words_remain_valid_member_names() {
    parse_ok(
        r#"
class Registry {
  throw = 1
  switch = 2
  with = 3
  var = 4
}
const registry = new Registry()
registry.throw
registry.switch
registry.with
registry.var
"#,
    );
}

#[test]
fn non_reserved_contextual_keywords_are_valid_binding_identifiers() {
    for name in ["async", "unknown", "never", "infer"] {
        let source = format!("const {name} = 1\n{name}");
        parse_ok(&source);
    }
}

#[test]
fn contextual_keywords_are_valid_single_parameter_arrow_bindings() {
    parse_ok(
        r#"
const unknownArrow = unknown => unknown
const neverArrow = never => never
const inferArrow = infer => infer
const asyncArrow = async => async
const contextualAsyncArrow = async unknown => unknown
"#,
    );

    for source in [
        "const value = if => 1",
        "const value = async if => 1",
        "const value = (if) => 1",
    ] {
        assert!(
            tsp::parse_syntax(source).is_err(),
            "reserved words must remain invalid arrow parameters: {source}"
        );
    }
}

#[test]
fn class_expression_names_accept_contextual_keywords() {
    parse_ok(
        r#"
const AsyncClass = class async {}
const UnknownClass = class unknown {}
"#,
    );

    let messages = parse_error_messages(r"const Invalid = class \u0069f {}");
    assert!(
        messages.iter().any(|message| message.contains("reserved")),
        "{messages:?}"
    );
}

#[test]
fn identifier_name_contexts_allow_reserved_words() {
    parse_ok(
        r#"
enum KeywordMembers { if = 0 }
enum KeywordFields { Some(if: Number) }
class KeywordClass { if(): void {} }
interface KeywordInterface { if: Number }

const instance = new KeywordClass()
instance.if
"#,
    );
}

#[test]
fn new_expression_parses_mixed_member_chains_before_type_arguments() {
    let source_file = parse_ok("new constructors.first[key]<String>(value)");
    let StatementKind::Expression(statement) = &source_file.statements[0].kind else {
        panic!("expected an expression statement");
    };
    let ExpressionKind::New {
        callee,
        type_arguments,
        arguments,
        ..
    } = &statement.expression.kind
    else {
        panic!("expected a new expression");
    };
    assert_eq!(type_arguments.len(), 1);
    assert_eq!(arguments.len(), 1);

    let ExpressionKind::Index { object, index, .. } = &callee.kind else {
        panic!("expected the constructor callee to end with an index expression");
    };
    assert!(matches!(
        &index.kind,
        ExpressionKind::Identifier(identifier) if identifier.name == "key"
    ));
    let ExpressionKind::Member {
        object, property, ..
    } = &object.kind
    else {
        panic!("expected the index target to be a member expression");
    };
    assert!(matches!(
        &object.kind,
        ExpressionKind::Identifier(identifier) if identifier.name == "constructors"
    ));
    assert_eq!(property.name, "first");
}

#[test]
fn rejects_optional_class_methods_instead_of_dropping_the_marker() {
    let messages = parse_error_messages("class C { optional?(): void {} }");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("class methods cannot be optional")),
        "{messages:?}"
    );
}

#[test]
fn rejects_arrow_functions_when_the_arrow_starts_on_the_next_line() {
    for source in [
        "const value = async\n=> 1",
        "const value = value\n=> 1",
        "const value = async input\n=> input",
    ] {
        assert!(
            tsp::parse_syntax(source).is_err(),
            "an arrow may not have a line break before `=>`: {source}"
        );
    }
}
