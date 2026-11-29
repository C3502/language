use tsp::ast::{ArrayElement, ExpressionKind, StatementKind};
use tsp::parse;

#[test]
fn accepts_default_values_inside_array_destructuring_assignment() {
    let source_file = parse("let value = 0;\n[value = 1] = []").unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    let StatementKind::Expression(statement) = &source_file.statements[1].kind else {
        panic!("expected a destructuring assignment statement");
    };
    let ExpressionKind::Assignment { target, .. } = &statement.expression.kind else {
        panic!("expected a destructuring assignment");
    };
    let ExpressionKind::ArrayLiteral(elements) = &target.kind else {
        panic!("expected an array destructuring target");
    };
    assert!(matches!(
        &elements[0],
        ArrayElement::Expression(expression)
            if matches!(expression.kind, ExpressionKind::Assignment { .. })
    ));
}

#[test]
fn accepts_nested_default_values_and_element_targets() {
    for source in [
        "let value = 0;\n[value = 1] = []",
        "let value = 0;\n[[value] = []] = [[]]",
        "let values = [0];\n[values[0] = 1] = []",
    ] {
        parse(source).unwrap_or_else(|diagnostics| {
            panic!(
                "expected source to parse:\n{source}\ndiagnostics: {}",
                diagnostics
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        });
    }
}

#[test]
fn rejects_invalid_default_and_ordinary_assignment_targets() {
    for (source, expected) in [
        (
            "let value = 0;\nvalue + value = 1",
            "invalid assignment target",
        ),
        (
            "let value = 0;\n[1 = value] = []",
            "invalid assignment target",
        ),
        (
            "let value = 0;\n[value] += []",
            "destructuring assignment only supports the `=` operator",
        ),
    ] {
        let diagnostics = parse(source).expect_err("expected source to be rejected");
        let messages = diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            messages.contains(expected),
            "expected {expected:?} for:\n{source}\ngot:\n{messages}"
        );
    }
}

#[test]
fn validates_expressions_nested_in_destructuring_defaults() {
    let diagnostics = parse("let value = 0;\n[value = (() => { type Local = Number })] = []")
        .expect_err("expected the nested type alias to be rejected");
    let messages = diagnostics
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        messages.contains("`type` aliases are only allowed"),
        "{messages}"
    );
}
