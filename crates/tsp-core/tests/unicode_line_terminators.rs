use tsp::ast::{
    ArrowFunctionBody, BinaryOperator, Expression, ExpressionKind, SourceFile, StatementKind,
};
use tsp::lexer::{tokenize, Keyword, Token, TokenKind};
use tsp::parse;

const LINE_TERMINATORS: [(&str, &str); 5] = [
    ("LF", "\n"),
    ("CR", "\r"),
    ("CRLF", "\r\n"),
    ("LINE SEPARATOR", "\u{2028}"),
    ("PARAGRAPH SEPARATOR", "\u{2029}"),
];

const UNICODE_LINE_TERMINATORS: [(&str, &str); 2] = [
    ("LINE SEPARATOR", "\u{2028}"),
    ("PARAGRAPH SEPARATOR", "\u{2029}"),
];

fn tokenize_ok(source: &str) -> Vec<Token> {
    tokenize(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to tokenize, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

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

fn let_tokens(tokens: &[Token]) -> Vec<&Token> {
    tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Keyword(Keyword::Let))
        .collect()
}

fn first_variable_initializer(source: &str) -> Expression {
    let source_file = parse_ok(source);
    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    variable.declarations[0]
        .initializer
        .clone()
        .expect("expected the variable to have an initializer")
}

#[test]
fn line_terminators_set_line_break_before_for_asi() {
    for (name, terminator) in LINE_TERMINATORS {
        let source = format!("let first = 1{terminator}let second = 2");
        let tokens = tokenize_ok(&source);
        let lets = let_tokens(&tokens);

        assert_eq!(lets.len(), 2, "{name} should keep both declarations");
        assert!(
            lets[1].line_break_before,
            "{name} should set line_break_before on the second declaration"
        );

        let source_file = parse_ok(&source);
        assert_eq!(
            source_file.statements.len(),
            2,
            "{name} should insert a statement boundary"
        );
    }
}

#[test]
fn line_terminators_terminate_line_comments() {
    for (name, terminator) in LINE_TERMINATORS {
        let source = format!("let first = 1 // comment{terminator}let second = 2");
        let tokens = tokenize_ok(&source);
        let lets = let_tokens(&tokens);

        assert_eq!(
            lets.len(),
            2,
            "{name} should terminate the line comment before the second declaration"
        );
        assert!(
            lets[1].line_break_before,
            "{name} should preserve the line break after a line comment"
        );
        assert_eq!(parse_ok(&source).statements.len(), 2);
    }
}

#[test]
fn line_terminators_count_inside_block_comments() {
    for (name, terminator) in LINE_TERMINATORS {
        let source = format!("let first = 1 /* comment{terminator}continued */ let second = 2");
        let tokens = tokenize_ok(&source);
        let lets = let_tokens(&tokens);

        assert_eq!(lets.len(), 2);
        assert!(
            lets[1].line_break_before,
            "{name} inside a block comment should set line_break_before"
        );
        assert_eq!(parse_ok(&source).statements.len(), 2);
    }
}

#[test]
fn unescaped_unicode_line_terminators_are_rejected_in_string_literals() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        for quote in ['"', '\''] {
            let source = format!("let value = {quote}left{terminator}right{quote}");
            let diagnostics = tokenize(&source).expect_err("expected the string to be rejected");

            assert!(
                diagnostics.iter().any(|diagnostic| diagnostic
                    .message
                    .contains("string literals cannot contain an unescaped line break")),
                "{name} should be rejected unescaped in a {quote} string, got {diagnostics:?}"
            );
        }
    }
}

#[test]
fn unescaped_unicode_line_terminators_are_rejected_in_template_interpolation_strings() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        let quote = '"';
        let source = format!("let value = `${{{quote}left{terminator}right{quote}}}`");
        let diagnostics = tokenize(&source).expect_err("expected the string to be rejected");

        assert!(
            diagnostics.iter().any(|diagnostic| diagnostic
                .message
                .contains("string literals cannot contain an unescaped line break")),
            "{name} should be rejected unescaped in a template interpolation string, got {diagnostics:?}"
        );
    }
}

#[test]
fn escaped_unicode_line_terminators_are_allowed_in_string_literals() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        let code = terminator.chars().next().unwrap() as u32;
        let source = format!("let value = \"left\\u{{{code:x}}}right\"");
        let tokens = tokenize_ok(&source);
        let string = tokens
            .iter()
            .find(|token| token.kind == TokenKind::String)
            .expect("expected a string token");

        assert_eq!(string.text, format!("left{terminator}right"), "{name}");
    }
}

#[test]
fn unicode_line_terminators_are_preserved_in_template_literals() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        let source = format!("let value = `left{terminator}right`");
        let tokens = tokenize_ok(&source);
        let template_token = tokens
            .iter()
            .find(|token| token.kind == TokenKind::Template)
            .expect("expected a template token");
        assert_eq!(
            template_token.text,
            format!("left{terminator}right"),
            "{name}"
        );

        let initializer = first_variable_initializer(&source);
        let ExpressionKind::Template(template) = initializer.kind else {
            panic!("expected a template literal");
        };
        assert_eq!(template.quasis.len(), 1);
        assert_eq!(
            template.quasis[0].raw,
            format!("left{terminator}right"),
            "{name}"
        );
    }
}

#[test]
fn unicode_line_terminators_terminate_comments_in_template_interpolations() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        let line_comment = format!("let value = `${{1 // comment{terminator}+ 2}}`");
        assert_template_add_expression(&line_comment, name, "line comment");

        let block_comment = format!("let value = `${{1 /* comment{terminator}continued */ + 2}}`");
        assert_template_add_expression(&block_comment, name, "block comment");
    }
}

#[test]
fn unicode_line_terminators_set_line_break_before_inside_template_interpolations() {
    for (name, terminator) in UNICODE_LINE_TERMINATORS {
        let source = format!("let value = `${{() => {{ return{terminator}1 }}}}`");
        let initializer = first_variable_initializer(&source);
        let ExpressionKind::Template(template) = initializer.kind else {
            panic!("expected a template literal");
        };
        assert_eq!(template.expressions.len(), 1);

        let ExpressionKind::Arrow(arrow) = &template.expressions[0].kind else {
            panic!("expected an arrow function in the template interpolation");
        };
        let ArrowFunctionBody::Block(block) = &arrow.body else {
            panic!("expected the arrow function to have a block body");
        };
        assert_eq!(
            block.statements.len(),
            2,
            "{name} should insert a statement boundary after return"
        );
        assert!(
            matches!(
                &block.statements[0].kind,
                StatementKind::Return(return_statement) if return_statement.argument.is_none()
            ),
            "{name} should end the return statement before the value"
        );
    }
}

fn assert_template_add_expression(source: &str, name: &str, comment_kind: &str) {
    let initializer = first_variable_initializer(source);
    let ExpressionKind::Template(template) = initializer.kind else {
        panic!("expected a template literal");
    };
    assert_eq!(
        template.expressions.len(),
        1,
        "{name} in a template interpolation {comment_kind} should leave one expression"
    );
    assert!(
        matches!(
            template.expressions[0].kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::Add,
                ..
            }
        ),
        "{name} in a template interpolation {comment_kind} should preserve the addition"
    );
}
