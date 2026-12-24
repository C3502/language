//! Token model for the TSP lexer.
//!
//! Defines [`Keyword`], [`TokenKind`], and [`Token`]. This module only
//! describes lexical categories and source spans; it contains no scanning
//! logic and no parser state.

use std::fmt;

use tsp_diagnostics::Span;

macro_rules! keywords {
    ($($variant:ident => $text:literal),* $(,)?) => {
        /// A reserved or contextual TSP keyword (grammar.ebnf 4.1 `Keyword`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Keyword {
            $($variant,)*
        }

        impl Keyword {
            /// Looks up a keyword by its exact spelling.
            #[allow(clippy::should_implement_trait)]
            pub fn from_str(text: &str) -> Option<Self> {
                Some(match text {
                    $($text => Self::$variant,)*
                    _ => return None,
                })
            }

            /// Returns the keyword spelling.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)*
                }
            }
        }
    };
}

keywords! {
    Abstract => "abstract",
    Annotation => "annotation",
    As => "as",
    Async => "async",
    Await => "await",
    Break => "break",
    Catch => "catch",
    Class => "class",
    Const => "const",
    Constructor => "constructor",
    Continue => "continue",
    Declare => "declare",
    Default => "default",
    Do => "do",
    Else => "else",
    Enum => "enum",
    Export => "export",
    Extends => "extends",
    False => "false",
    Finally => "finally",
    For => "for",
    From => "from",
    Function => "function",
    Get => "get",
    Global => "global",
    If => "if",
    Implements => "implements",
    Import => "import",
    In => "in",
    Infer => "infer",
    Instanceof => "instanceof",
    Interface => "interface",
    Let => "let",
    Macro => "macro",
    Match => "match",
    Namespace => "namespace",
    Never => "never",
    New => "new",
    Null => "null",
    Of => "of",
    Private => "private",
    Protected => "protected",
    Public => "public",
    Quote => "quote",
    Readonly => "readonly",
    Return => "return",
    Set => "set",
    Static => "static",
    Super => "super",
    This => "this",
    True => "true",
    Try => "try",
    Type => "type",
    Typeof => "typeof",
    Undefined => "undefined",
    Unknown => "unknown",
    Using => "using",
    Void => "void",
    While => "while",
    Yield => "yield",
}

impl Keyword {
    /// Whether this keyword is in grammar.ebnf 4.1 `ReservedKeyword`.
    ///
    /// Contextual keywords such as `get`, `from`, `type`, and `match` return
    /// `false` and may appear as identifiers outside their grammar positions.
    pub const fn is_reserved(self) -> bool {
        matches!(
            self,
            Self::Await
                | Self::Break
                | Self::Catch
                | Self::Class
                | Self::Const
                | Self::Continue
                | Self::Default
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
                | Self::Instanceof
                | Self::Interface
                | Self::Let
                | Self::Never
                | Self::New
                | Self::Null
                | Self::Private
                | Self::Protected
                | Self::Public
                | Self::Return
                | Self::Static
                | Self::Super
                | Self::This
                | Self::True
                | Self::Try
                | Self::Typeof
                | Self::Undefined
                | Self::Unknown
                | Self::Void
                | Self::While
                | Self::Yield
        )
    }
}

impl fmt::Display for Keyword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lexical category of a TSP token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    // Delimiters
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,

    // Punctuation
    Comma,
    Dot,
    Semicolon,
    Colon,
    Question,
    QuestionDot,
    QuestionDotBracket,
    At,
    Ellipsis,

    // Assignment, arithmetic, and bitwise operators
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
    AmpAssign,
    PipeAssign,
    CaretAssign,
    AmpAmpAssign,
    PipePipeAssign,
    QuestionQuestionAssign,

    // Comparison, logical, and update operators
    Equal,
    StrictEqual,
    NotEqual,
    StrictNotEqual,
    Less,
    LessEqual,
    LessLess,
    LessLessAssign,
    Greater,
    GreaterEqual,
    GreaterGreater,
    GreaterGreaterAssign,
    GreaterGreaterGreater,
    GreaterGreaterGreaterAssign,
    AmpAmp,
    PipePipe,
    QuestionQuestion,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    PlusPlus,
    MinusMinus,
    Arrow,

    // Literals
    IntLiteral,
    FloatLiteral,
    StringLiteral,
    RegExpLiteral,

    // Template literal parts
    TemplateNoSub,
    TemplateHead,
    TemplateMiddle,
    TemplateTail,

    // Names and markers
    Ident,
    Keyword(Keyword),
    Eof,
}

impl fmt::Display for TokenKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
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
            Self::QuestionDotBracket => "?.[",
            Self::At => "@",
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
            Self::AmpAssign => "&=",
            Self::PipeAssign => "|=",
            Self::CaretAssign => "^=",
            Self::AmpAmpAssign => "&&=",
            Self::PipePipeAssign => "||=",
            Self::QuestionQuestionAssign => "??=",
            Self::Equal => "==",
            Self::StrictEqual => "===",
            Self::NotEqual => "!=",
            Self::StrictNotEqual => "!==",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::LessLess => "<<",
            Self::LessLessAssign => "<<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::GreaterGreater => ">>",
            Self::GreaterGreaterAssign => ">>=",
            Self::GreaterGreaterGreater => ">>>",
            Self::GreaterGreaterGreaterAssign => ">>>=",
            Self::AmpAmp => "&&",
            Self::PipePipe => "||",
            Self::QuestionQuestion => "??",
            Self::Amp => "&",
            Self::Pipe => "|",
            Self::Caret => "^",
            Self::Tilde => "~",
            Self::Bang => "!",
            Self::PlusPlus => "++",
            Self::MinusMinus => "--",
            Self::Arrow => "=>",
            Self::IntLiteral => "IntLiteral",
            Self::FloatLiteral => "FloatLiteral",
            Self::StringLiteral => "StringLiteral",
            Self::RegExpLiteral => "RegExpLiteral",
            Self::TemplateNoSub => "TemplateNoSub",
            Self::TemplateHead => "TemplateHead",
            Self::TemplateMiddle => "TemplateMiddle",
            Self::TemplateTail => "TemplateTail",
            Self::Ident => "Ident",
            Self::Keyword(keyword) => return write!(f, "Keyword({keyword})"),
            Self::Eof => "Eof",
        };
        f.write_str(text)
    }
}

/// A single lexical token with its source span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub preceded_by_newline: bool,
}

impl Token {
    /// Creates a token with its kind, source span, and newline flag.
    pub const fn new(kind: TokenKind, span: Span, preceded_by_newline: bool) -> Self {
        Self {
            kind,
            span,
            preceded_by_newline,
        }
    }
}
