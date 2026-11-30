use crate::diagnostic::Diagnostic;
use crate::span::Span;
use unicode_ident::{is_xid_continue, is_xid_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    Abstract,
    Annotation,
    As,
    Async,
    Await,
    Break,
    Case,
    Catch,
    Class,
    Const,
    Constructor,
    Continue,
    Debugger,
    Default,
    Declare,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    From,
    Function,
    Get,
    If,
    Implements,
    Import,
    In,
    Infer,
    InstanceOf,
    Interface,
    Let,
    Macro,
    Match,
    Namespace,
    Never,
    New,
    Null,
    Of,
    Private,
    Protected,
    Public,
    Quote,
    Readonly,
    Return,
    Set,
    Static,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Type,
    Typeof,
    Undefined,
    Unknown,
    Using,
    Var,
    Void,
    While,
    With,
    Yield,
}

impl Keyword {
    /// Whether this keyword cannot be used as a binding identifier.
    ///
    /// Contextual keywords such as `type` and `namespace` are intentionally
    /// excluded because the parser accepts them in identifier positions.
    pub const fn is_reserved_word(self) -> bool {
        matches!(
            self,
            Self::Await
                | Self::Break
                | Self::Case
                | Self::Catch
                | Self::Class
                | Self::Const
                | Self::Continue
                | Self::Debugger
                | Self::Default
                | Self::Delete
                | Self::Do
                | Self::Else
                | Self::Enum
                | Self::Export
                | Self::Extends
                | Self::False
                | Self::Finally
                | Self::For
                | Self::Function
                | Self::If
                | Self::Implements
                | Self::Import
                | Self::In
                | Self::InstanceOf
                | Self::Interface
                | Self::Let
                | Self::New
                | Self::Null
                | Self::Private
                | Self::Protected
                | Self::Public
                | Self::Return
                | Self::Static
                | Self::Super
                | Self::Switch
                | Self::This
                | Self::Throw
                | Self::True
                | Self::Try
                | Self::Typeof
                | Self::Var
                | Self::Void
                | Self::While
                | Self::With
                | Self::Yield
        )
    }

    pub fn from_word(text: &str) -> Option<Self> {
        Some(match text {
            "abstract" => Self::Abstract,
            "annotation" => Self::Annotation,
            "as" => Self::As,
            "async" => Self::Async,
            "await" => Self::Await,
            "break" => Self::Break,
            "case" => Self::Case,
            "catch" => Self::Catch,
            "class" => Self::Class,
            "const" => Self::Const,
            "constructor" => Self::Constructor,
            "continue" => Self::Continue,
            "debugger" => Self::Debugger,
            "default" => Self::Default,
            "declare" => Self::Declare,
            "delete" => Self::Delete,
            "do" => Self::Do,
            "else" => Self::Else,
            "enum" => Self::Enum,
            "export" => Self::Export,
            "extends" => Self::Extends,
            "false" => Self::False,
            "finally" => Self::Finally,
            "for" => Self::For,
            "from" => Self::From,
            "function" => Self::Function,
            "get" => Self::Get,
            "if" => Self::If,
            "implements" => Self::Implements,
            "import" => Self::Import,
            "in" => Self::In,
            "infer" => Self::Infer,
            "instanceof" => Self::InstanceOf,
            "interface" => Self::Interface,
            "let" => Self::Let,
            "macro" => Self::Macro,
            "match" => Self::Match,
            "namespace" => Self::Namespace,
            "never" => Self::Never,
            "new" => Self::New,
            "null" => Self::Null,
            "of" => Self::Of,
            "private" => Self::Private,
            "protected" => Self::Protected,
            "public" => Self::Public,
            "quote" => Self::Quote,
            "readonly" => Self::Readonly,
            "return" => Self::Return,
            "set" => Self::Set,
            "static" => Self::Static,
            "super" => Self::Super,
            "switch" => Self::Switch,
            "this" => Self::This,
            "throw" => Self::Throw,
            "true" => Self::True,
            "try" => Self::Try,
            "type" => Self::Type,
            "typeof" => Self::Typeof,
            "undefined" => Self::Undefined,
            "unknown" => Self::Unknown,
            "using" => Self::Using,
            "var" => Self::Var,
            "void" => Self::Void,
            "while" => Self::While,
            "with" => Self::With,
            "yield" => Self::Yield,
            _ => return None,
        })
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Abstract => "abstract",
            Self::Annotation => "annotation",
            Self::As => "as",
            Self::Async => "async",
            Self::Await => "await",
            Self::Break => "break",
            Self::Case => "case",
            Self::Catch => "catch",
            Self::Class => "class",
            Self::Const => "const",
            Self::Constructor => "constructor",
            Self::Continue => "continue",
            Self::Debugger => "debugger",
            Self::Default => "default",
            Self::Declare => "declare",
            Self::Delete => "delete",
            Self::Do => "do",
            Self::Else => "else",
            Self::Enum => "enum",
            Self::Export => "export",
            Self::Extends => "extends",
            Self::False => "false",
            Self::Finally => "finally",
            Self::For => "for",
            Self::From => "from",
            Self::Function => "function",
            Self::Get => "get",
            Self::If => "if",
            Self::Implements => "implements",
            Self::Import => "import",
            Self::In => "in",
            Self::Infer => "infer",
            Self::InstanceOf => "instanceof",
            Self::Interface => "interface",
            Self::Let => "let",
            Self::Macro => "macro",
            Self::Match => "match",
            Self::Namespace => "namespace",
            Self::Never => "never",
            Self::New => "new",
            Self::Null => "null",
            Self::Of => "of",
            Self::Private => "private",
            Self::Protected => "protected",
            Self::Public => "public",
            Self::Quote => "quote",
            Self::Readonly => "readonly",
            Self::Return => "return",
            Self::Set => "set",
            Self::Static => "static",
            Self::Super => "super",
            Self::Switch => "switch",
            Self::This => "this",
            Self::Throw => "throw",
            Self::True => "true",
            Self::Try => "try",
            Self::Type => "type",
            Self::Typeof => "typeof",
            Self::Undefined => "undefined",
            Self::Unknown => "unknown",
            Self::Using => "using",
            Self::Var => "var",
            Self::Void => "void",
            Self::While => "while",
            Self::With => "with",
            Self::Yield => "yield",
        }
    }
}

/// Returns true when `text` is a keyword that cannot be used as a binding
/// identifier.
pub fn is_reserved_word(text: &str) -> bool {
    Keyword::from_word(text).is_some_and(Keyword::is_reserved_word)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Punctuation {
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Comma,
    Dot,
    Semicolon,
    Colon,
    Question,
    QuestionDot,
    At,
    Arrow,
    Ellipsis,
    Assign,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    StarStarAssign,
    AmpersandAmpersandAssign,
    PipePipeAssign,
    QuestionQuestionAssign,
    AmpersandAssign,
    PipeAssign,
    CaretAssign,
    Equal,
    StrictEqual,
    NotEqual,
    StrictNotEqual,
    Less,
    LessEqual,
    LessLessAssign,
    Greater,
    GreaterEqual,
    GreaterGreaterAssign,
    GreaterGreaterGreaterAssign,
    AmpersandAmpersand,
    PipePipe,
    QuestionQuestion,
    Ampersand,
    Pipe,
    Caret,
    Tilde,
    Bang,
    PlusPlus,
    MinusMinus,
}

impl Punctuation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LeftParen => "(",
            Self::RightParen => ")",
            Self::LeftBrace => "{",
            Self::RightBrace => "}",
            Self::LeftBracket => "[",
            Self::RightBracket => "]",
            Self::Comma => ",",
            Self::Dot => ".",
            Self::Semicolon => ";",
            Self::Colon => ":",
            Self::Question => "?",
            Self::QuestionDot => "?.",
            Self::At => "@",
            Self::Arrow => "=>",
            Self::Ellipsis => "...",
            Self::Assign => "=",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Percent => "%",
            Self::StarStar => "**",
            Self::PlusAssign => "+=",
            Self::MinusAssign => "-=",
            Self::StarAssign => "*=",
            Self::SlashAssign => "/=",
            Self::PercentAssign => "%=",
            Self::StarStarAssign => "**=",
            Self::AmpersandAmpersandAssign => "&&=",
            Self::PipePipeAssign => "||=",
            Self::QuestionQuestionAssign => "??=",
            Self::AmpersandAssign => "&=",
            Self::PipeAssign => "|=",
            Self::CaretAssign => "^=",
            Self::Equal => "==",
            Self::StrictEqual => "===",
            Self::NotEqual => "!=",
            Self::StrictNotEqual => "!==",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::LessLessAssign => "<<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::GreaterGreaterAssign => ">>=",
            Self::GreaterGreaterGreaterAssign => ">>>=",
            Self::AmpersandAmpersand => "&&",
            Self::PipePipe => "||",
            Self::QuestionQuestion => "??",
            Self::Ampersand => "&",
            Self::Pipe => "|",
            Self::Caret => "^",
            Self::Tilde => "~",
            Self::Bang => "!",
            Self::PlusPlus => "++",
            Self::MinusMinus => "--",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Identifier,
    Number,
    BigInt,
    String,
    Template,
    Keyword(Keyword),
    Punctuation(Punctuation),
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
    pub span: Span,
    pub line_break_before: bool,
}

pub fn tokenize(source: &str) -> Result<Vec<Token>, Vec<Diagnostic>> {
    let mut tokens = Vec::new();
    Lexer::new(source).tokenize(&mut tokens)?;
    Ok(tokens)
}

#[derive(Clone)]
pub(crate) struct LexedTokens {
    pub tokens: Vec<Token>,
    pub error: Option<Diagnostic>,
}

pub(crate) fn tokenize_for_parser(source: &str, offset: usize) -> LexedTokens {
    let mut tokens = Vec::new();
    let mut error = Lexer::new(source)
        .tokenize(&mut tokens)
        .err()
        .map(|mut errors| {
            // Scanning stops at the first ill-formed token or comment.
            errors.remove(0)
        });
    if error.is_some() {
        let end = tokens.last().map_or(0, |token| token.span.end);
        tokens.push(Token {
            kind: TokenKind::Eof,
            text: String::new(),
            span: Span::empty(end),
            line_break_before: false,
        });
    }
    if offset != 0 {
        for span in tokens
            .iter_mut()
            .map(|token| &mut token.span)
            .chain(error.iter_mut().map(|diagnostic| &mut diagnostic.span))
        {
            *span = Span::new(span.start + offset, span.end + offset);
        }
    }
    LexedTokens { tokens, error }
}

struct Lexer<'source> {
    source: &'source str,
    position: usize,
}

#[derive(Debug, Clone, Copy)]
enum UnicodeEscape {
    Scalar(char),
    HighSurrogate(u16),
    LowSurrogate(u16),
}

impl<'source> Lexer<'source> {
    fn new(source: &'source str) -> Self {
        Self {
            source,
            position: 0,
        }
    }

    fn tokenize(mut self, tokens: &mut Vec<Token>) -> Result<(), Vec<Diagnostic>> {
        loop {
            let line_break_before = self.skip_trivia()?;
            let start = self.position;

            let Some(character) = self.peek_char() else {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    text: String::new(),
                    span: Span::empty(start),
                    line_break_before,
                });
                return Ok(());
            };

            let token = if is_identifier_start(character) || character == '\\' {
                self.lex_identifier()?
            } else if character.is_ascii_digit()
                || (character == '.'
                    && self
                        .peek_next_char()
                        .is_some_and(|next| next.is_ascii_digit()))
            {
                self.lex_number()?
            } else if character == '"' || character == '\'' {
                self.lex_string(character)?
            } else if character == '`' {
                self.lex_template()?
            } else {
                self.lex_punctuation()?
            };

            tokens.push(Token {
                line_break_before,
                ..token
            });
        }
    }

    fn skip_trivia(&mut self) -> Result<bool, Vec<Diagnostic>> {
        let mut line_break = false;

        loop {
            match self.peek_char() {
                Some(character) if character.is_whitespace() => {
                    if is_line_terminator(character) {
                        line_break = true;
                    }
                    self.advance_char();
                }
                Some('/') if self.peek_next_char() == Some('/') => {
                    self.advance_char();
                    self.advance_char();
                    while let Some(character) = self.peek_char() {
                        if is_line_terminator(character) {
                            break;
                        }
                        self.advance_char();
                    }
                    line_break = true;
                }
                Some('/') if self.peek_next_char() == Some('*') => {
                    let start = self.position;
                    self.advance_char();
                    self.advance_char();
                    let mut closed = false;

                    while let Some(character) = self.advance_char() {
                        if is_line_terminator(character) {
                            line_break = true;
                        }
                        if character == '*' && self.peek_char() == Some('/') {
                            self.advance_char();
                            closed = true;
                            break;
                        }
                    }

                    if !closed {
                        return Err(vec![Diagnostic::error(
                            Span::new(start, self.position),
                            "unterminated block comment",
                        )]);
                    }
                }
                _ => return Ok(line_break),
            }
        }
    }

    fn lex_identifier(&mut self) -> Result<Token, Vec<Diagnostic>> {
        let start = self.position;
        let mut text = String::new();
        let mut escaped = false;
        let mut is_first = true;

        loop {
            if self.peek_char() == Some('\\') {
                let escape_start = self.position;
                let character = self.lex_identifier_escape(start)?;
                let valid = if is_first {
                    is_identifier_start(character)
                } else {
                    is_identifier_continue(character)
                };
                if !valid {
                    return Err(vec![Diagnostic::error(
                        Span::new(escape_start, self.position),
                        if is_first {
                            "a Unicode escape at the start of an identifier must produce an identifier-start character"
                        } else {
                            "a Unicode escape in an identifier must produce an identifier-continue character"
                        },
                    )]);
                }
                text.push(character);
                escaped = true;
                is_first = false;
                continue;
            }

            let Some(character) = self.peek_char() else {
                break;
            };
            let valid = if is_first {
                is_identifier_start(character)
            } else {
                is_identifier_continue(character)
            };
            if !valid {
                break;
            }
            self.advance_char();
            text.push(character);
            is_first = false;
        }

        let kind = if escaped {
            TokenKind::Identifier
        } else {
            Keyword::from_word(&text)
                .map(TokenKind::Keyword)
                .unwrap_or(TokenKind::Identifier)
        };

        Ok(Token {
            kind,
            text,
            span: Span::new(start, self.position),
            line_break_before: false,
        })
    }

    fn lex_number(&mut self) -> Result<Token, Vec<Diagnostic>> {
        let start = self.position;

        if self.peek_char() == Some('.') {
            self.advance_char();
            self.consume_digits(10, "decimal fraction")?;
            if matches!(self.peek_char(), Some('e' | 'E')) {
                self.consume_exponent()?;
            }
            if self.peek_char() == Some('n') {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position + 1),
                    "BigInt literals cannot contain a decimal point or exponent",
                )]);
            }
            self.reject_identifier_after_number()?;
            return Ok(self.number_token(start, TokenKind::Number));
        }

        if self.peek_char() == Some('0') {
            match self.peek_next_char() {
                Some('b' | 'B') => {
                    return self.lex_radix_number(start, 2, "binary literal");
                }
                Some('o' | 'O') => {
                    return self.lex_radix_number(start, 8, "octal literal");
                }
                Some('x' | 'X') => {
                    return self.lex_radix_number(start, 16, "hexadecimal literal");
                }
                _ => {}
            }
        }

        let integer_start = self.position;
        self.consume_decimal_integer()?;
        let integer_text = &self.source[integer_start..self.position];
        let mut is_integer = true;

        if self.peek_char() == Some('.') {
            is_integer = false;
            self.advance_char();
            if self.peek_char() == Some('_') {
                return Err(vec![Diagnostic::error(
                    Span::new(self.position, self.position + 1),
                    "a numeric separator must be between digits",
                )]);
            }
            if self
                .peek_char()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.consume_digits(10, "decimal fraction")?;
            }
        }

        if matches!(self.peek_char(), Some('e' | 'E')) {
            is_integer = false;
            self.consume_exponent()?;
        }

        if self.peek_char() == Some('n') {
            if !is_integer {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position + 1),
                    "BigInt literals cannot contain a decimal point or exponent",
                )]);
            }
            if integer_text.len() > 1 && integer_text.starts_with('0') {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position + 1),
                    "a BigInt literal with more than one decimal digit cannot have a leading zero",
                )]);
            }
            self.advance_char();
            self.reject_identifier_after_number()?;
            return Ok(self.number_token(start, TokenKind::BigInt));
        }

        self.reject_identifier_after_number()?;
        Ok(self.number_token(start, TokenKind::Number))
    }

    fn consume_decimal_integer(&mut self) -> Result<(), Vec<Diagnostic>> {
        if self.peek_char() == Some('0') {
            self.advance_char();
            if self.peek_char() == Some('_') {
                return Err(vec![Diagnostic::error(
                    Span::new(self.position, self.position + 1),
                    "a numeric separator cannot follow a leading zero",
                )]);
            }
            if self
                .peek_char()
                .is_some_and(|character| character.is_ascii_digit())
            {
                return Err(vec![Diagnostic::error(
                    Span::new(self.position - 1, self.position + 1),
                    "a decimal integer with more than one digit cannot have a leading zero",
                )]);
            }
            return Ok(());
        }

        self.consume_digits(10, "decimal integer")?;
        Ok(())
    }

    fn consume_exponent(&mut self) -> Result<(), Vec<Diagnostic>> {
        let exponent_start = self.position;
        self.advance_char();
        if matches!(self.peek_char(), Some('+' | '-')) {
            self.advance_char();
        }
        if self.peek_char() == Some('_') {
            return Err(vec![Diagnostic::error(
                Span::new(self.position, self.position + 1),
                "a numeric separator must be between digits in an exponent",
            )]);
        }
        if !self
            .peek_char()
            .is_some_and(|character| character.is_ascii_digit())
        {
            return Err(vec![Diagnostic::error(
                Span::new(exponent_start, self.position),
                "a numeric exponent must contain at least one decimal digit",
            )]);
        }
        self.consume_digits(10, "numeric exponent")?;
        Ok(())
    }

    fn lex_radix_number(
        &mut self,
        start: usize,
        radix: u32,
        description: &str,
    ) -> Result<Token, Vec<Diagnostic>> {
        self.advance_char();
        self.advance_char();
        let digits = self.consume_digits(radix, description)?;
        if digits == 0 {
            if let Some(character) = self.peek_char().filter(char::is_ascii_alphanumeric) {
                return Err(vec![Diagnostic::error(
                    Span::new(self.position, self.position + character.len_utf8()),
                    format!("invalid digit `{character}` in a {description}"),
                )]);
            }
            return Err(vec![Diagnostic::error(
                Span::new(start, self.position),
                format!("a {description} requires at least one digit after its prefix"),
            )]);
        }

        if self.peek_char() == Some('.') {
            return Err(vec![Diagnostic::error(
                Span::new(start, self.position + 1),
                format!("a {description} cannot contain a decimal point"),
            )]);
        }

        let kind = if self.peek_char() == Some('n') {
            self.advance_char();
            TokenKind::BigInt
        } else {
            TokenKind::Number
        };
        if let Some(character) = self
            .peek_char()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        {
            return Err(vec![Diagnostic::error(
                Span::new(self.position, self.position + character.len_utf8()),
                format!("invalid digit `{character}` in a {description}"),
            )]);
        }
        self.reject_identifier_after_number()?;

        Ok(self.number_token(start, kind))
    }

    fn consume_digits(&mut self, radix: u32, description: &str) -> Result<usize, Vec<Diagnostic>> {
        let mut digits = 0usize;

        loop {
            let Some(character) = self.peek_char() else {
                return Ok(digits);
            };
            if character.is_digit(radix) {
                self.advance_char();
                digits += 1;
                continue;
            }
            if character != '_' {
                return Ok(digits);
            }

            let separator_start = self.position;
            if digits == 0 {
                return Err(vec![Diagnostic::error(
                    Span::new(separator_start, separator_start + 1),
                    format!("a numeric separator in a {description} must be between digits"),
                )]);
            }
            self.advance_char();
            if self.peek_char().is_none_or(|next| !next.is_digit(radix)) {
                return Err(vec![Diagnostic::error(
                    Span::new(separator_start, self.position),
                    format!("a numeric separator in a {description} must be between digits"),
                )]);
            }
        }
    }

    fn reject_identifier_after_number(&self) -> Result<(), Vec<Diagnostic>> {
        let Some(character) = self.peek_char() else {
            return Ok(());
        };
        if character == '\\' || character.is_ascii_digit() || is_identifier_start(character) {
            return Err(vec![Diagnostic::error(
                Span::new(self.position, self.position + character.len_utf8()),
                "a numeric literal must be separated from a following identifier",
            )]);
        }
        Ok(())
    }

    fn number_token(&self, start: usize, kind: TokenKind) -> Token {
        Token {
            kind,
            text: self.source[start..self.position].to_owned(),
            span: Span::new(start, self.position),
            line_break_before: false,
        }
    }

    fn lex_identifier_escape(&mut self, _identifier_start: usize) -> Result<char, Vec<Diagnostic>> {
        let escape_start = self.position;
        self.advance_char();
        if self.advance_char() != Some('u') {
            return Err(vec![Diagnostic::error(
                Span::new(escape_start, self.position),
                "an identifier escape must start with `\\u`",
            )]);
        }
        match self.lex_unicode_escape_value(escape_start)? {
            UnicodeEscape::Scalar(character) => Ok(character),
            UnicodeEscape::HighSurrogate(_) | UnicodeEscape::LowSurrogate(_) => {
                Err(vec![Diagnostic::error(
                    Span::new(escape_start, self.position),
                    "an identifier escape must be a Unicode scalar value",
                )])
            }
        }
    }

    fn lex_string(&mut self, quote: char) -> Result<Token, Vec<Diagnostic>> {
        let start = self.position;
        self.advance_char();
        let mut value = String::new();

        loop {
            let Some(character) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position),
                    "unterminated string literal",
                )]);
            };

            if character == quote {
                break;
            }

            if is_line_terminator(character) {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position),
                    "string literals cannot contain an unescaped line break",
                )]);
            }

            if character != '\\' {
                value.push(character);
                continue;
            }

            let Some(escaped) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position),
                    "unterminated string escape",
                )]);
            };

            match escaped {
                'b' => value.push('\u{0008}'),
                'f' => value.push('\u{000C}'),
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                'v' => value.push('\u{000B}'),
                '0' => {
                    if self
                        .peek_char()
                        .is_some_and(|character| character.is_ascii_digit())
                    {
                        return Err(vec![Diagnostic::error(
                            Span::new(self.position, self.position + 1),
                            "legacy octal escapes are not allowed in modules",
                        )]);
                    }
                    value.push('\0');
                }
                '1'..='9' => {
                    return Err(vec![Diagnostic::error(
                        Span::new(self.position - escaped.len_utf8(), self.position),
                        "legacy numeric escapes are not allowed in modules",
                    )]);
                }
                '\\' => value.push('\\'),
                '\'' => value.push('\''),
                '"' => value.push('"'),
                '`' => value.push('`'),
                'x' => value.push(self.lex_hex_escape(start)?),
                'u' => self.lex_string_unicode_escape(start, &mut value)?,
                '\n' | '\u{2028}' | '\u{2029}' => {}
                '\r' => {
                    if self.peek_char() == Some('\n') {
                        self.advance_char();
                    }
                }
                other => value.push(other),
            }
        }

        Ok(Token {
            kind: TokenKind::String,
            text: value,
            span: Span::new(start, self.position),
            line_break_before: false,
        })
    }

    fn lex_hex_escape(&mut self, string_start: usize) -> Result<char, Vec<Diagnostic>> {
        let digits_start = self.position;
        let mut value = 0u32;
        for _ in 0..2 {
            let Some(character) = self.peek_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(string_start, self.position),
                    "unterminated hexadecimal escape",
                )]);
            };
            let Some(digit) = character.to_digit(16) else {
                return Err(vec![Diagnostic::error(
                    Span::new(digits_start, self.position + character.len_utf8()),
                    "a hexadecimal escape must contain exactly two hexadecimal digits",
                )]);
            };
            value = value * 16 + digit;
            self.advance_char();
        }
        char::from_u32(value).ok_or_else(|| {
            vec![Diagnostic::error(
                Span::new(digits_start, self.position),
                "invalid hexadecimal escape",
            )]
        })
    }

    fn lex_string_unicode_escape(
        &mut self,
        _string_start: usize,
        value: &mut String,
    ) -> Result<(), Vec<Diagnostic>> {
        let escape_start = self.position.saturating_sub(2);
        match self.lex_unicode_escape_value(escape_start)? {
            UnicodeEscape::Scalar(character) => {
                value.push(character);
            }
            UnicodeEscape::HighSurrogate(high) => {
                if self.peek_char() != Some('\\') || self.peek_next_char() != Some('u') {
                    return Err(vec![Diagnostic::error(
                        Span::new(escape_start, self.position),
                        "a high surrogate escape must be followed by a low surrogate escape",
                    )]);
                }
                self.advance_char();
                self.advance_char();
                let low_escape_start = self.position.saturating_sub(2);
                let low = match self.lex_unicode_escape_value(low_escape_start)? {
                    UnicodeEscape::LowSurrogate(low) => low,
                    _ => {
                        return Err(vec![Diagnostic::error(
                            Span::new(escape_start, self.position),
                            "a high surrogate escape must be followed by a low surrogate escape",
                        )])
                    }
                };
                let scalar = 0x1_0000 + (((high as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
                let character = char::from_u32(scalar).ok_or_else(|| {
                    vec![Diagnostic::error(
                        Span::new(escape_start, self.position),
                        "invalid surrogate pair",
                    )]
                })?;
                value.push(character);
            }
            UnicodeEscape::LowSurrogate(_) => {
                return Err(vec![Diagnostic::error(
                    Span::new(escape_start, self.position),
                    "a low surrogate escape must follow a high surrogate escape",
                )]);
            }
        }
        Ok(())
    }

    fn lex_template(&mut self) -> Result<Token, Vec<Diagnostic>> {
        let start = self.position;
        self.advance_char();
        let content_start = self.position;

        loop {
            let Some(character) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position),
                    "unterminated template literal",
                )]);
            };

            match character {
                '\\' => {
                    let _ = self.advance_char().ok_or_else(|| {
                        vec![Diagnostic::error(
                            Span::new(start, self.position),
                            "unterminated template escape",
                        )]
                    })?;
                }
                '`' => {
                    let content_end = self.position - 1;
                    return Ok(Token {
                        kind: TokenKind::Template,
                        text: self.source[content_start..content_end].to_owned(),
                        span: Span::new(start, self.position),
                        line_break_before: false,
                    });
                }
                '$' if self.peek_char() == Some('{') => {
                    self.advance_char();
                    self.skip_template_interpolation(start)?;
                }
                _ => {}
            }
        }
    }

    fn skip_template_interpolation(
        &mut self,
        template_start: usize,
    ) -> Result<(), Vec<Diagnostic>> {
        let mut depth = 0usize;

        loop {
            let Some(character) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(template_start, self.position),
                    "unterminated template interpolation",
                )]);
            };

            match character {
                '"' | '\'' => self.skip_quoted_string(character, template_start)?,
                '`' => self.skip_nested_template(template_start)?,
                '/' if self.peek_char() == Some('/') => {
                    self.advance_char();
                    while let Some(character) = self.peek_char() {
                        if is_line_terminator(character) {
                            break;
                        }
                        self.advance_char();
                    }
                }
                '/' if self.peek_char() == Some('*') => {
                    self.advance_char();
                    let mut closed = false;
                    while let Some(character) = self.advance_char() {
                        if character == '*' && self.peek_char() == Some('/') {
                            self.advance_char();
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        return Err(vec![Diagnostic::error(
                            Span::new(template_start, self.position),
                            "unterminated block comment in template interpolation",
                        )]);
                    }
                }
                '{' => depth += 1,
                '}' if depth == 0 => return Ok(()),
                '}' => depth -= 1,
                _ => {}
            }
        }
    }

    fn skip_nested_template(&mut self, template_start: usize) -> Result<(), Vec<Diagnostic>> {
        loop {
            let Some(character) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(template_start, self.position),
                    "unterminated nested template literal",
                )]);
            };
            match character {
                '\\' => {
                    let _ = self.advance_char().ok_or_else(|| {
                        vec![Diagnostic::error(
                            Span::new(template_start, self.position),
                            "unterminated nested template escape",
                        )]
                    })?;
                }
                '`' => return Ok(()),
                '$' if self.peek_char() == Some('{') => {
                    self.advance_char();
                    self.skip_template_interpolation(template_start)?;
                }
                _ => {}
            }
        }
    }

    fn skip_quoted_string(
        &mut self,
        quote: char,
        template_start: usize,
    ) -> Result<(), Vec<Diagnostic>> {
        loop {
            let Some(character) = self.advance_char() else {
                return Err(vec![Diagnostic::error(
                    Span::new(template_start, self.position),
                    "unterminated string in template interpolation",
                )]);
            };
            match character {
                '\\' => {
                    let _ = self.advance_char().ok_or_else(|| {
                        vec![Diagnostic::error(
                            Span::new(template_start, self.position),
                            "unterminated string escape in template interpolation",
                        )]
                    })?;
                }
                character if character == quote => return Ok(()),
                character if is_line_terminator(character) => {
                    return Err(vec![Diagnostic::error(
                        Span::new(template_start, self.position),
                        "string literals cannot contain an unescaped line break",
                    )]);
                }
                _ => {}
            }
        }
    }

    fn lex_unicode_escape_value(
        &mut self,
        escape_start: usize,
    ) -> Result<UnicodeEscape, Vec<Diagnostic>> {
        if self.peek_char() == Some('{') {
            self.advance_char();
            let digits_start = self.position;
            while self
                .peek_char()
                .is_some_and(|character| character.is_ascii_hexdigit())
            {
                self.advance_char();
            }
            let digits = &self.source[digits_start..self.position];
            if self.peek_char() != Some('}') || digits.is_empty() {
                return Err(vec![Diagnostic::error(
                    Span::new(escape_start, self.position),
                    "invalid Unicode escape; expected `\\u{...}`",
                )]);
            }
            self.advance_char();
            let value = u32::from_str_radix(digits, 16).ok().ok_or_else(|| {
                vec![Diagnostic::error(
                    Span::new(digits_start, self.position),
                    "invalid Unicode escape",
                )]
            })?;
            return char::from_u32(value)
                .map(UnicodeEscape::Scalar)
                .ok_or_else(|| {
                    vec![Diagnostic::error(
                        Span::new(digits_start, self.position),
                        "invalid Unicode code point",
                    )]
                });
        }

        let digits_start = self.position;
        for _ in 0..4 {
            if !self
                .peek_char()
                .is_some_and(|character| character.is_ascii_hexdigit())
            {
                return Err(vec![Diagnostic::error(
                    Span::new(digits_start, self.position),
                    "invalid Unicode escape; expected four hexadecimal digits",
                )]);
            }
            self.advance_char();
        }

        let code_unit = u32::from_str_radix(&self.source[digits_start..self.position], 16)
            .ok()
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    Span::new(digits_start, self.position),
                    "invalid Unicode escape",
                )]
            })? as u16;
        Ok(match code_unit {
            0xD800..=0xDBFF => UnicodeEscape::HighSurrogate(code_unit),
            0xDC00..=0xDFFF => UnicodeEscape::LowSurrogate(code_unit),
            _ => UnicodeEscape::Scalar(
                char::from_u32(code_unit as u32).expect("non-surrogate u16 is a scalar value"),
            ),
        })
    }

    fn lex_punctuation(&mut self) -> Result<Token, Vec<Diagnostic>> {
        const MULTI_CHARACTER: &[(&str, Punctuation)] = &[
            ("===", Punctuation::StrictEqual),
            ("!==", Punctuation::StrictNotEqual),
            ("?.", Punctuation::QuestionDot),
            ("<<=", Punctuation::LessLessAssign),
            (">>>=", Punctuation::GreaterGreaterGreaterAssign),
            (">>=", Punctuation::GreaterGreaterAssign),
            ("**=", Punctuation::StarStarAssign),
            ("&&=", Punctuation::AmpersandAmpersandAssign),
            ("||=", Punctuation::PipePipeAssign),
            ("??=", Punctuation::QuestionQuestionAssign),
            ("&=", Punctuation::AmpersandAssign),
            ("|=", Punctuation::PipeAssign),
            ("^=", Punctuation::CaretAssign),
            ("...", Punctuation::Ellipsis),
            ("=>", Punctuation::Arrow),
            ("==", Punctuation::Equal),
            ("!=", Punctuation::NotEqual),
            ("<=", Punctuation::LessEqual),
            (">=", Punctuation::GreaterEqual),
            ("&&", Punctuation::AmpersandAmpersand),
            ("||", Punctuation::PipePipe),
            ("??", Punctuation::QuestionQuestion),
            ("**", Punctuation::StarStar),
            ("+=", Punctuation::PlusAssign),
            ("-=", Punctuation::MinusAssign),
            ("*=", Punctuation::StarAssign),
            ("/=", Punctuation::SlashAssign),
            ("%=", Punctuation::PercentAssign),
            ("++", Punctuation::PlusPlus),
            ("--", Punctuation::MinusMinus),
        ];

        let start = self.position;
        for (text, punctuation) in MULTI_CHARACTER {
            if self.source[self.position..].starts_with(text) {
                if *punctuation == Punctuation::QuestionDot
                    && self.source[self.position + text.len()..]
                        .chars()
                        .next()
                        .is_some_and(|character| character.is_ascii_digit())
                {
                    continue;
                }
                self.position += text.len();
                return Ok(Token {
                    kind: TokenKind::Punctuation(*punctuation),
                    text: (*text).to_owned(),
                    span: Span::new(start, self.position),
                    line_break_before: false,
                });
            }
        }

        let character = self.advance_char().expect("caller checked for EOF");
        let punctuation = match character {
            '(' => Punctuation::LeftParen,
            ')' => Punctuation::RightParen,
            '{' => Punctuation::LeftBrace,
            '}' => Punctuation::RightBrace,
            '[' => Punctuation::LeftBracket,
            ']' => Punctuation::RightBracket,
            ',' => Punctuation::Comma,
            '.' => Punctuation::Dot,
            ';' => Punctuation::Semicolon,
            ':' => Punctuation::Colon,
            '?' => Punctuation::Question,
            '@' => Punctuation::At,
            '=' => Punctuation::Assign,
            '+' => Punctuation::Plus,
            '-' => Punctuation::Minus,
            '*' => Punctuation::Star,
            '/' => Punctuation::Slash,
            '%' => Punctuation::Percent,
            '<' => Punctuation::Less,
            '>' => Punctuation::Greater,
            '&' => Punctuation::Ampersand,
            '|' => Punctuation::Pipe,
            '^' => Punctuation::Caret,
            '~' => Punctuation::Tilde,
            '!' => Punctuation::Bang,
            _ => {
                return Err(vec![Diagnostic::error(
                    Span::new(start, self.position),
                    format!("unexpected character `{character}`"),
                )]);
            }
        };

        Ok(Token {
            kind: TokenKind::Punctuation(punctuation),
            text: punctuation.as_str().to_owned(),
            span: Span::new(start, self.position),
            line_break_before: false,
        })
    }

    fn peek_char(&self) -> Option<char> {
        self.source[self.position..].chars().next()
    }

    fn peek_next_char(&self) -> Option<char> {
        self.source[self.position..].chars().nth(1)
    }

    fn advance_char(&mut self) -> Option<char> {
        let character = self.peek_char()?;
        self.position += character.len_utf8();
        Some(character)
    }
}

fn is_identifier_start(character: char) -> bool {
    character == '_' || character == '$' || is_xid_start(character)
}

fn is_identifier_continue(character: char) -> bool {
    character == '_'
        || character == '$'
        || character == '\u{200C}'
        || character == '\u{200D}'
        || is_xid_continue(character)
}

fn is_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}
