//! Integration tests for the TSP token model and single-pass lexer.

use tsp_diagnostics::{Diagnostic, Severity, SourceId, Span};
use tsp_syntax::{lex, rescan_regex, Keyword, LexResult, Token, TokenKind};

const SOURCE: SourceId = SourceId(0);

fn lex_ok(text: &str) -> Vec<Token> {
    let result = lex(SOURCE, text);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics for {text:?}: {:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
    );

    let tokens = result.tokens;
    for token in &tokens {
        assert_eq!(token.span.source, SOURCE);
        assert!(token.span.start <= token.span.end);
        assert!(token.span.end as usize <= text.len());
        assert!(text.is_char_boundary(token.span.start as usize));
        assert!(text.is_char_boundary(token.span.end as usize));
    }
    assert!(
        tokens
            .windows(2)
            .all(|pair| pair[0].span.end <= pair[1].span.start),
        "tokens must be ordered and non-overlapping"
    );
    let eof = tokens.last().expect("the lexer always emits EOF");
    assert_eq!(eof.kind, TokenKind::Eof);
    assert_eq!(eof.span.start as usize, text.len());
    assert_eq!(eof.span.end as usize, text.len());
    tokens
}

fn kinds(text: &str) -> Vec<TokenKind> {
    let mut tokens = lex_ok(text);
    assert_eq!(tokens.pop().map(|token| token.kind), Some(TokenKind::Eof));
    tokens.into_iter().map(|token| token.kind).collect()
}

fn recovered_kinds(text: &str) -> Vec<TokenKind> {
    let mut tokens = lex(SOURCE, text).tokens;
    assert_eq!(tokens.pop().map(|token| token.kind), Some(TokenKind::Eof));
    tokens.into_iter().map(|token| token.kind).collect()
}

fn slices(text: &str) -> Vec<&str> {
    lex_ok(text)
        .into_iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .map(|token| &text[token.span.start as usize..token.span.end as usize])
        .collect()
}

fn recovered_slices(text: &str) -> Vec<&str> {
    lex(SOURCE, text)
        .tokens
        .into_iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .map(|token| &text[token.span.start as usize..token.span.end as usize])
        .collect()
}

fn assert_slices(text: &str, expected: &[&str]) {
    assert_eq!(slices(text), expected, "token slices for {text:?}");
}

fn diagnostic_messages(text: &str) -> Vec<String> {
    lex(SOURCE, text)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_single_diagnostic(text: &str, expected: &str) {
    let messages = diagnostic_messages(text);
    assert_eq!(
        messages.len(),
        1,
        "expected one diagnostic for {text:?}, got {messages:?}"
    );
    assert_eq!(messages[0], expected, "diagnostic for {text:?}");
}

fn regex_ok(text: &str, offset: u32) -> Token {
    match rescan_regex(SOURCE, text, offset) {
        Ok(token) => token,
        Err(diagnostic) => panic!("expected regex for {text:?}, got {diagnostic:?}"),
    }
}

fn regex_error(text: &str, offset: u32) -> Diagnostic {
    match rescan_regex(SOURCE, text, offset) {
        Ok(token) => panic!("expected regex error for {text:?}, got {token:?}"),
        Err(diagnostic) => diagnostic,
    }
}

#[test]
fn empty_and_whitespace_only_sources_end_with_eof() {
    let empty = lex_ok("");
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].span, Span::new(SOURCE, 0, 0));
    assert!(!empty[0].preceded_by_newline);

    let whitespace = " \t\u{000B}\u{000C}\u{00A0}\u{FEFF}";
    let tokens = lex_ok(whitespace);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].span, Span::empty(SOURCE, whitespace.len() as u32));
    assert!(!tokens[0].preceded_by_newline);

    let line_terminators = "\n\r\r\n\u{2028}\u{2029}";
    let tokens = lex_ok(line_terminators);
    assert_eq!(tokens.len(), 1);
    assert_eq!(
        tokens[0].span,
        Span::empty(SOURCE, line_terminators.len() as u32)
    );
    assert!(tokens[0].preceded_by_newline);
}

#[test]
fn punctuation_and_operators_use_maximal_munch() {
    const EXPECTED: &[(&str, TokenKind)] = &[
        ("(", TokenKind::LeftParen),
        (")", TokenKind::RightParen),
        ("{", TokenKind::LeftBrace),
        ("}", TokenKind::RightBrace),
        ("[", TokenKind::LeftBracket),
        ("]", TokenKind::RightBracket),
        (",", TokenKind::Comma),
        (".", TokenKind::Dot),
        (";", TokenKind::Semicolon),
        (":", TokenKind::Colon),
        ("?", TokenKind::Question),
        ("?.", TokenKind::QuestionDot),
        ("?.[", TokenKind::QuestionDotBracket),
        ("@", TokenKind::At),
        ("...", TokenKind::Ellipsis),
        ("=", TokenKind::Assign),
        ("+", TokenKind::Plus),
        ("-", TokenKind::Minus),
        ("*", TokenKind::Star),
        ("/", TokenKind::Slash),
        ("%", TokenKind::Percent),
        ("**", TokenKind::StarStar),
        ("+=", TokenKind::PlusAssign),
        ("-=", TokenKind::MinusAssign),
        ("*=", TokenKind::StarAssign),
        ("/=", TokenKind::SlashAssign),
        ("%=", TokenKind::PercentAssign),
        ("**=", TokenKind::StarStarAssign),
        ("&=", TokenKind::AmpAssign),
        ("|=", TokenKind::PipeAssign),
        ("^=", TokenKind::CaretAssign),
        ("&&=", TokenKind::AmpAmpAssign),
        ("||=", TokenKind::PipePipeAssign),
        ("??=", TokenKind::QuestionQuestionAssign),
        ("==", TokenKind::Equal),
        ("===", TokenKind::StrictEqual),
        ("!=", TokenKind::NotEqual),
        ("!==", TokenKind::StrictNotEqual),
        ("<", TokenKind::Less),
        ("<=", TokenKind::LessEqual),
        ("<<", TokenKind::LessLess),
        ("<<=", TokenKind::LessLessAssign),
        (">", TokenKind::Greater),
        (">=", TokenKind::GreaterEqual),
        (">>", TokenKind::GreaterGreater),
        (">>=", TokenKind::GreaterGreaterAssign),
        (">>>", TokenKind::GreaterGreaterGreater),
        (">>>=", TokenKind::GreaterGreaterGreaterAssign),
        ("&&", TokenKind::AmpAmp),
        ("||", TokenKind::PipePipe),
        ("??", TokenKind::QuestionQuestion),
        ("&", TokenKind::Amp),
        ("|", TokenKind::Pipe),
        ("^", TokenKind::Caret),
        ("~", TokenKind::Tilde),
        ("!", TokenKind::Bang),
        ("++", TokenKind::PlusPlus),
        ("--", TokenKind::MinusMinus),
        ("=>", TokenKind::Arrow),
    ];

    for &(text, kind) in EXPECTED {
        assert_eq!(kinds(text), [kind], "punctuation {text:?}");
        assert_slices(text, &[text]);
    }
}

#[test]
fn optional_chaining_does_not_swallow_decimal_dots() {
    assert_eq!(
        kinds("a?.5:b"),
        [
            TokenKind::Ident,
            TokenKind::Question,
            TokenKind::FloatLiteral,
            TokenKind::Colon,
            TokenKind::Ident,
        ]
    );
    assert_slices("a?.5:b", &["a", "?", ".5", ":", "b"]);

    assert_eq!(
        kinds("a?.[0]"),
        [
            TokenKind::Ident,
            TokenKind::QuestionDotBracket,
            TokenKind::IntLiteral,
            TokenKind::RightBracket,
        ]
    );
    assert_slices("a?.[0]", &["a", "?.[", "0", "]"]);

    assert_eq!(
        kinds("a?.b ?? c"),
        [
            TokenKind::Ident,
            TokenKind::QuestionDot,
            TokenKind::Ident,
            TokenKind::QuestionQuestion,
            TokenKind::Ident,
        ]
    );
}

const KEYWORDS: &[&str] = &[
    "abstract",
    "annotation",
    "as",
    "async",
    "await",
    "break",
    "catch",
    "class",
    "const",
    "constructor",
    "continue",
    "declare",
    "default",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "global",
    "if",
    "implements",
    "import",
    "in",
    "infer",
    "instanceof",
    "interface",
    "let",
    "macro",
    "match",
    "namespace",
    "never",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "quote",
    "readonly",
    "return",
    "set",
    "static",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "unknown",
    "using",
    "void",
    "while",
    "yield",
];

const RESERVED_KEYWORDS: &[&str] = &[
    "await",
    "break",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "never",
    "new",
    "null",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "unknown",
    "void",
    "while",
    "yield",
];

#[test]
fn all_keywords_round_trip_and_reserved_set_matches_grammar() {
    assert_eq!(KEYWORDS.len(), 61);
    assert_eq!(RESERVED_KEYWORDS.len(), 42);

    for &word in KEYWORDS {
        let keyword = Keyword::parse(word).expect("listed keyword must resolve");
        assert_eq!(keyword.as_str(), word);
        assert_eq!(keyword.to_string(), word);
        assert_eq!(kinds(word), [TokenKind::Keyword(keyword)]);
        assert_eq!(
            keyword.is_reserved(),
            RESERVED_KEYWORDS.contains(&word),
            "reserved classification for {word}"
        );
    }

    for &removed in &[
        "var",
        "switch",
        "case",
        "with",
        "delete",
        "any",
        "keyof",
        "satisfies",
    ] {
        assert_eq!(Keyword::parse(removed), None);
        assert_eq!(kinds(removed), [TokenKind::Ident]);
    }

    assert_eq!(Keyword::parse("notAKeyword"), None);
    assert_eq!(kinds("letx typeofx"), [TokenKind::Ident, TokenKind::Ident]);
}

#[test]
fn unicode_and_special_identifiers_use_byte_spans() {
    let source = "名字 café $x _y a\u{200C}b a\u{200D}b π";
    assert_slices(
        source,
        &["名字", "café", "$x", "_y", "a\u{200C}b", "a\u{200D}b", "π"],
    );
    assert_eq!(kinds(source).len(), 7);
    assert!(kinds(source).iter().all(|kind| *kind == TokenKind::Ident));

    let tokens = lex_ok("let 名字 = 1");
    assert_eq!(tokens[1].span, Span::new(SOURCE, 4, 10));
    assert_eq!(
        &"let 名字 = 1"[tokens[1].span.start as usize..tokens[1].span.end as usize],
        "名字"
    );
}

#[test]
fn numeric_literals_cover_radices_dots_and_separators() {
    for literal in [
        "0", "42", "1_000", "0xFF", "0X1_a", "0o755", "0O7_0", "0b1010", "0B1_0",
    ] {
        assert_eq!(kinds(literal), [TokenKind::IntLiteral], "int {literal}");
        assert_slices(literal, &[literal]);
    }

    for literal in [
        "0.0",
        "0.5",
        "1.",
        "1.5",
        ".5",
        "1e5",
        "1E+5",
        "1.2e-3",
        "1_0.2_5e1_0",
        "1.e5",
        ".5e+2",
    ] {
        assert_eq!(kinds(literal), [TokenKind::FloatLiteral], "float {literal}");
        assert_slices(literal, &[literal]);
    }
}

#[test]
fn invalid_numeric_literals_emit_specific_diagnostics() {
    const CASES: &[(&str, &str)] = &[
        ("0x", "hexadecimal literal needs at least one digit"),
        ("0o", "octal literal needs at least one digit"),
        ("0b", "binary literal needs at least one digit"),
        ("0b102", "invalid digit `2` in binary"),
        ("0o78", "invalid digit `8` in octal"),
        ("0x1g", "invalid digit `g` in hexadecimal"),
        ("1__0", "invalid separator in decimal"),
        ("1_", "invalid separator in decimal"),
        ("0x_1", "invalid separator in hexadecimal"),
        ("0x1__2", "invalid separator in hexadecimal"),
        ("0x1_", "invalid separator in hexadecimal"),
        ("0b1__0", "invalid separator in binary"),
        ("0o7__0", "invalid separator in octal"),
        (".5_", "invalid separator in fraction"),
        ("1.5__0", "invalid separator in fraction"),
        ("1e5_", "invalid separator in exponent"),
        ("1e", "numeric exponent needs at least one digit"),
        ("1e+", "numeric exponent needs at least one digit"),
        ("1E-", "numeric exponent needs at least one digit"),
        ("01", "decimal literals cannot have leading zeros"),
        ("08", "decimal literals cannot have leading zeros"),
        ("0_1", "decimal literals cannot have leading zeros"),
        ("0x1.2", "hexadecimal cannot have a decimal point"),
        ("0o7.1", "octal cannot have a decimal point"),
        ("0b1.0", "binary cannot have a decimal point"),
        ("123abc", "unexpected identifier after numeric literal"),
        ("123name", "unexpected identifier after numeric literal"),
    ];

    for &(source, expected) in CASES {
        assert_single_diagnostic(source, expected);
    }

    assert_eq!(recovered_slices("123abc"), ["123", "abc"]);
    assert_eq!(
        recovered_kinds("123abc"),
        [TokenKind::IntLiteral, TokenKind::Ident]
    );
    assert_eq!(recovered_slices("123name"), ["123", "name"]);
    assert_eq!(
        recovered_kinds("123name"),
        [TokenKind::IntLiteral, TokenKind::Ident]
    );
}

#[test]
fn bigint_suffixes_are_rejected_as_removed_literals() {
    for source in [
        "0n", "123n", "1_000n", "0xFFn", "0b1n", "0o7n", "1.5n", ".5n", "1e5n",
    ] {
        let result: LexResult = lex(SOURCE, source);
        let messages: Vec<_> = result
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        assert_eq!(
            messages,
            ["BigInt literals were removed from TSP"],
            "BigInt diagnostic for {source}"
        );
        assert_eq!(result.tokens.len(), 2, "literal and EOF for {source}");
        assert_eq!(
            result.tokens[0].span,
            Span::new(SOURCE, 0, source.len() as u32)
        );
        assert_eq!(result.tokens[1].kind, TokenKind::Eof);
    }

    assert_single_diagnostic("123nfoo", "unexpected identifier after numeric literal");
    assert_eq!(
        recovered_kinds("123nfoo"),
        [TokenKind::IntLiteral, TokenKind::Ident]
    );
}

#[test]
fn numeric_member_access_keeps_the_dot_for_the_identifier() {
    assert_slices("1.toString()", &["1", ".", "toString", "(", ")"]);
    assert_eq!(
        kinds("1.toString()"),
        [
            TokenKind::IntLiteral,
            TokenKind::Dot,
            TokenKind::Ident,
            TokenKind::LeftParen,
            TokenKind::RightParen,
        ]
    );

    assert_slices("1..toString()", &["1.", ".", "toString", "(", ")"]);
    assert_eq!(
        kinds("1..toString()"),
        [
            TokenKind::FloatLiteral,
            TokenKind::Dot,
            TokenKind::Ident,
            TokenKind::LeftParen,
            TokenKind::RightParen,
        ]
    );

    assert_slices("1.5.toString()", &["1.5", ".", "toString", "(", ")"]);
    assert_eq!(
        kinds("1.5.toString()"),
        [
            TokenKind::FloatLiteral,
            TokenKind::Dot,
            TokenKind::Ident,
            TokenKind::LeftParen,
            TokenKind::RightParen,
        ]
    );

    assert_slices("1e5.toString()", &["1e5", ".", "toString", "(", ")"]);
    assert_eq!(kinds("1e5.toString()")[0], TokenKind::FloatLiteral);

    assert_slices("0x1.toString()", &["0x1", ".", "toString", "(", ")"]);
    assert_eq!(kinds("0x1.toString()")[0], TokenKind::IntLiteral);
}

#[test]
fn string_literals_support_quotes_and_escapes() {
    for source in [
        "\"\"",
        "''",
        r#""a\n\"b\\""#,
        r"'c\'d'",
        "'\\x41\\u0041\\u{1F600}'",
        "\"\\b\\f\\n\\r\\t\\v\\0\\'\\\"\"",
    ] {
        assert_eq!(kinds(source), [TokenKind::StringLiteral]);
        assert_slices(source, &[source]);
    }
}

#[test]
fn string_literal_line_continuations_are_rejected() {
    for source in [
        "\"a\\\nb\"",
        "\"a\\\r\nb\"",
        "\"a\\\rb\"",
        "\"a\\\u{2028}b\"",
        "\"a\\\u{2029}b\"",
    ] {
        let result = lex(SOURCE, source);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();
        assert_eq!(
            diagnostics.len(),
            1,
            "expected one diagnostic for {source:?}, got {diagnostics:?}"
        );
        assert_eq!(diagnostics[0].code.as_deref(), Some("E1012"));
        assert_eq!(recovered_kinds(source), [TokenKind::StringLiteral]);
    }
}

#[test]
fn invalid_string_escapes_report_e1012() {
    for (source, needle) in [
        ("\"\\q\"", "unknown escape sequence"),
        ("'\\p'", "unknown escape sequence"),
        ("\"\\xZZ\"", "hexadecimal escape sequence"),
        ("\"\\x4\"", "hexadecimal escape sequence"),
        ("\"\\u12\"", "Unicode escape sequence"),
        ("\"\\u{110000}\"", "Unicode code point escape"),
        ("\"\\u{D800}\"", "Unicode code point escape"),
        ("\"\\u{}\"", "Unicode code point escape"),
        ("\"\\u{12\"", "Unicode code point escape"),
    ] {
        let result = lex(SOURCE, source);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();
        assert_eq!(
            diagnostics.len(),
            1,
            "expected one diagnostic for {source:?}, got {diagnostics:?}"
        );
        assert_eq!(diagnostics[0].code.as_deref(), Some("E1012"));
        assert!(
            diagnostics[0].message.contains(needle),
            "diagnostic for {source:?} should mention {needle:?}, got {:?}",
            diagnostics[0].message
        );
        assert_eq!(recovered_kinds(source), [TokenKind::StringLiteral]);
    }
}

#[test]
fn every_lexer_diagnostic_carries_an_e1xxx_code() {
    let mut inputs = vec![
        "#".to_string(),
        "0x".to_string(),
        "01".to_string(),
        "1__2".to_string(),
        "1e".to_string(),
        "1n".to_string(),
        "1abc".to_string(),
        "\"a\n".to_string(),
        "\"abc".to_string(),
        "`abc".to_string(),
        "/* x".to_string(),
        "\"\\q\"".to_string(),
    ];
    for input in inputs.drain(..) {
        let result = lex(SOURCE, &input);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();
        assert!(
            !diagnostics.is_empty(),
            "expected diagnostics for {input:?}"
        );
        for diagnostic in diagnostics {
            let code = diagnostic
                .code
                .as_deref()
                .unwrap_or_else(|| panic!("missing code for {input:?}: {diagnostic:?}"));
            assert!(
                code.starts_with("E10"),
                "expected lexer E10xx code for {input:?}, got {code}"
            );
        }
    }
}

#[test]
fn regex_errors_carry_e1016() {
    for (text, offset) in [("/", 0), ("//", 0), ("/[a/", 0), ("/a/z", 0), ("/a/gg", 0)] {
        let diagnostic = regex_error(text, offset);
        assert_eq!(
            diagnostic.code.as_deref(),
            Some("E1016"),
            "regex error for {text:?}: {diagnostic:?}"
        );
    }
}

#[test]
fn invalid_strings_report_line_breaks_and_missing_closers() {
    assert_single_diagnostic("\"a\n", "string literal cannot contain a line break");
    assert_single_diagnostic("'a\nb", "string literal cannot contain a line break");
    assert_eq!(
        recovered_kinds("'a\nb"),
        [TokenKind::StringLiteral, TokenKind::Ident]
    );

    assert_single_diagnostic("\"abc", "unterminated string literal");
    assert_single_diagnostic("'abc\\", "unterminated string literal");
    assert_eq!(recovered_kinds("\"abc"), [TokenKind::StringLiteral]);
}

#[test]
fn comments_skip_trivia_and_preserve_asi_newlines() {
    let tokens = lex_ok("a/* one\n two */b");
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        [TokenKind::Ident, TokenKind::Ident, TokenKind::Eof,]
    );
    assert!(!tokens[0].preceded_by_newline);
    assert!(tokens[1].preceded_by_newline);

    let tokens = lex_ok("a/** doc\n */b");
    assert!(tokens[1].preceded_by_newline);

    let tokens = lex_ok("a/* no newline */b");
    assert!(!tokens[0].preceded_by_newline);
    assert!(!tokens[1].preceded_by_newline);

    let tokens = lex_ok("a // comment\n b");
    assert!(tokens[1].preceded_by_newline);

    let tokens = lex_ok("a // comment at eof");
    assert!(!tokens[1].preceded_by_newline);

    let tokens = lex_ok("/* /* not nested */ a");
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].kind, TokenKind::Ident);

    for terminator in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
        for source in [
            format!("a{terminator}b"),
            format!("a// c{terminator}b"),
            format!("a/* x{terminator}y */b"),
        ] {
            let tokens = lex_ok(&source);
            assert_eq!(tokens.len(), 3, "source {source:?}");
            assert!(
                tokens[1].preceded_by_newline,
                "expected newline before second token in {source:?}"
            );
        }
    }

    let tokens = lex_ok("a \t\u{000B}\u{000C}\u{00A0}\u{FEFF}b");
    assert!(!tokens[1].preceded_by_newline);
}

#[test]
fn unterminated_block_comments_are_reported() {
    assert_single_diagnostic("a /* never", "unterminated block comment");
    assert_single_diagnostic("a /** never", "unterminated block comment");

    let result = lex(SOURCE, "a /* never\n");
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(
        result.diagnostics.iter().next().unwrap().message,
        "unterminated block comment"
    );
    assert!(result.tokens.last().unwrap().preceded_by_newline);
}

#[test]
fn template_literals_handle_plain_escaped_and_interpolated_forms() {
    for source in ["``", "`plain`", "`{ }`", "`a\nb`", r"`a \` \${x} \\`"] {
        assert_eq!(
            kinds(source),
            [TokenKind::TemplateNoSub],
            "template {source:?}"
        );
        assert_slices(source, &[source]);
    }

    let source = "`a ${x} b ${y} c`";
    assert_eq!(
        kinds(source),
        [
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateMiddle,
            TokenKind::Ident,
            TokenKind::TemplateTail,
        ]
    );
    assert_slices(source, &["`a ${", "x", "} b ${", "y", "} c`"]);
}

#[test]
fn template_interpolations_track_braces_and_nested_templates() {
    let braces = "`${{ a: { b: 1 } }}`";
    assert_eq!(
        kinds(braces),
        [
            TokenKind::TemplateHead,
            TokenKind::LeftBrace,
            TokenKind::Ident,
            TokenKind::Colon,
            TokenKind::LeftBrace,
            TokenKind::Ident,
            TokenKind::Colon,
            TokenKind::IntLiteral,
            TokenKind::RightBrace,
            TokenKind::RightBrace,
            TokenKind::TemplateTail,
        ]
    );
    assert_slices(
        braces,
        &["`${", "{", "a", ":", "{", "b", ":", "1", "}", "}", "}`"],
    );

    let nested = "`a ${ `inner ${x}` } b`";
    assert_eq!(
        kinds(nested),
        [
            TokenKind::TemplateHead,
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateTail,
            TokenKind::TemplateTail,
        ]
    );
    assert_slices(nested, &["`a ${", "`inner ${", "x", "}`", "} b`"]);

    let nested_plain = "`a ${`inner`} b`";
    assert_eq!(
        kinds(nested_plain),
        [
            TokenKind::TemplateHead,
            TokenKind::TemplateNoSub,
            TokenKind::TemplateTail,
        ]
    );
    assert_slices(nested_plain, &["`a ${", "`inner`", "} b`"]);

    let with_comment = "`a ${ /* } */ x } b`";
    assert_eq!(
        kinds(with_comment),
        [
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateTail,
        ]
    );
    assert_slices(with_comment, &["`a ${", "x", "} b`"]);
}

#[test]
fn template_tokens_carry_newline_flags() {
    let source = "`a ${\n x\n}`";
    let tokens = lex_ok(source);
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        [
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateTail,
            TokenKind::Eof,
        ]
    );
    assert!(!tokens[0].preceded_by_newline);
    assert!(tokens[1].preceded_by_newline);
    assert!(tokens[2].preceded_by_newline);
    assert!(!tokens[3].preceded_by_newline);
}

#[test]
fn unterminated_templates_are_reported() {
    let plain = lex(SOURCE, "`abc");
    assert_eq!(plain.tokens.len(), 2);
    assert_eq!(plain.tokens[0].kind, TokenKind::TemplateNoSub);
    assert_eq!(
        plain.tokens[0].span,
        Span::new(SOURCE, 0, "`abc".len() as u32)
    );
    assert_eq!(plain.diagnostics.len(), 1);
    assert_eq!(
        plain.diagnostics.iter().next().unwrap().message,
        "unterminated template literal"
    );

    let open_interpolation = lex(SOURCE, "`a ${x");
    assert_eq!(open_interpolation.diagnostics.len(), 1);
    assert_eq!(
        open_interpolation
            .tokens
            .iter()
            .map(|token| token.kind)
            .collect::<Vec<_>>(),
        [TokenKind::TemplateHead, TokenKind::Ident, TokenKind::Eof,]
    );

    let missing_closer = lex(SOURCE, "`a ${x} b");
    assert_eq!(missing_closer.diagnostics.len(), 1);
    assert_eq!(
        missing_closer
            .tokens
            .iter()
            .map(|token| token.kind)
            .collect::<Vec<_>>(),
        [
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateTail,
            TokenKind::Eof,
        ]
    );

    let nested_unclosed = lex(SOURCE, "`a ${ `b ${x");
    assert_eq!(nested_unclosed.diagnostics.len(), 2);
}

#[test]
fn regex_rescan_accepts_patterns_classes_escapes_and_flags() {
    for pattern in [
        r"/ab+c/gi",
        r"/[a/b]+/g",
        r"/a\/b/",
        r"/[\]]/",
        r"/[\/]/",
        r"/a\\/g",
        r"/=foo/",
        r"/==/",
        r"/a/dgimsuvy",
    ] {
        let token = regex_ok(pattern, 0);
        assert_eq!(token.kind, TokenKind::RegExpLiteral);
        assert_eq!(token.span, Span::new(SOURCE, 0, pattern.len() as u32));
        assert!(!token.preceded_by_newline);
    }

    let source = "let /a/g+1";
    let token = regex_ok(source, 4);
    assert_eq!(token.kind, TokenKind::RegExpLiteral);
    assert_eq!(token.span, Span::new(SOURCE, 4, 8));
    assert_eq!(&source[4..8], "/a/g");
}

#[test]
fn regex_rescan_rejects_empty_unterminated_and_invalid_flags() {
    const CASES: &[(&str, u32, &str)] = &[
        ("", 0, "regular expression must start with `/`"),
        ("let x", 4, "regular expression must start with `/`"),
        ("//", 0, "regular expression cannot be empty"),
        ("//g", 0, "regular expression cannot be empty"),
        ("/", 0, "unterminated regular expression"),
        ("/abc", 0, "unterminated regular expression"),
        ("/abc\n/", 0, "unterminated regular expression"),
        ("/abc\\", 0, "unterminated regular expression"),
        (
            "/[abc",
            0,
            "unterminated character class in regular expression",
        ),
        (
            "/[abc/",
            0,
            "unterminated character class in regular expression",
        ),
        (
            "/[abc\n]/",
            0,
            "unterminated character class in regular expression",
        ),
        ("/a/z", 0, "invalid regular expression flag `z`"),
        ("/a/1", 0, "invalid regular expression flag `1`"),
        ("/a/π", 0, "invalid regular expression flag `π`"),
        ("/a/gg", 0, "duplicate regular expression flag `g`"),
        ("/a/gig", 0, "duplicate regular expression flag `g`"),
        ("/a/dd", 0, "duplicate regular expression flag `d`"),
    ];

    for &(source, offset, expected) in CASES {
        let diagnostic = regex_error(source, offset);
        assert_eq!(diagnostic.severity, Severity::Error, "source {source:?}");
        assert_eq!(diagnostic.message, expected, "source {source:?}");
    }

    let duplicate = regex_error("/a/gg", 0);
    assert_eq!(duplicate.labels[0].span, Span::new(SOURCE, 4, 5));

    let unicode_flag = regex_error("/a/π", 0);
    assert_eq!(unicode_flag.labels[0].span, Span::new(SOURCE, 3, 5));
}

#[test]
fn unexpected_characters_are_reported_and_skipped() {
    let result = lex(SOURCE, "a § b");
    assert_eq!(result.diagnostics.len(), 1);
    let diagnostic = result.diagnostics.iter().next().unwrap();
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.message, "unexpected character `§`");
    assert_eq!(diagnostic.labels[0].span, Span::new(SOURCE, 2, 4));
    let significant: Vec<_> = result
        .tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Eof)
        .map(|token| token.kind)
        .collect();
    assert_eq!(significant, [TokenKind::Ident, TokenKind::Ident]);

    let result = lex(SOURCE, "\\");
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(
        result.diagnostics.iter().next().unwrap().message,
        "unexpected character `\\`"
    );
    assert_eq!(result.tokens.len(), 1);

    let result = lex(SOURCE, "`a ${ § x } b`");
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(
        result
            .tokens
            .iter()
            .map(|token| token.kind)
            .collect::<Vec<_>>(),
        [
            TokenKind::TemplateHead,
            TokenKind::Ident,
            TokenKind::TemplateTail,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn template_escapes_are_strict() {
    for source in ["`\\q`", "`\\x1`", "`\\u123`", "`\\u{110000}`"] {
        let result = lex(SOURCE, source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E1012")),
            "{source:?}"
        );
    }
    for source in ["`\\$`", "`\\``", "`ok\\\nnext`"] {
        assert!(lex(SOURCE, source).diagnostics.is_empty(), "{source:?}");
    }
}

#[test]
fn unicode_id_start_delta_is_accepted() {
    for source in [
        "let \u{037A} = 1;",
        "let \u{0E33} = 1;",
        "let \u{0EB3} = 1;",
        "let \u{309B} = 1;",
        "let \u{309C} = 1;",
    ] {
        let result = lex(SOURCE, source);
        assert!(
            result.diagnostics.is_empty(),
            "{source:?}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn unicode_surrogate_pairs_are_accepted_in_strings_and_templates() {
    assert!(lex(SOURCE, r#""\uD83D\uDE00""#).diagnostics.is_empty());
    assert!(lex(SOURCE, "`\\uD83D\\uDE00`").diagnostics.is_empty());
    for source in [
        r#""\uD800""#,
        r#""\uD83Dabc""#,
        r#""\uDC00""#,
        r#""\uDE00\uD83D""#,
    ] {
        assert!(
            lex(SOURCE, source)
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E1012")),
            "expected E1012 for {source:?}"
        );
    }
}

#[test]
fn id_start_extra_is_also_id_continue() {
    assert!(lex(SOURCE, "a\u{0E33}").diagnostics.is_empty());
    assert!(lex(SOURCE, "a\u{FF9E}").diagnostics.is_empty());
}
