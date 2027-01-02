//! Recursive-descent and Pratt parser for TSP (grammar.ebnf 4.2–4.8).
//!
//! This module owns the shared parser state: the token cursor, node-id
//! allocation, diagnostic collection, `>>`/`>>>` splitting for nested type
//! arguments (`pending_gt`), checkpoint backtracking, automatic semicolon
//! insertion, regexp rescanning, and statement-level error recovery. It does
//! not interpret names, types, or runtime semantics; the six sibling modules
//! build the immutable AST defined in `crate::ast`.

mod decl;
mod expr;
mod pattern;
mod stmt;
mod ty;

use std::cell::Cell;
use std::rc::Rc;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, Span};

use crate::ast::{
    Expr, ExprKind, Ident, Literal, LiteralKind, NodeId, Pattern, QualifiedName, SourceFile,
    TypeNode, TypeReference,
};
use crate::lexer;
use crate::token::{Keyword, Token, TokenKind};

/// Result of parsing one source file: the immutable syntax tree plus every
/// lexical and syntactic diagnostic collected on the way.
#[derive(Debug, Clone)]
pub struct ParseResult {
    pub file: SourceFile,
    pub diagnostics: DiagnosticBag,
}

/// Maximum number of nested syntactic forms before the parser reports a
/// nesting-depth error instead of recursing further.
pub(super) const MAX_NESTING_DEPTH: usize = 256;

/// Parses `text` belonging to `source` as an implementation (`.tsp`) file.
pub fn parse(source: SourceId, text: &str) -> ParseResult {
    parse_with_mode(source, text, false)
}

/// Parses `text` belonging to `source` as a declaration (`.d.tsp`) file.
///
/// Declaration files may use `default` to mark interface methods and accessors
/// as having default implementations; implementation files may not.
pub fn parse_declaration(source: SourceId, text: &str) -> ParseResult {
    parse_with_mode(source, text, true)
}

fn parse_with_mode(source: SourceId, text: &str, in_declaration_file: bool) -> ParseResult {
    let lexed = crate::lex(source, text);
    let mut parser = Parser::new(
        source,
        text,
        lexed.tokens,
        lexed.diagnostics,
        in_declaration_file,
    );
    let file = parser.parse_source_file();
    ParseResult {
        file,
        diagnostics: parser.diagnostics,
    }
}

/// State captured before a speculative parse so it can be rolled back cleanly.
#[derive(Clone, Copy)]
pub(crate) struct Checkpoint {
    pos: usize,
    pending_gt: u8,
    next_node_id: u32,
    diagnostics_len: usize,
    nesting_aborted: bool,
}

/// RAII guard that tracks one level of syntactic nesting and releases it on
/// drop, including on early returns.
pub(super) struct NestingGuard {
    depth: Rc<Cell<usize>>,
}

impl Drop for NestingGuard {
    fn drop(&mut self) {
        let depth = self.depth.get();
        self.depth.set(depth.saturating_sub(1));
    }
}

/// Mutable parser state for one source file.
pub(crate) struct Parser<'a> {
    source: SourceId,
    text: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    next_node_id: u32,
    diagnostics: DiagnosticBag,
    /// Whether the source being parsed is a `.d.tsp` declaration file.
    in_declaration_file: bool,
    /// Current recursion depth, shared with active [`NestingGuard`]s.
    nesting_depth: Rc<Cell<usize>>,
    /// Set once a nesting-depth error has been reported; suppresses cascading
    /// diagnostics while the parser unwinds.
    nesting_aborted: bool,
    /// Remaining `>` characters of a split `>>` or `>>>` token while closing
    /// nested type-argument lists. When non-zero, the logical current token is
    /// a single `>` carved from the tail of the token at `pos`.
    pending_gt: u8,
}

impl<'a> Parser<'a> {
    fn new(
        source: SourceId,
        text: &'a str,
        tokens: Vec<Token>,
        diagnostics: DiagnosticBag,
        in_declaration_file: bool,
    ) -> Self {
        Self {
            source,
            text,
            tokens,
            pos: 0,
            next_node_id: 0,
            diagnostics,
            in_declaration_file,
            nesting_depth: Rc::new(Cell::new(0)),
            nesting_aborted: false,
            pending_gt: 0,
        }
    }

    // ------------------------------------------------------------------
    // Source file
    // ------------------------------------------------------------------

    fn parse_source_file(&mut self) -> SourceFile {
        let mut items = Vec::new();
        while !self.at(TokenKind::Eof) {
            let pos_before = self.pos;
            let pending_before = self.pending_gt;
            items.push(self.parse_module_item());
            if self.pos == pos_before
                && self.pending_gt == pending_before
                && !self.at(TokenKind::Eof)
            {
                self.recover_to_statement();
                if self.pos == pos_before
                    && self.pending_gt == pending_before
                    && !self.at(TokenKind::Eof)
                {
                    self.bump();
                }
            }
        }
        SourceFile {
            source: self.source,
            items,
            span: Span::new(self.source, 0, self.text.len() as u32),
        }
    }

    // ------------------------------------------------------------------
    // Token cursor and `pending_gt` splitting
    // ------------------------------------------------------------------

    fn current(&self) -> Token {
        let token = self.token_at(self.pos);
        if self.pending_gt > 0 {
            let remaining = self.pending_gt as u32;
            let start = token.span.end.saturating_sub(remaining);
            Token::new(
                TokenKind::Greater,
                Span::new(self.source, start, start + 1),
                token.preceded_by_newline,
            )
        } else {
            token
        }
    }

    fn current_kind(&self) -> TokenKind {
        self.current().kind
    }

    fn peek_token(&self, n: usize) -> Token {
        if self.pending_gt > 0 {
            let remaining = self.pending_gt as usize;
            if n < remaining {
                let token = self.token_at(self.pos);
                let start = token.span.end.saturating_sub(remaining as u32) + n as u32;
                return Token::new(
                    TokenKind::Greater,
                    Span::new(self.source, start, start + 1),
                    token.preceded_by_newline,
                );
            }
            return self.token_at(self.pos + 1 + (n - remaining));
        }
        self.token_at(self.pos + n)
    }

    fn peek_kind(&self, n: usize) -> TokenKind {
        self.peek_token(n).kind
    }

    fn token_at(&self, index: usize) -> Token {
        if let Some(token) = self.tokens.get(index) {
            return *token;
        }
        if let Some(token) = self.tokens.last() {
            return *token;
        }
        // The lexer always emits `Eof`, but keep token access total even if a
        // caller constructs a parser from an empty stream.
        let end = self.text.len() as u32;
        Token::new(TokenKind::Eof, Span::new(self.source, end, end), false)
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.current_kind() == kind
    }

    fn at_keyword(&self, keyword: Keyword) -> bool {
        self.current_kind() == TokenKind::Keyword(keyword)
    }

    fn at_eof(&self) -> bool {
        self.at(TokenKind::Eof)
    }

    /// Advances one logical token, splitting `>>`/`>>>` only through
    /// [`Self::consume_gt`] or when `pending_gt` is already active.
    fn bump(&mut self) -> Token {
        if self.pending_gt > 0 {
            let token = self.current();
            self.pending_gt -= 1;
            if self.pending_gt == 0 {
                self.pos += 1;
            }
            return token;
        }
        let token = self.current();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        if self.at_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: TokenKind, what: &str) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            self.error(self.current().span, format!("expected {what}"));
            false
        }
    }

    fn expect_keyword(&mut self, keyword: Keyword, what: &str) -> bool {
        if self.at_keyword(keyword) {
            self.bump();
            true
        } else {
            self.error(self.current().span, format!("expected {what}"));
            false
        }
    }

    fn at_gt(&self) -> bool {
        self.pending_gt > 0
            || matches!(
                self.current_kind(),
                TokenKind::Greater | TokenKind::GreaterGreater | TokenKind::GreaterGreaterGreater
            )
    }

    /// Consumes one logical `>` from a `>`/`>>`/`>>>` token. The remaining
    /// `>` characters stay available through `pending_gt`.
    fn consume_gt(&mut self) -> Token {
        if self.pending_gt > 0 {
            return self.bump();
        }
        let token = self.current();
        match token.kind {
            TokenKind::Greater => {
                self.pos += 1;
            }
            TokenKind::GreaterGreater => {
                self.pending_gt = 1;
            }
            TokenKind::GreaterGreaterGreater => {
                self.pending_gt = 2;
            }
            _ => {
                if self.pos + 1 < self.tokens.len() {
                    self.pos += 1;
                }
            }
        }
        token
    }

    // ------------------------------------------------------------------
    // Checkpoint backtracking
    // ------------------------------------------------------------------

    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            pos: self.pos,
            pending_gt: self.pending_gt,
            next_node_id: self.next_node_id,
            diagnostics_len: self.diagnostics.len(),
            nesting_aborted: self.nesting_aborted,
        }
    }

    fn restore(&mut self, checkpoint: Checkpoint) {
        self.pos = checkpoint.pos;
        self.pending_gt = checkpoint.pending_gt;
        self.next_node_id = checkpoint.next_node_id;
        self.diagnostics.truncate(checkpoint.diagnostics_len);
        self.nesting_aborted = checkpoint.nesting_aborted;
    }

    // ------------------------------------------------------------------
    // Source helpers
    // ------------------------------------------------------------------

    fn slice(&self, span: Span) -> &'a str {
        &self.text[span.start as usize..span.end as usize]
    }

    fn token_text(&self, token: &Token) -> &'a str {
        self.slice(token.span)
    }

    /// End offset of the most recently consumed logical token.
    fn prev_end(&self) -> u32 {
        if self.pending_gt > 0 {
            return self.token_at(self.pos).span.end - self.pending_gt as u32;
        }
        if self.pos == 0 {
            0
        } else {
            self.token_at(self.pos - 1).span.end
        }
    }

    fn alloc_id(&mut self) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        id
    }

    fn expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr {
            id: self.alloc_id(),
            kind,
            span,
        }
    }

    fn placeholder_expr(&mut self, span: Span) -> Expr {
        self.expr(
            ExprKind::Ident(Ident {
                name: String::new(),
                span,
            }),
            span,
        )
    }

    fn type_node(&mut self, kind: crate::ast::TypeKind, span: Span) -> TypeNode {
        TypeNode {
            id: self.alloc_id(),
            kind,
            span,
        }
    }

    fn pattern(&mut self, kind: crate::ast::PatternKind, span: Span) -> Pattern {
        Pattern {
            id: self.alloc_id(),
            kind,
            span,
        }
    }

    fn placeholder_type(&mut self, span: Span) -> TypeNode {
        self.type_node(
            crate::ast::TypeKind::Reference(TypeReference {
                name: QualifiedName {
                    parts: Vec::new(),
                    span,
                },
                type_args: Vec::new(),
                effect_args: Vec::new(),
                span,
            }),
            span,
        )
    }

    // ------------------------------------------------------------------
    // Diagnostics and recovery
    // ------------------------------------------------------------------

    /// Enters one syntactic nesting level. Returns `None` after reporting a
    /// maximum-depth diagnostic and skipping the rest of the token stream.
    fn enter_nesting(&mut self) -> Option<NestingGuard> {
        let depth = self.nesting_depth.get();
        if depth >= MAX_NESTING_DEPTH {
            if !self.nesting_aborted {
                self.nesting_aborted = true;
                let span = self.current().span;
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "maximum syntactic nesting depth ({MAX_NESTING_DEPTH}) exceeded"
                    ))
                    .with_code("E1103")
                    .with_primary(span, "nesting too deep"),
                );
            }
            self.skip_to_eof();
            return None;
        }
        self.nesting_depth.set(depth + 1);
        Some(NestingGuard {
            depth: Rc::clone(&self.nesting_depth),
        })
    }

    fn skip_to_eof(&mut self) {
        self.pending_gt = 0;
        while !self.at_eof() {
            self.bump();
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.error_with_code("E1100", span, message);
    }

    fn error_with_code(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        if self.nesting_aborted {
            return;
        }
        let message = message.into();
        self.diagnostics.push(
            Diagnostic::error(message.clone())
                .with_code(code)
                .with_primary(span, message),
        );
    }

    fn report_trailing_comma(&mut self, comma: Span) {
        self.error(comma, "trailing comma is not allowed");
    }

    /// Skips tokens until a statement boundary: consumes through `;`, or stops
    /// before a newline, `}`, or EOF.
    fn recover_to_statement(&mut self) {
        if self.at(TokenKind::Eof) || self.at(TokenKind::RightBrace) {
            return;
        }
        let mut consumed = false;
        while !self.at(TokenKind::Eof) && !self.at(TokenKind::RightBrace) {
            if self.at(TokenKind::Semicolon) {
                self.bump();
                return;
            }
            if consumed && self.current().preceded_by_newline {
                return;
            }
            self.bump();
            consumed = true;
        }
    }

    /// Consumes a balanced `{ ... }` group starting at the current token.
    fn skip_balanced_braces(&mut self) {
        if !self.at(TokenKind::LeftBrace) {
            return;
        }
        self.bump();
        self.skip_after_open_brace();
    }

    /// Consumes a balanced `( ... )` group starting at the current token.
    fn skip_balanced_parens(&mut self) {
        if !self.at(TokenKind::LeftParen) {
            return;
        }
        self.bump();
        let mut depth = 1usize;
        while !self.at(TokenKind::Eof) {
            if self.at(TokenKind::LeftParen) {
                depth += 1;
            } else if self.at(TokenKind::RightParen) {
                depth -= 1;
            }
            self.bump();
            if depth == 0 {
                return;
            }
        }
    }

    /// Consumes tokens through the `}` matching an already-consumed `{`.
    fn skip_after_open_brace(&mut self) {
        let mut depth = 1usize;
        while !self.at(TokenKind::Eof) {
            if self.at(TokenKind::LeftBrace) {
                depth += 1;
                self.bump();
            } else if self.at(TokenKind::RightBrace) {
                depth -= 1;
                self.bump();
                if depth == 0 {
                    return;
                }
            } else {
                self.bump();
            }
        }
    }

    // ------------------------------------------------------------------
    // ASI, `[no LineTerminator here]`, and lists
    // ------------------------------------------------------------------

    /// Returns whether the current token is on the same line as the previous
    /// token, satisfying `[no LineTerminator here]`.
    fn has_no_line_terminator(&self) -> bool {
        !self.current().preceded_by_newline
    }

    /// Consumes a statement terminator: an explicit `;`, or an implicit EOS
    /// before a newline, `}`, or EOF. Returns whether an explicit `;` was
    /// consumed.
    fn expect_eos(&mut self) -> bool {
        if self.at(TokenKind::Semicolon) {
            self.bump();
            return true;
        }
        let token = self.current();
        if token.kind == TokenKind::Eof
            || token.kind == TokenKind::RightBrace
            || token.preceded_by_newline
        {
            return false;
        }
        self.error(
            token.span,
            "expected `;` or a newline to terminate this statement",
        );
        false
    }

    /// Whether an optional operand after `return`, `break`, `continue`, or
    /// `yield` is absent because of a line break or statement boundary.
    fn at_asi_operand_end(&self) -> bool {
        !self.has_no_line_terminator()
            || matches!(
                self.current_kind(),
                TokenKind::Semicolon | TokenKind::RightBrace | TokenKind::Eof
            )
    }

    /// Parses items until `close`, forbidding trailing commas. The opening
    /// delimiter must already have been consumed.
    fn parse_delimited_list<T>(
        &mut self,
        close: TokenKind,
        close_label: &str,
        mut parse_item: impl FnMut(&mut Self) -> T,
    ) -> Vec<T> {
        let mut items = Vec::new();
        if self.at(close) {
            self.bump();
            return items;
        }
        loop {
            if self.at_eof() {
                self.error(self.current().span, format!("expected {close_label}"));
                break;
            }
            let before = (self.pos, self.pending_gt);
            items.push(parse_item(self));
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(close) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                if self.at_eof() {
                    self.error(self.current().span, format!("expected {close_label}"));
                    break;
                }
                continue;
            }
            if self.at(close) {
                self.bump();
                break;
            }
            self.error(
                self.current().span,
                format!("expected `,` or {close_label}"),
            );
            if self.at_eof() {
                break;
            }
            if (self.pos, self.pending_gt) == before {
                self.bump();
            }
            while !self.at(close)
                && !self.at(TokenKind::Comma)
                && !self.at(TokenKind::Eof)
                && !self.at(TokenKind::RightBrace)
                && !self.at(TokenKind::Semicolon)
            {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(close) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(close) {
                self.bump();
            }
            break;
        }
        items
    }

    // ------------------------------------------------------------------
    // Identifiers and literals
    // ------------------------------------------------------------------

    /// `with` is a contextual keyword: it is only special in type-parameter,
    /// type-argument, and return-type effect-row positions.
    pub(crate) fn at_contextual_with(&self) -> bool {
        self.at_identifier() && self.current_ident_text() == Some("with")
    }

    fn at_identifier(&self) -> bool {
        match self.current_kind() {
            TokenKind::Ident => true,
            TokenKind::Keyword(keyword) => !keyword.is_reserved(),
            _ => false,
        }
    }

    fn current_ident_text(&self) -> Option<&'a str> {
        if self.at_identifier() {
            Some(self.token_text(&self.current()))
        } else {
            None
        }
    }

    fn parse_identifier(&mut self) -> Option<Ident> {
        if self.at_identifier() {
            let token = self.bump();
            Some(Ident {
                name: self.token_text(&token).to_string(),
                span: token.span,
            })
        } else {
            None
        }
    }

    fn expect_identifier(&mut self, context: &str) -> Ident {
        if let Some(ident) = self.parse_identifier() {
            ident
        } else {
            let span = self.current().span;
            self.error(span, format!("expected identifier {context}"));
            Ident {
                name: String::new(),
                span,
            }
        }
    }

    fn at_member_name(&self) -> bool {
        is_member_name_kind(self.current_kind())
    }

    /// Whether the token after the current one can serve as a `MemberName`.
    fn peek_member_name(&self) -> bool {
        is_member_name_kind(self.peek_kind(1))
    }

    fn parse_member_name(&mut self) -> Option<Ident> {
        if self.at_member_name() {
            let token = self.bump();
            Some(Ident {
                name: self.token_text(&token).to_string(),
                span: token.span,
            })
        } else {
            None
        }
    }

    fn expect_member_name(&mut self, context: &str) -> Ident {
        if let Some(ident) = self.parse_member_name() {
            ident
        } else {
            let span = self.current().span;
            self.error(span, format!("expected member name {context}"));
            Ident {
                name: String::new(),
                span,
            }
        }
    }

    fn parse_qualified_name(&mut self) -> QualifiedName {
        let first = self.expect_identifier("in qualified name");
        let start = first.span.start;
        let mut end = first.span.end;
        let mut parts = vec![first];
        while self.at(TokenKind::Dot) {
            self.bump();
            let part = self.expect_identifier("after `.`");
            end = part.span.end;
            parts.push(part);
        }
        QualifiedName {
            parts,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_string_literal_raw(&mut self) -> String {
        if self.at(TokenKind::StringLiteral) {
            let token = self.bump();
            self.token_text(&token).to_string()
        } else {
            let span = self.current().span;
            self.error(span, "expected string literal");
            String::new()
        }
    }

    // ------------------------------------------------------------------
    // Regular expression rescanning
    // ------------------------------------------------------------------

    /// Rescans a `/` or `/=` token in primary-expression position as a regular
    /// expression literal, then advances the token cursor past its extent.
    fn rescan_regex_here(&mut self) -> Literal {
        let slash = self.current();
        match lexer::rescan_regex(self.source, self.text, slash.span.start) {
            Ok(token) => {
                let (pattern, flags) = split_regex(self.slice(token.span));
                self.skip_to_offset(token.span.end);
                Literal {
                    kind: LiteralKind::RegExp {
                        pattern: pattern.to_string(),
                        flags: flags.to_string(),
                    },
                    span: token.span,
                }
            }
            Err(diagnostic) => {
                let end = diagnostic
                    .labels
                    .first()
                    .map_or(slash.span.end, |label| label.span.end)
                    .max(slash.span.end);
                self.diagnostics.push(diagnostic);
                self.skip_to_offset(end);
                Literal {
                    kind: LiteralKind::RegExp {
                        pattern: String::new(),
                        flags: String::new(),
                    },
                    span: slash.span,
                }
            }
        }
    }

    fn skip_to_offset(&mut self, end: u32) {
        self.pending_gt = 0;
        while self.pos < self.tokens.len() && self.tokens[self.pos].span.start < end {
            self.pos += 1;
        }
    }
}

/// Splits a raw regular-expression literal into pattern and flags.
fn split_regex(raw: &str) -> (&str, &str) {
    let bytes = raw.as_bytes();
    let mut index = 1;
    let mut in_class = false;
    let mut escaped = false;
    let mut closing = raw.len().saturating_sub(1);
    while index < bytes.len() {
        let byte = bytes[index];
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'[' {
            in_class = true;
        } else if byte == b']' {
            in_class = false;
        } else if byte == b'/' && !in_class {
            closing = index;
            break;
        }
        index += 1;
    }
    let pattern = raw.get(1..closing).unwrap_or("");
    let flags = raw.get(closing + 1..).unwrap_or("");
    (pattern, flags)
}

/// Whether a token kind can serve as an `Identifier` (including contextual
/// keywords, excluding reserved keywords).
pub(super) fn is_identifier_kind(kind: TokenKind) -> bool {
    match kind {
        TokenKind::Ident => true,
        TokenKind::Keyword(keyword) => !keyword.is_reserved(),
        _ => false,
    }
}

/// Whether a token kind can serve as a `MemberName`: any identifier name,
/// including reserved keywords (`catch`, `finally`, `default`, ...).
pub(super) fn is_member_name_kind(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::Ident | TokenKind::Keyword(_))
}
