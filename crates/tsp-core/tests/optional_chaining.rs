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

fn initializer(source_file: &SourceFile) -> &Expression {
    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    variable.declarations[0]
        .initializer
        .as_ref()
        .expect("expected an initializer")
}

#[test]
fn parses_optional_member_access() {
    let source_file = parse_ok("const value = object?.property");
    let ExpressionKind::Member {
        optional: true,
        property,
        ..
    } = &initializer(&source_file).kind
    else {
        panic!("expected an optional member access");
    };
    assert_eq!(property.name, "property");
}

#[test]
fn parses_optional_index_access() {
    let source_file = parse_ok("const value = object?.[key]");
    assert!(matches!(
        &initializer(&source_file).kind,
        ExpressionKind::Index { optional: true, .. }
    ));
}

#[test]
fn parses_optional_calls_and_chains() {
    let source_file = parse_ok("const value = object?.method?.<T>(argument)?.property");
    let ExpressionKind::Member {
        object,
        optional: true,
        ..
    } = &initializer(&source_file).kind
    else {
        panic!("expected a final optional member access");
    };
    let ExpressionKind::Call {
        callee,
        type_arguments,
        optional: true,
        ..
    } = &object.kind
    else {
        panic!("expected an optional generic call");
    };
    assert_eq!(type_arguments.len(), 1);
    assert!(matches!(
        &callee.kind,
        ExpressionKind::Member {
            optional: true,
            property,
            ..
        } if property.name == "method"
    ));
}

#[test]
fn keeps_links_after_an_optional_link_attached_to_the_chain() {
    let source_file = parse_ok("const value = object?.method().property");
    let ExpressionKind::Member {
        object,
        optional: false,
        ..
    } = &initializer(&source_file).kind
    else {
        panic!("expected a normal final member access");
    };
    let ExpressionKind::Call {
        callee,
        optional: false,
        ..
    } = &object.kind
    else {
        panic!("expected a normal call after the optional member");
    };
    assert!(matches!(
        &callee.kind,
        ExpressionKind::Member { optional: true, .. }
    ));
}

#[test]
fn rejects_question_dot_without_a_suffix() {
    assert!(parse("const value = object?.").is_err());
    assert!(parse("const value = object?.").is_err());
}
