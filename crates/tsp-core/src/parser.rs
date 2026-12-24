use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{self, Keyword, Punctuation, Token, TokenKind};
use crate::span::Span;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod core;
mod declarations;
mod expressions;
mod lookahead;
mod patterns;
mod quotes;
use quote_types::*;
mod quote_types;
mod statements;
mod token_helpers;
mod tokens;
mod types;
use token_helpers::*;

pub type ParseResult<T> = Result<T, Diagnostic>;

pub fn parse_syntax(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_kind(source, SourceFileKind::Source)
}

pub fn parse_syntax_for_path(
    source: &str,
    path: impl AsRef<Path>,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_kind(source, SourceFileKind::detect(path))
}

pub fn parse_syntax_with_kind(
    source: &str,
    kind: SourceFileKind,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_options(source, kind, false)
}

pub fn parse_syntax_recovering_with_kind(
    source: &str,
    kind: SourceFileKind,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_options(source, kind, true)
}

pub fn parse_syntax_recovering_for_path(
    source: &str,
    path: impl AsRef<Path>,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_recovering_with_kind(source, SourceFileKind::detect(path))
}

fn parse_syntax_with_options(
    source: &str,
    kind: SourceFileKind,
    recover_quotes: bool,
) -> Result<SourceFile, Vec<Diagnostic>> {
    let tokens = lexer::tokenize_for_parser(source, 0);
    let quote_types = if tokens
        .tokens
        .iter()
        .any(|token| token.kind == TokenKind::Keyword(Keyword::Quote))
    {
        let mut probe = Parser::new(
            tokens.clone(),
            source.to_owned(),
            source.len(),
            QuoteTypeEnvironment::default(),
            true,
            kind,
        );
        probe.recover_quotes = recover_quotes;
        match probe.parse_source_file() {
            Ok(file) => QuoteTypeEnvironment::from_source_file(&file),
            Err(error) => return probe.finish(Err(error)).map_err(|error| vec![error]),
        }
    } else {
        QuoteTypeEnvironment::default()
    };

    let mut parser = Parser::new(
        tokens,
        source.to_owned(),
        source.len(),
        quote_types,
        false,
        kind,
    );
    parser.recover_quotes = recover_quotes;
    let result = parser.parse_source_file();
    parser.finish(result).map_err(|error| vec![error])
}

pub fn validate_source(source_file: &SourceFile) -> Vec<Diagnostic> {
    crate::validation::validate(source_file)
}

pub fn parse(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_with_kind(source, SourceFileKind::Source)
}

pub fn parse_for_path(source: &str, path: impl AsRef<Path>) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_with_kind(source, SourceFileKind::detect(path))
}

pub fn parse_with_kind(source: &str, kind: SourceFileKind) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax_with_kind(source, kind)?;
    let diagnostics = crate::validation::validate(&source_file);
    if diagnostics.is_empty() {
        Ok(source_file)
    } else {
        Err(diagnostics)
    }
}

pub(crate) fn parse_expression_fragment(source: &str) -> Result<Expression, Vec<Diagnostic>> {
    parse_fragment(source, "expression", true, |parser| {
        parser.parse_expression()
    })
}

pub(crate) fn parse_type_fragment(source: &str) -> Result<TypeNode, Vec<Diagnostic>> {
    parse_fragment(source, "type", true, |parser| parser.parse_type_node())
}

pub(crate) fn parse_pattern_fragment(source: &str) -> Result<Pattern, Vec<Diagnostic>> {
    parse_fragment(source, "pattern", false, |parser| parser.parse_pattern())
}

pub(crate) fn parse_class_member_fragment(source: &str) -> Result<ClassMember, Vec<Diagnostic>> {
    parse_fragment(source, "class member", false, |parser| {
        parser.parse_class_member()
    })
}

pub(crate) fn parse_interface_member_fragment(
    source: &str,
) -> Result<InterfaceMember, Vec<Diagnostic>> {
    parse_fragment(source, "interface member", false, |parser| {
        parser.parse_single_interface_member()
    })
}

pub(crate) fn parse_parameter_fragment(source: &str) -> Result<Parameter, Vec<Diagnostic>> {
    parse_fragment(source, "parameter", false, |parser| {
        parser.parse_parameter(ParameterContext::Ordinary)
    })
}

pub(crate) fn parse_annotation_fragment(source: &str) -> Result<Annotation, Vec<Diagnostic>> {
    parse_fragment(source, "annotation", false, |parser| {
        parser.parse_annotation()
    })
}

fn parse_fragment<T>(
    source: &str,
    description: &str,
    allow_trailing_semicolon: bool,
    parse: impl FnOnce(&mut Parser) -> ParseResult<T>,
) -> Result<T, Vec<Diagnostic>> {
    let parser = Parser::new(
        lexer::tokenize_for_parser(source, 0),
        source.to_owned(),
        source.len(),
        QuoteTypeEnvironment::default(),
        false,
        SourceFileKind::Source,
    );
    parser
        .parse_delimited(parse, allow_trailing_semicolon, || {
            format!("unexpected token after the parsed {description}")
        })
        .map_err(|error| vec![error])
}

#[cfg(test)]
mod lexical_prefix_tests {
    use super::*;

    fn assert_error(source: &str, errors: Vec<Diagnostic>, message: &str, token: &str) {
        let start = source.rfind(token).unwrap();
        assert_eq!(
            errors,
            [Diagnostic::error(
                Span::new(start, start + token.len()),
                message
            )]
        );
    }

    #[test]
    fn reports_the_first_established_syntax_error() {
        for source in [
            r#"const x = { name: "unterminated"#,
            "const x = { bad: 1e! }",
        ] {
            assert_error(
                source,
                parse(source).unwrap_err(),
                "expected an expression, found `{`",
                "{",
            );
        }
        let source = "const x = ; /* unfinished";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `;`",
            ";",
        );
        let source = "const x = ;1e!";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `;`",
            ";",
        );
    }

    #[test]
    fn preserves_lexical_errors_when_the_prefix_is_valid_or_ambiguous() {
        for source in [
            r#"const x = "unterminated"#,
            "const x = 1e!",
            "const x = 1; /* unfinished",
            "const x = (a: Number = 1e!) => a",
            "const x = 1 + 0b2",
            "type T = -1e!",
            "/* unfinished",
        ] {
            assert_eq!(
                parse(source).unwrap_err(),
                lexer::tokenize(source).unwrap_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn fragments_share_prefix_and_trailing_token_diagnostics() {
        let source = "{ x: 1e! }";
        assert_error(
            source,
            parse_expression_fragment(source).unwrap_err(),
            "expected an expression, found `{`",
            "{",
        );
        let source = "x ; ; 1e!";
        assert_error(
            source,
            parse_expression_fragment(source).unwrap_err(),
            "unexpected token after the parsed expression",
            ";",
        );
        let source = "Array<1e!>";
        assert_eq!(
            parse_type_fragment(source).unwrap_err(),
            lexer::tokenize(source).unwrap_err()
        );
    }

    #[test]
    fn quote_prepass_leaves_full_parse_errors_visible() {
        let prefix = r#"import type { ClassDeclaration as Decl } from "std/ast"
const item: Decl = quote { Array<String> };"#;
        let expected = parse_syntax(prefix).unwrap_err();
        assert!(expected[0].message.contains("invalid quoted syntax"));
        assert_eq!(
            parse_syntax(&format!("{prefix} /* unfinished")).unwrap_err(),
            expected
        );
    }

    #[test]
    fn template_interpolations_report_absolute_byte_spans() {
        for source in [
            "const x = `雪${1e!}`",
            "type T = `雪${1e!}`",
            "const x = `雪${`é${1e!}`}`",
        ] {
            let start = source.find("1e").unwrap() + 1;
            assert_eq!(
                parse_syntax(source).unwrap_err(),
                [Diagnostic::error(
                    Span::new(start, start + 1),
                    "a numeric exponent must contain at least one decimal digit"
                )]
            );
        }
        let source = "const x = `雪${{ bad: 1e! }}`";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `{`",
            "{",
        );
        let source = "type T = `雪${; 1e!}`";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected a type, found `;`",
            ";",
        );
    }
}
