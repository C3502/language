//! Single-pass UTF-8 lexer for TSP: source text to tokens plus diagnostics.
//! Regex-versus-division is decided by the parser via [`rescan_regex`].

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, Span};
use unicode_ident::{is_xid_continue, is_xid_start};

use crate::token::{Keyword, Token, TokenKind};
pub use crate::LexResult;

macro_rules! punctuation {
    ($($text:literal => $kind:ident),* $(,)?) => {
        &[$(($text, TokenKind::$kind)),*]
    };
}

/// Tokens, ordered longest-first for maximal munch; single characters last.
#[rustfmt::skip]
const PUNCTUATION: &[(&str, TokenKind)] = punctuation![
    ">>>=" => GreaterGreaterGreaterAssign, "===" => StrictEqual, "!==" => StrictNotEqual, "..." => Ellipsis, "?.[" => QuestionDotBracket, "**=" => StarStarAssign,
    "&&=" => AmpAmpAssign, "||=" => PipePipeAssign, "??=" => QuestionQuestionAssign, ">>>" => GreaterGreaterGreater, "<<=" => LessLessAssign, ">>=" => GreaterGreaterAssign,
    "?." => QuestionDot, "??" => QuestionQuestion, "=>" => Arrow, "==" => Equal, "!=" => NotEqual, "<=" => LessEqual,
    ">=" => GreaterEqual, "<<" => LessLess, ">>" => GreaterGreater, "&&" => AmpAmp, "||" => PipePipe, "**" => StarStar,
    "+=" => PlusAssign, "-=" => MinusAssign, "*=" => StarAssign, "/=" => SlashAssign, "%=" => PercentAssign, "&=" => AmpAssign,
    "|=" => PipeAssign, "^=" => CaretAssign, "++" => PlusPlus, "--" => MinusMinus, "(" => LeftParen, ")" => RightParen,
    "[" => LeftBracket, "]" => RightBracket, "," => Comma, ";" => Semicolon, ":" => Colon, "@" => At,
    "~" => Tilde, "." => Dot, "?" => Question, "=" => Assign, "!" => Bang, "+" => Plus,
    "-" => Minus, "*" => Star, "/" => Slash, "%" => Percent, "&" => Amp, "|" => Pipe,
    "^" => Caret, "<" => Less, ">" => Greater,
];

type TemplateFrame = (u32, isize);

enum TemplateScan {
    End,
    Interpolation,
    Eof,
}

/// Stateful lexer over one source file.
pub struct Lexer<'a> {
    source: SourceId,
    text: &'a str,
    position: usize,
    templates: Vec<TemplateFrame>,
    tokens: Vec<Token>,
    diagnostics: DiagnosticBag,
}

impl<'a> Lexer<'a> {
    pub fn new(source: SourceId, text: &'a str) -> Self {
        Self {
            source,
            text,
            position: 0,
            templates: Vec::new(),
            tokens: Vec::new(),
            diagnostics: DiagnosticBag::new(),
        }
    }

    /// Scans the whole source and returns every token, ending with [`TokenKind::Eof`].
    pub fn run(mut self) -> LexResult {
        loop {
            let newline = self.skip_trivia();
            let start = self.position;
            let Some(ch) = self.peek_at(0) else {
                return self.finish_eof(start, newline);
            };
            if ch == '}' && self.templates.last().is_some_and(|f| f.1 == 0) {
                let kind = self.lex_template(true);
                self.push(kind, start, newline);
                continue;
            }
            let kind = match ch {
                '{' => self.lex_brace(1, TokenKind::LeftBrace),
                '}' => self.lex_brace(-1, TokenKind::RightBrace),
                c if is_ident_start(c) => self.lex_identifier(),
                c if c.is_ascii_digit() || (c == '.' && self.next_is_digit(1)) => self.lex_number(),
                '"' | '\'' => self.lex_string(ch),
                '`' => self.lex_template(false),
                _ => match self.lex_punctuation() {
                    Some(kind) => kind,
                    None => continue,
                },
            };
            self.push(kind, start, newline);
        }
    }

    fn lex_brace(&mut self, delta: isize, kind: TokenKind) -> TokenKind {
        if let Some(frame) = self.templates.last_mut() {
            frame.1 += delta;
        }
        self.advance();
        kind
    }

    fn finish_eof(mut self, start: usize, newline: bool) -> LexResult {
        while let Some(frame) = self.templates.pop() {
            let span = Span::new(self.source, frame.0, self.position as u32);
            self.error_span("E1014", span, "unterminated template literal");
        }
        self.push(TokenKind::Eof, start, newline);
        LexResult::new(self.tokens, self.diagnostics)
    }

    /// Skips whitespace, line terminators, and comments; returns whether a newline was crossed.
    fn skip_trivia(&mut self) -> bool {
        let mut newline = false;
        loop {
            match self.peek_at(0) {
                Some(c) if is_whitespace(c) || is_line_terminator(c) => {
                    newline |= is_line_terminator(c);
                    self.advance();
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    let rest = &self.text[self.position..];
                    let end = rest.find(is_line_terminator);
                    self.position += end.unwrap_or(rest.len());
                    newline |= end.is_some();
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    let start = self.position;
                    self.position += 2;
                    let rest = &self.text[self.position..];
                    let end = rest.find("*/");
                    newline |= rest[..end.unwrap_or(rest.len())]
                        .chars()
                        .any(is_line_terminator);
                    self.position += end.map_or(rest.len(), |i| i + 2);
                    if end.is_none() {
                        self.error("E1015", start, "unterminated block comment");
                    }
                }
                _ => return newline,
            }
        }
    }

    fn lex_identifier(&mut self) -> TokenKind {
        let start = self.position;
        while self.peek_at(0).is_some_and(is_ident_part) {
            self.advance();
        }
        Keyword::parse(&self.text[start..self.position])
            .map_or(TokenKind::Ident, TokenKind::Keyword)
    }

    fn lex_number(&mut self) -> TokenKind {
        let start = self.position;
        if self.peek_at(0) == Some('.') {
            self.advance();
            self.scan_digits(10, "fraction", false);
            self.scan_exponent_if_present();
            self.finish_number();
            return TokenKind::FloatLiteral;
        }
        if self.peek_at(0) == Some('0') {
            if let Some((radix, label)) = match self.peek_at(1) {
                Some('x' | 'X') => Some((16, "hexadecimal")),
                Some('o' | 'O') => Some((8, "octal")),
                Some('b' | 'B') => Some((2, "binary")),
                _ => None,
            } {
                return self.lex_radix_number(start, radix, label);
            }
            let zero = self.position;
            self.advance();
            if matches!(self.peek_at(0), Some(c) if c.is_ascii_digit() || c == '_') {
                self.error("E1011", zero, "decimal literals cannot have leading zeros");
                self.scan_digits(10, "decimal", true);
            }
        } else {
            self.scan_digits(10, "decimal", false);
        }
        let mut is_float = false;
        if self.peek_at(0) == Some('.') {
            let member_dot = self
                .peek_at(1)
                .is_some_and(|next| is_ident_start(next) && !self.exponent_starts_at(1));
            if !member_dot {
                self.advance();
                is_float = true;
                self.scan_digits(10, "fraction", false);
            }
        }
        is_float |= self.scan_exponent_if_present();
        self.finish_number();
        if is_float {
            TokenKind::FloatLiteral
        } else {
            TokenKind::IntLiteral
        }
    }

    fn lex_radix_number(&mut self, start: usize, radix: u32, label: &str) -> TokenKind {
        self.advance();
        self.advance();
        if !self.scan_digits(radix, label, false) {
            self.error(
                "E1011",
                start,
                format!("{label} literal needs at least one digit"),
            );
        }
        if self.peek_at(0) == Some('.') && self.next_is_digit(1) {
            let dot = self.position;
            self.advance();
            self.error("E1011", dot, format!("{label} cannot have a decimal point"));
            self.scan_digits(10, "fraction", false);
        }
        self.finish_number();
        TokenKind::IntLiteral
    }

    /// Scans `digit ( "_"? digit )*`; returns whether any digit was seen.
    fn scan_digits(&mut self, radix: u32, label: &str, mut last_was_digit: bool) -> bool {
        let mut saw_digit = last_was_digit;
        loop {
            match self.peek_at(0) {
                Some(ch) if ch.is_digit(radix) => {
                    self.advance();
                    saw_digit = true;
                    last_was_digit = true;
                }
                Some('_') => {
                    let separator = self.position;
                    let rest = &self.text[self.position..];
                    let run = rest.bytes().take_while(|&b| b == b'_').count();
                    self.position += run;
                    let next_digit = self.peek_at(0).is_some_and(|c| c.is_digit(radix));
                    if run > 1 || !last_was_digit || !next_digit {
                        self.error("E1011", separator, format!("invalid separator in {label}"));
                    }
                    last_was_digit = false;
                }
                Some('n') if radix != 10 && !self.peek_at(1).is_some_and(is_ident_part) => break,
                Some(ch) if radix != 10 && ch.is_ascii_alphanumeric() => {
                    let at = self.position;
                    self.advance();
                    self.error("E1011", at, format!("invalid digit `{ch}` in {label}"));
                    last_was_digit = false;
                }
                _ => break,
            }
        }
        saw_digit
    }

    fn scan_exponent_if_present(&mut self) -> bool {
        if !matches!(self.peek_at(0), Some('e' | 'E')) {
            return false;
        }
        let start = self.position;
        let valid = self.exponent_starts_at(0);
        if !valid && self.peek_at(1).is_some_and(is_ident_part) {
            return false;
        }
        self.advance();
        if matches!(self.peek_at(0), Some('+' | '-')) {
            self.advance();
        }
        if valid {
            self.scan_digits(10, "exponent", false);
        } else {
            self.error("E1011", start, "numeric exponent needs at least one digit");
        }
        true
    }

    fn exponent_starts_at(&self, offset: usize) -> bool {
        let mut chars = self.text[self.position..].chars().skip(offset);
        let Some('e' | 'E') = chars.next() else {
            return false;
        };
        let sign = matches!(chars.clone().next(), Some('+' | '-'));
        let next = chars.nth(usize::from(sign));
        next.is_some_and(|c| c.is_ascii_digit())
    }

    fn finish_number(&mut self) {
        if self.peek_at(0) == Some('n') && !self.peek_at(1).is_some_and(is_ident_part) {
            let start = self.position;
            self.advance();
            self.error("E1011", start, "BigInt literals were removed from TSP");
        } else if let Some(ch) = self.peek_at(0).filter(|&c| is_ident_start(c)) {
            let end = (self.position + ch.len_utf8()) as u32;
            let span = Span::new(self.source, self.position as u32, end);
            self.error_span("E1011", span, "unexpected identifier after numeric literal");
        }
    }

    fn lex_string(&mut self, quote: char) -> TokenKind {
        let start = self.position;
        self.advance();
        while let Some(ch) = self.peek_at(0) {
            if ch == quote {
                self.advance();
                return TokenKind::StringLiteral;
            }
            if is_line_terminator(ch) {
                self.error("E1013", start, "string literal cannot contain a line break");
                return TokenKind::StringLiteral;
            }
            if ch == '\\' {
                self.scan_string_escape();
            } else {
                self.advance();
            }
        }
        self.error("E1013", start, "unterminated string literal");
        TokenKind::StringLiteral
    }

    /// Validates and consumes a backslash escape inside a quoted string literal.
    fn scan_string_escape(&mut self) {
        let start = self.position;
        self.advance();
        self.scan_escape_after_slash(start, false);
    }

    fn scan_escape_after_slash(&mut self, start: usize, template: bool) {
        let Some(escaped) = self.peek_at(0) else {
            return;
        };
        match escaped {
            'b' | 'f' | 'n' | 'r' | 't' | 'v' | '0' | '\'' | '"' | '\\' => {
                self.advance();
            }
            '`' | '$' if template => {
                self.advance();
            }
            c if template && is_line_terminator(c) => {
                self.consume_line_terminator();
            }
            'x' => {
                self.advance();
                if !self.scan_exact_hex_digits(2) {
                    self.error(
                        "E1012",
                        start,
                        "invalid hexadecimal escape sequence: expected two hex digits",
                    );
                }
            }
            'u' => {
                self.advance();
                if self.peek_at(0) == Some('{') {
                    self.advance();
                    if !self.scan_braced_unicode_escape() {
                        self.error(
                            "E1012",
                            start,
                            "invalid Unicode code point escape: expected a scalar value in `\\u{...}`",
                        );
                    }
                } else if !self.scan_exact_hex_digits(4) {
                    self.error(
                        "E1012",
                        start,
                        "invalid Unicode escape sequence: expected four hex digits",
                    );
                } else if u32::from_str_radix(&self.text[start + 2..self.position], 16)
                    .is_ok_and(|value| (0xD800..=0xDFFF).contains(&value))
                {
                    self.error(
                        "E1012",
                        start,
                        "invalid Unicode escape sequence: lone surrogate",
                    );
                }
            }
            c if is_line_terminator(c) => {
                self.consume_line_terminator();
                if !template {
                    self.error(
                        "E1012",
                        start,
                        "line continuations are not allowed in string literals",
                    );
                }
            }
            other => {
                self.advance();
                self.error(
                    "E1012",
                    start,
                    format!("unknown escape sequence `\\{other}`"),
                );
            }
        }
    }

    /// Consumes exactly `count` hex digits, failing without consuming the first
    /// offending character when fewer are present.
    fn scan_exact_hex_digits(&mut self, count: usize) -> bool {
        for _ in 0..count {
            if self.peek_at(0).is_some_and(|c| c.is_ascii_hexdigit()) {
                self.advance();
            } else {
                return false;
            }
        }
        true
    }

    /// Consumes the body and closing `}` of `\u{...}`, returning whether the
    /// digits denote a valid Unicode scalar value.
    fn scan_braced_unicode_escape(&mut self) -> bool {
        let mut value: u32 = 0;
        let mut digits = 0usize;
        let mut overflow = false;
        while let Some(ch) = self.peek_at(0) {
            if ch == '}' {
                self.advance();
                return digits > 0
                    && !overflow
                    && value <= 0x10FFFF
                    && !(0xD800..=0xDFFF).contains(&value);
            }
            if !ch.is_ascii_hexdigit() {
                return false;
            }
            self.advance();
            digits += 1;
            value = value
                .saturating_mul(16)
                .saturating_add(ch.to_digit(16).unwrap_or(0));
            if value > 0x10FFFF {
                overflow = true;
            }
        }
        false
    }

    fn consume_line_terminator(&mut self) {
        if self.peek_at(0) == Some('\r') {
            self.advance();
            if self.peek_at(0) == Some('\n') {
                self.advance();
            }
        } else {
            self.advance();
        }
    }

    /// Validates a template escape; templates add escaped backticks, dollar
    /// signs, and line continuations to the string-literal escape rules.
    fn scan_escape(&mut self) {
        let start = self.position;
        self.advance();
        self.scan_escape_after_slash(start, true);
    }

    /// Scans template characters after `` ` `` or a closing `}` of an interpolation.
    fn lex_template(&mut self, continuation: bool) -> TokenKind {
        let start = self.position;
        self.advance();
        match self.scan_template_characters() {
            TemplateScan::End if continuation => {
                self.templates.pop();
                TokenKind::TemplateTail
            }
            TemplateScan::End => TokenKind::TemplateNoSub,
            TemplateScan::Interpolation if continuation => TokenKind::TemplateMiddle,
            TemplateScan::Interpolation => {
                self.templates.push((start as u32, 0));
                TokenKind::TemplateHead
            }
            TemplateScan::Eof if continuation => {
                let start = self.templates.pop().map_or(start as u32, |f| f.0);
                let span = Span::new(self.source, start, self.position as u32);
                self.error_span("E1014", span, "unterminated template literal");
                TokenKind::TemplateTail
            }
            TemplateScan::Eof => {
                self.error("E1014", start, "unterminated template literal");
                TokenKind::TemplateNoSub
            }
        }
    }

    fn scan_template_characters(&mut self) -> TemplateScan {
        while let Some(ch) = self.peek_at(0) {
            match ch {
                '`' => {
                    self.advance();
                    return TemplateScan::End;
                }
                '\\' => self.scan_escape(),
                '$' if self.peek_at(1) == Some('{') => {
                    self.advance();
                    self.advance();
                    return TemplateScan::Interpolation;
                }
                _ => {
                    self.advance();
                }
            }
        }
        TemplateScan::Eof
    }

    fn lex_punctuation(&mut self) -> Option<TokenKind> {
        let start = self.position;
        for &(text, kind) in PUNCTUATION {
            let blocked = kind == TokenKind::QuestionDot && self.next_is_digit(2);
            if !blocked && self.text[self.position..].starts_with(text) {
                self.position += text.len();
                return Some(kind);
            }
        }
        let ch = self.advance()?;
        self.error("E1010", start, format!("unexpected character `{ch}`"));
        None
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        let bytes = self.text.as_bytes();
        let mut position = self.position;
        let mut remaining = n;
        while remaining > 0 {
            let &byte = bytes.get(position)?;
            if byte < 0x80 {
                position += 1;
            } else {
                let ch = self.text.get(position..)?.chars().next()?;
                position += ch.len_utf8();
            }
            remaining -= 1;
        }
        let &byte = bytes.get(position)?;
        if byte < 0x80 {
            Some(byte as char)
        } else {
            self.text.get(position..)?.chars().next()
        }
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek_at(0)?;
        self.position += ch.len_utf8();
        Some(ch)
    }

    fn push(&mut self, kind: TokenKind, start: usize, newline: bool) {
        let span = Span::new(self.source, start as u32, self.position as u32);
        self.tokens.push(Token::new(kind, span, newline));
    }

    fn next_is_digit(&self, n: usize) -> bool {
        self.peek_at(n).is_some_and(|c| c.is_ascii_digit())
    }

    fn error(&mut self, code: &'static str, start: usize, message: impl Into<String>) {
        let span = Span::new(self.source, start as u32, self.position as u32);
        self.error_span(code, span, message);
    }

    fn error_span(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        let message = message.into();
        self.diagnostics.push(
            Diagnostic::error(message.clone())
                .with_code(code)
                .with_primary(span, message),
        );
    }
}

/// Rescans a `/` or `/=` token at `slash_offset` as a regular expression literal.
///
/// The parser calls this from primary-expression position, where `/` cannot be
/// division. The returned token spans the opening `/`, body, closing `/`, and flags.
pub fn rescan_regex(source: SourceId, text: &str, slash_offset: u32) -> Result<Token, Diagnostic> {
    let start = slash_offset as usize;
    if !text.get(start..).is_some_and(|rest| rest.starts_with('/')) {
        let message = "regular expression must start with `/`";
        return Err(regex_error(source, slash_offset, slash_offset + 1, message));
    }
    let body_start = start + 1;
    let mut pos = body_start;
    let mut in_class = false;
    let mut escaped = false;
    let mut closing = None;
    while let Some(ch) = text[pos..].chars().next() {
        if is_line_terminator(ch) {
            break;
        }
        pos += ch.len_utf8();
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '[' {
            in_class = true;
        } else if ch == ']' {
            in_class = false;
        } else if ch == '/' && !in_class {
            closing = Some(pos - 1);
            break;
        }
    }
    let Some(_) = closing.filter(|&closing| closing != body_start) else {
        let message = match (closing, in_class) {
            (Some(_), _) => "regular expression cannot be empty",
            (None, true) => "unterminated character class in regular expression",
            (None, false) => "unterminated regular expression",
        };
        return Err(regex_error(source, slash_offset, pos as u32, message));
    };
    let mut seen = 0u8;
    while let Some(ch) = text[pos..].chars().next() {
        if !is_ident_part(ch) {
            break;
        }
        let end = pos + ch.len_utf8();
        let Some(bit) = "dgimsuvy".find(ch).map(|i| 1u8 << i) else {
            let message = format!("invalid regular expression flag `{ch}`");
            return Err(regex_error(source, pos as u32, end as u32, message));
        };
        if seen & bit != 0 {
            let message = format!("duplicate regular expression flag `{ch}`");
            return Err(regex_error(source, pos as u32, end as u32, message));
        }
        seen |= bit;
        pos = end;
    }
    Ok(Token::new(
        TokenKind::RegExpLiteral,
        Span::new(source, slash_offset, pos as u32),
        false,
    ))
}

fn regex_error(source: SourceId, start: u32, end: u32, message: impl Into<String>) -> Diagnostic {
    let message = message.into();
    let span = Span::new(source, start, end);
    Diagnostic::error(message.clone())
        .with_code("E1016")
        .with_primary(span, message)
}

fn is_whitespace(ch: char) -> bool {
    "\u{0009}\u{000B}\u{000C}\u{0020}\u{00A0}\u{FEFF}".contains(ch)
}

fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_ident_start(ch: char) -> bool {
    ch == '$' || ch == '_' || is_xid_start(ch) || is_id_start_extra(ch)
}

fn is_ident_part(ch: char) -> bool {
    ch == '$'
        || ch == '_'
        || ch == '\u{200C}'
        || ch == '\u{200D}'
        || is_xid_continue(ch)
        || is_id_continue_extra(ch)
}

/// Unicode `ID_Start \ XID_Start` (Unicode 16 DerivedCoreProperties).
fn is_id_start_extra(ch: char) -> bool {
    matches!(
        ch,
        '\u{037A}' | '\u{0E33}' | '\u{0EB3}' | '\u{309B}' | '\u{309C}' | '\u{FC5E}'
            ..='\u{FC63}'
                | '\u{FDFA}'
                | '\u{FDFB}'
                | '\u{FE70}'
                | '\u{FE72}'
                | '\u{FE74}'
                | '\u{FE76}'
                | '\u{FE78}'
                | '\u{FE7A}'
                | '\u{FE7C}'
                | '\u{FE7E}'
                | '\u{FF9E}'
                | '\u{FF9F}'
    )
}

/// Unicode `ID_Continue \ XID_Continue` (Unicode 16 DerivedCoreProperties).
fn is_id_continue_extra(ch: char) -> bool {
    matches!(
        ch,
        '\u{037A}' | '\u{309B}' | '\u{309C}' | '\u{FC5E}'
            ..='\u{FC63}'
                | '\u{FDFA}'
                | '\u{FDFB}'
                | '\u{FE70}'
                | '\u{FE72}'
                | '\u{FE74}'
                | '\u{FE76}'
                | '\u{FE78}'
                | '\u{FE7A}'
                | '\u{FE7C}'
                | '\u{FE7E}'
    )
}
