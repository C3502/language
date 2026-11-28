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

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let messages = resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn parses_array_call_and_constructor_spreads() {
    let source_file = parse_ok(
        r#"
const values = [1, ...[2, 3], 4]
consume(...values, 5)
new User(...values)
"#,
    );

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::ArrayLiteral(elements),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected an array literal");
    };
    assert!(matches!(elements[0], ArrayElement::Expression(_)));
    assert!(matches!(elements[1], ArrayElement::Spread(_)));
    assert!(matches!(elements[2], ArrayElement::Expression(_)));

    let StatementKind::Expression(expression) = &source_file.statements[1].kind else {
        panic!("expected an expression statement");
    };
    let ExpressionKind::Call { arguments, .. } = &expression.expression.kind else {
        panic!("expected a call expression");
    };
    assert!(matches!(arguments[0], CallArgument::Spread(_)));
    assert!(matches!(arguments[1], CallArgument::Expression(_)));

    let StatementKind::Expression(expression) = &source_file.statements[2].kind else {
        panic!("expected an expression statement");
    };
    let ExpressionKind::New { arguments, .. } = &expression.expression.kind else {
        panic!("expected a new expression");
    };
    assert!(matches!(arguments[0], CallArgument::Spread(_)));
}

#[test]
fn resolves_spread_arguments() {
    resolve_ok(
        r#"
const values = [1, 2]
function consume(...items: Number[]): void {
  items
}

class User {
  constructor(...items: Number[]) {}
}

consume(...values, 3)
new User(...values)
"#,
    );

    assert_resolve_error_contains(
        "const values = [1, ...missing]",
        "cannot find name `missing`",
    );
    assert_resolve_error_contains(
        "function consume(...items: Number[]): void {}\nconsume(...missing)",
        "cannot find name `missing`",
    );
}
