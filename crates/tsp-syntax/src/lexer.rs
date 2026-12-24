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
            self.error_span(span, "unterminated template literal");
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
                        self.error(start, "unterminated block comment");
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
        Keyword::from_str(&self.text[start..self.position])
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
                self.error(zero, "decimal literals cannot have leading zeros");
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
            self.error(start, format!("{label} literal needs at least one digit"));
        }
        if self.peek_at(0) == Some('.') && self.next_is_digit(1) {
            let dot = self.position;
            self.advance();
            self.error(dot, format!("{label} cannot have a decimal point"));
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
                        self.error(separator, format!("invalid separator in {label}"));
                    }
                    last_was_digit = false;
                }
                Some('n') if radix != 10 && !self.peek_at(1).is_some_and(is_ident_part) => break,
                Some(ch) if radix != 10 && ch.is_ascii_alphanumeric() => {
                    let at = self.position;
                    self.advance();
                    self.error(at, format!("invalid digit `{ch}` in {label}"));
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
            self.error(start, "numeric exponent needs at least one digit");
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
            self.error(start, "BigInt literals were removed from TSP");
        } else if let Some(ch) = self.peek_at(0).filter(|&c| is_ident_start(c)) {
            let end = (self.position + ch.len_utf8()) as u32;
            let span = Span::new(self.source, self.position as u32, end);
            self.error_span(span, "unexpected identifier after numeric literal");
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
                self.error(start, "string literal cannot contain a line break");
                return TokenKind::StringLiteral;
            }
            if ch == '\\' {
                self.scan_escape();
            } else {
                self.advance();
            }
        }
        self.error(start, "unterminated string literal");
        TokenKind::StringLiteral
    }

    /// Skips a backslash escape, including line continuations.
    fn scan_escape(&mut self) {
        self.advance();
        if self.peek_at(0) == Some('\r') && self.peek_at(1) == Some('\n') {
            self.position += 2;
        } else {
            self.advance();
        }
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
                self.error_span(span, "unterminated template literal");
                TokenKind::TemplateTail
            }
            TemplateScan::Eof => {
                self.error(start, "unterminated template literal");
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
        self.error(start, format!("unexpected character `{ch}`"));
        None
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.text[self.position..].chars().nth(n)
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

    fn error(&mut self, start: usize, message: impl Into<String>) {
        let span = Span::new(self.source, start as u32, self.position as u32);
        self.error_span(span, message);
    }

    fn error_span(&mut self, span: Span, message: impl Into<String>) {
        let message = message.into();
        self.diagnostics
            .push(Diagnostic::error(message.clone()).with_primary(span, message));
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
    Diagnostic::error(message.clone()).with_primary(span, message)
}

fn is_whitespace(ch: char) -> bool {
    "\u{0009}\u{000B}\u{000C}\u{0020}\u{00A0}\u{FEFF}".contains(ch)
}

fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_ident_start(ch: char) -> bool {
    ch == '$' || ch == '_' || is_xid_start(ch)
}

fn is_ident_part(ch: char) -> bool {
    ch == '$' || ch == '_' || ch == '\u{200C}' || ch == '\u{200D}' || is_xid_continue(ch)
}
