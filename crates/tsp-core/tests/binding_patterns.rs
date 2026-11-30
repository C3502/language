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

fn array_pattern(pattern: &BindingPattern) -> &ArrayBindingPattern {
    let BindingPattern::Array(pattern) = pattern else {
        panic!("expected an array binding pattern");
    };
    pattern
}

#[test]
fn parses_array_destructuring_in_variables_parameters_and_arrows() {
    let source_file = parse_ok(
        r#"
const [first, , [second = first], ...rest] = [1, undefined, [3], 4, 5]

function sum([left, right]: [Number, Number]): Number {
  return left + right
}

const pair = ([left, right = left]: [Number, Number]) => left + right
"#,
    );

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    let elements = &array_pattern(&variable.declarations[0].pattern).elements;
    assert_eq!(elements.len(), 4);
    assert!(matches!(elements[0], ArrayBindingElement::Binding { .. }));
    assert!(matches!(elements[1], ArrayBindingElement::Hole(_)));
    let ArrayBindingElement::Binding {
        pattern: BindingPattern::Array(inner),
        default_value: None,
        ..
    } = &elements[2]
    else {
        panic!("expected a nested array binding");
    };
    assert!(matches!(
        inner.elements[0],
        ArrayBindingElement::Binding {
            default_value: Some(_),
            ..
        }
    ));
    assert!(matches!(elements[3], ArrayBindingElement::Rest(_)));

    let StatementKind::Function(function) = &source_file.statements[1].kind else {
        panic!("expected a function declaration");
    };
    assert!(matches!(
        function.parameters[0].pattern,
        BindingPattern::Array(_)
    ));

    let StatementKind::Variable(variable) = &source_file.statements[2].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(arrow),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected an arrow function");
    };
    assert!(matches!(
        arrow.parameters[0].pattern,
        BindingPattern::Array(_)
    ));
}

#[test]
fn parses_destructuring_in_for_of_bindings() {
    let source_file = parse_ok(
        r#"
for (const [key, value] of [["a", 1]]) {
  key
  value
}
"#,
    );

    let StatementKind::ForOf(for_of) = &source_file.statements[0].kind else {
        panic!("expected a for...of statement");
    };
    let ForEachBinding::Variable(variable) = &for_of.binding else {
        panic!("expected a variable binding");
    };
    assert!(matches!(
        variable.declarations[0].pattern,
        BindingPattern::Array(_)
    ));
}

#[test]
fn rejects_object_destructuring_and_invalid_rest_patterns() {
    assert!(parse_error_message("const { name } = value")
        .contains("expected a binding identifier, found `{`"));
    assert!(parse_error_message("const [...rest, last] = value")
        .contains("rest binding element must be last"));
    assert!(
        parse_error_message("class User { constructor(public [value]: [Number]) {} }")
            .contains("parameter properties require an identifier")
    );
}

#[test]
fn resolves_all_names_declared_by_array_patterns() {
    resolve_ok(
        r#"
const [first, , [second = first], ...rest] = [1, undefined, [3], 4, 5]
first
second
rest

function sum([left, right]: [Number, Number]): Number {
  return left + right
}

for (const [key, value] of [["a", 1]]) {
  key
  value
}
"#,
    );

    assert_resolve_error_contains("const [value, value] = [1, 2]", "duplicate binding `value`");
    assert_resolve_error_contains("const [value] = [1]\nvalue = 2", "cannot assign to `value`");
    assert_resolve_error_contains(
        "const [value = missing] = [1]",
        "cannot find name `missing`",
    );
    assert_resolve_error_contains(
        "let [value]: Number[]",
        "array destructuring declarations require an initializer",
    );
}
