//! Parser implementation: token cursor and expectation helpers.

use super::*;

impl Parser {
    pub(super) fn current(&self) -> &Token {
        self.token_at(self.index)
    }

    pub(super) fn token_at(&self, index: usize) -> &Token {
        let last = self.tokens.len() - 1;
        if index >= last {
            if self.lexical_error.is_some() {
                self.observed_truncated_eof.set(true);
            }
            return &self.tokens[last];
        }
        &self.tokens[index]
    }

    pub(super) fn peek(&self, offset: usize) -> &Token {
        self.token_at(self.index + offset)
    }

    pub(super) fn previous(&self) -> &Token {
        self.token_at(self.index.saturating_sub(1))
    }

    pub(super) fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
        token
    }

    pub(super) fn at_eof(&self) -> bool {
        matches!(self.current().kind, TokenKind::Eof)
    }

    pub(super) fn check(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }

    pub(super) fn check_keyword(&self, keyword: Keyword) -> bool {
        self.current().kind == TokenKind::Keyword(keyword)
    }

    pub(super) fn check_word(&self, word: &str) -> bool {
        self.current().text == word
            && matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
    }

    pub(super) fn check_punct(&self, punctuation: Punctuation) -> bool {
        self.current().kind == TokenKind::Punctuation(punctuation)
    }

    pub(super) fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        if self.check_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(super) fn eat_punct(&mut self, punctuation: Punctuation) -> bool {
        if self.check_punct(punctuation) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(super) fn expect_keyword(&mut self, keyword: Keyword, message: &str) -> ParseResult<Token> {
        if self.check_keyword(keyword) {
            Ok(self.bump())
        } else {
            Err(Diagnostic::error(
                self.current().span,
                format!("{message}, found `{}`", self.current().text),
            ))
        }
    }

    pub(super) fn expect_punct(
        &mut self,
        punctuation: Punctuation,
        message: &str,
    ) -> ParseResult<Token> {
        if self.check_punct(punctuation) {
            Ok(self.bump())
        } else {
            Err(Diagnostic::error(
                self.current().span,
                format!("{message}, found `{}`", self.current().text),
            ))
        }
    }

    pub(super) fn expect_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        let is_identifier = match token.kind {
            TokenKind::Identifier => !is_forbidden_binding_name(&token.text),
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        };
        if !is_identifier {
            let message =
                if token.kind == TokenKind::Identifier && is_forbidden_binding_name(&token.text) {
                    format!(
                        "`{}` is a reserved word and cannot be used as an identifier",
                        token.text
                    )
                } else {
                    format!("expected an identifier, found `{}`", token.text)
                };
            return Err(Diagnostic::error(token.span, message));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    pub(super) fn expect_binding_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        let is_identifier = match token.kind {
            TokenKind::Identifier => !is_forbidden_binding_name(&token.text),
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        };
        if !is_identifier {
            let message =
                if token.kind == TokenKind::Identifier && is_forbidden_binding_name(&token.text) {
                    format!(
                        "`{}` is a reserved word and cannot be used as a binding identifier",
                        token.text
                    )
                } else {
                    format!("expected a binding identifier, found `{}`", token.text)
                };
            return Err(Diagnostic::error(token.span, message));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    pub(super) fn starts_identifier(&self) -> bool {
        self.starts_identifier_at(0)
    }

    pub(super) fn starts_identifier_at(&self, offset: usize) -> bool {
        match self.peek(offset).kind {
            TokenKind::Identifier => true,
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        }
    }

    pub(super) fn anonymous_identifier(&self) -> Identifier {
        Identifier::new(Span::empty(self.current().span.start), "")
    }

    pub(super) fn expect_word_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        if !matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            return Err(Diagnostic::error(
                token.span,
                format!("expected a name, found `{}`", token.text),
            ));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    pub(super) fn error_current(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error(self.current().span, message)
    }
}
