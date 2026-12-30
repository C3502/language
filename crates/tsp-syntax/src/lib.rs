//! Syntax front-end for TSP.
//!
//! Exposes the token model, a single-pass lexer, and the immutable syntax AST
//! that mirrors grammar.ebnf. The recursive-descent + Pratt parser in
//! [`parser`] turns source text into a [`SourceFile`](ast::SourceFile) plus
//! diagnostics.

pub mod ast;
pub mod doc_comment;
pub mod lexer;
pub mod parser;
pub mod token;
pub mod visit;

mod string;
pub use string::{decode_string_literal, decode_template_text};

pub use doc_comment::{DocBlock, DocCommentIndex};
pub use lexer::rescan_regex;
pub use parser::{parse, parse_declaration, ParseResult};
pub use token::{Keyword, Token, TokenKind};

use tsp_diagnostics::{DiagnosticBag, SourceId};

/// Result of lexing one source file.
#[derive(Debug, Clone, Default)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub diagnostics: DiagnosticBag,
}

impl LexResult {
    /// Creates a lexical result from its token stream and diagnostics.
    pub fn new(tokens: Vec<Token>, diagnostics: DiagnosticBag) -> Self {
        Self {
            tokens,
            diagnostics,
        }
    }
}

/// Tokenizes `text` belonging to `source`.
///
/// The returned token stream always ends with [`TokenKind::Eof`].
pub fn lex(source: SourceId, text: &str) -> LexResult {
    lexer::Lexer::new(source, text).run()
}
