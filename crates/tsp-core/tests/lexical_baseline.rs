use tsp::ast::*;
use tsp::lexer::{tokenize, TokenKind};
use tsp::parse;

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

fn string_value(source_file: &SourceFile, index: usize) -> &str {
    let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::StringLiteral(value),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a string literal");
    };
    &value.value
}

#[test]
fn tokenizes_confirmed_numeric_literal_forms() {
    let source = "0 0.5 .5 1. 1e3 1.5e-2 0xFF 0b1010 0o755 1_000 1_0.2_5e1_0 1n 0xFFn 1_000n";
    let tokens = tokenize(source).expect("expected numeric literals to tokenize");
    let tokens = &tokens[..tokens.len() - 1];
    let expected = [
        ("0", TokenKind::Number),
        ("0.5", TokenKind::Number),
        (".5", TokenKind::Number),
        ("1.", TokenKind::Number),
        ("1e3", TokenKind::Number),
        ("1.5e-2", TokenKind::Number),
        ("0xFF", TokenKind::Number),
        ("0b1010", TokenKind::Number),
        ("0o755", TokenKind::Number),
        ("1_000", TokenKind::Number),
        ("1_0.2_5e1_0", TokenKind::Number),
        ("1n", TokenKind::BigInt),
        ("0xFFn", TokenKind::BigInt),
        ("1_000n", TokenKind::BigInt),
    ];
    assert_eq!(tokens.len(), expected.len());
    for (token, (text, kind)) in tokens.iter().zip(expected) {
        assert_eq!(token.text, text);
        assert_eq!(token.kind, kind);
    }
}

#[test]
fn rejects_malformed_numeric_literals() {
    for source in [
        "0x", "0b", "0o", "0b102", "0x1.2", "1__0", "1_", "0b_1", "0x_1", "1e", "1e_2", "1.0n",
        "1e2n", "123abc", "0x1n_", "0123", "08", "0_1",
    ] {
        assert!(
            tokenize(source).is_err(),
            "expected malformed numeric literal to fail: {source}"
        );
    }
}

#[test]
fn decodes_confirmed_string_escape_forms() {
    let source_file = parse_ok(
        "const escapes = \"\\b\\f\\v\\x41\\u0042\\u{43}\"\nconst emoji = \"\\uD83D\\uDE00\"\nconst continued = \"a\\\nb\"\n",
    );
    assert_eq!(string_value(&source_file, 0), "\u{0008}\u{000C}\u{000B}ABC");
    assert_eq!(string_value(&source_file, 1), "😀");
    assert_eq!(string_value(&source_file, 2), "ab");
}

#[test]
fn skips_comments_while_scanning_template_interpolations() {
    let source_file = parse_ok("const block = `a${ /* } */ 1 }b`\nconst line = `a${ // }\n1 }b`\n");

    for statement in &source_file.statements {
        let StatementKind::Variable(variable) = &statement.kind else {
            panic!("expected a variable statement");
        };
        let Some(Expression {
            kind: ExpressionKind::Template(template),
            ..
        }) = variable.declarations[0].initializer.as_ref()
        else {
            panic!("expected a template literal");
        };
        assert_eq!(template.expressions.len(), 1);
    }
}

#[test]
fn rejects_malformed_or_lone_surrogate_string_escapes() {
    for source in [
        r#"const value = "\x4""#,
        r#"const value = "\u123""#,
        r#"const value = "\uD800""#,
        r#"const value = "\uDE00""#,
        r#"const value = "\08""#,
        r#"const value = "\1""#,
    ] {
        assert!(
            parse(source).is_err(),
            "expected malformed escape to fail: {source}"
        );
    }
}

#[test]
fn parses_ecmascript_unicode_and_escaped_identifiers() {
    let source_file = parse_ok(
        "const e\u{0301} = 1\nconst a\u{200C}b = 2\nconst \\u0061 = 3\nconst a\\u{62} = 4\n",
    );
    let names = source_file
        .statements
        .iter()
        .map(|statement| {
            let StatementKind::Variable(variable) = &statement.kind else {
                panic!("expected a variable");
            };
            variable.declarations[0]
                .pattern
                .as_identifier()
                .expect("expected an identifier binding")
                .name
                .clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["e\u{0301}", "a\u{200C}b", "a", "ab"]);

    for source in [
        "const \\u0031 = 1",
        "const a\\u0020 = 1",
        "const \\u00G1 = 1",
    ] {
        assert!(
            parse(source).is_err(),
            "expected invalid identifier escape to fail: {source}"
        );
    }
}

#[test]
fn keeps_question_dot_before_a_digit_as_a_conditional_operator() {
    let source_file = parse_ok("const value = condition?.5:other");
    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable");
    };
    let Some(Expression {
        kind:
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            },
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a conditional expression");
    };
    assert!(matches!(
        when_true.kind,
        ExpressionKind::NumberLiteral(ref value) if value == ".5"
    ));
    assert!(matches!(
        when_false.kind,
        ExpressionKind::Identifier(ref identifier) if identifier.name == "other"
    ));
}
