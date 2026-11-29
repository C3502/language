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
fn removed_statement_keywords_are_ordinary_identifiers() {
    parse_ok(
        r#"
const throw = 1
const switch = 2
const with = 3
const var = 4

throw
switch
with
var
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
fn rejects_optional_class_methods_instead_of_dropping_the_marker() {
    let messages = parse_error_messages("class C { optional?(): void {} }");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("class methods cannot be optional")),
        "{messages:?}"
    );
}
