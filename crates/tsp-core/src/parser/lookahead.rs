//! Parser implementation: lookahead predicates and speculative type-argument parsing.

use super::*;

impl Parser {
    pub(super) fn parse_module_export_name(
        &mut self,
        allow_string: bool,
    ) -> ParseResult<ModuleExportName> {
        if self.check(TokenKind::String) {
            if !allow_string {
                return Err(
                    self.error_current("a string is not allowed as a module namespace export name")
                );
            }
            return Ok(ModuleExportName::String(self.parse_string_literal()?));
        }

        Ok(ModuleExportName::Identifier(self.expect_word_identifier()?))
    }

    pub(super) fn finish_statement(&mut self) -> ParseResult<()> {
        if self.eat_punct(Punctuation::Semicolon) {
            return Ok(());
        }

        if self.at_eof()
            || self.check_punct(Punctuation::RightBrace)
            || self.current().line_break_before
        {
            return Ok(());
        }

        Err(self.error_current(format!(
            "expected `;` or a line break, found `{}`",
            self.current().text
        )))
    }

    pub(super) fn is_type_only_specifier(&mut self) -> bool {
        if !self.check_keyword(Keyword::Type) {
            return false;
        }

        let starts_name = match self.peek(1).kind {
            TokenKind::Identifier | TokenKind::String => true,
            TokenKind::Keyword(Keyword::As) => {
                matches!(
                    self.peek(2).kind,
                    TokenKind::Punctuation(Punctuation::RightBrace | Punctuation::Comma)
                ) || (self.peek(2).kind == TokenKind::Keyword(Keyword::As)
                    && (matches!(
                        self.peek(3).kind,
                        TokenKind::Identifier | TokenKind::String | TokenKind::Keyword(_)
                    )))
            }
            TokenKind::Keyword(_) => true,
            _ => false,
        };
        if !starts_name {
            return false;
        }

        self.bump();
        true
    }

    pub(super) fn looks_like_type_alias_declaration(&self) -> bool {
        self.check_keyword(Keyword::Type)
            && matches!(
                self.peek(1).kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
            && matches!(
                self.peek(2).kind,
                TokenKind::Punctuation(
                    Punctuation::Assign
                        | Punctuation::Less
                        | Punctuation::Colon
                        | Punctuation::LeftBrace
                )
            )
    }

    pub(super) fn looks_like_arrow_parameters(&self) -> bool {
        self.looks_like_arrow_parameters_at(self.index)
    }

    pub(super) fn looks_like_interface_accessor(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Get | Keyword::Set)
        ) && self.starts_member_name_at(1)
    }

    pub(super) fn looks_like_async_member_modifier(&self) -> bool {
        if !self.check_keyword(Keyword::Async) || self.peek(1).line_break_before {
            return false;
        }

        match self.peek(1).kind {
            TokenKind::Punctuation(Punctuation::Star) => true,
            TokenKind::Identifier | TokenKind::String | TokenKind::Int | TokenKind::Float => true,
            TokenKind::Keyword(_) => !matches!(
                self.peek(1).kind,
                TokenKind::Keyword(
                    Keyword::Get
                        | Keyword::Set
                        | Keyword::Static
                        | Keyword::Public
                        | Keyword::Private
                        | Keyword::Protected
                        | Keyword::Readonly
                        | Keyword::Abstract
                )
            ),
            TokenKind::Punctuation(Punctuation::LeftBracket) => true,
            _ => false,
        }
    }

    /// Whether a leading `default` token modifies the following interface
    /// member rather than naming a field or method called `default`.
    pub(super) fn looks_like_default_interface_modifier(&self) -> bool {
        if !self.check_keyword(Keyword::Default) {
            return false;
        }
        !matches!(
            self.peek(1).kind,
            TokenKind::Punctuation(
                Punctuation::Colon
                    | Punctuation::Question
                    | Punctuation::Less
                    | Punctuation::LeftParen
                    | Punctuation::RightBrace
                    | Punctuation::Semicolon
                    | Punctuation::Comma
            )
        )
    }

    pub(super) fn looks_like_type_computation_if(&self) -> bool {
        if !self.check_keyword(Keyword::If)
            || self.peek(1).kind != TokenKind::Punctuation(Punctuation::LeftParen)
        {
            return false;
        }

        let mut index = self.index + 1;
        let mut paren_depth = 0usize;
        let mut brace_depth = 0usize;
        let mut bracket_depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => {
                    paren_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    paren_depth = paren_depth.saturating_sub(1);
                    if paren_depth == 0 {
                        break;
                    }
                }
                TokenKind::Punctuation(Punctuation::LeftBrace) => {
                    brace_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightBrace) => {
                    brace_depth = brace_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::LeftBracket) => {
                    bracket_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightBracket) => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::Colon | Punctuation::Assign)
                    if paren_depth == 1 && brace_depth == 0 && bracket_depth == 0 =>
                {
                    return false;
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }

        self.token_at(index + 1).kind == TokenKind::Punctuation(Punctuation::LeftBrace)
    }

    pub(super) fn looks_like_interface_member_signature_at(&self, start: usize) -> bool {
        let mut index = start;
        if self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Less) {
            let mut depth = 0usize;
            loop {
                match self.token_at(index).kind {
                    TokenKind::Punctuation(Punctuation::Less) => depth += 1,
                    TokenKind::Punctuation(Punctuation::Greater) => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            index += 1;
                            break;
                        }
                    }
                    TokenKind::Eof => return false,
                    _ => {}
                }
                index += 1;
            }
        }

        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::LeftParen) {
            return false;
        }

        let mut depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let next = self.token_at(index + 1);
                        return matches!(
                            next.kind,
                            TokenKind::Punctuation(Punctuation::Colon | Punctuation::LeftBrace)
                        );
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
    }

    pub(super) fn looks_like_class_accessor(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Get | Keyword::Set)
        ) && self.starts_member_name_at(1)
    }

    pub(super) fn starts_member_name_at(&self, offset: usize) -> bool {
        matches!(
            self.peek(offset).kind,
            TokenKind::Identifier
                | TokenKind::String
                | TokenKind::Int
                | TokenKind::Float
                | TokenKind::Punctuation(Punctuation::LeftBracket)
                | TokenKind::Keyword(_)
        )
    }

    pub(super) fn looks_like_arrow_parameters_at(&self, start_index: usize) -> bool {
        if self.token_at(start_index).kind != TokenKind::Punctuation(Punctuation::LeftParen) {
            return false;
        }

        let mut depth = 0usize;
        let mut index = start_index;
        loop {
            let token = self.token_at(index);
            match token.kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    depth -= 1;
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }

        if self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Arrow) {
            return true;
        }

        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::Colon) {
            return false;
        }

        index += 1;
        let mut angle_depth = 0usize;
        let mut bracket_depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::Arrow)
                    if angle_depth == 0 && bracket_depth == 0 =>
                {
                    return true;
                }
                TokenKind::Punctuation(Punctuation::Less) => angle_depth += 1,
                TokenKind::Punctuation(Punctuation::Greater) => {
                    angle_depth = angle_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::LeftBracket) => bracket_depth += 1,
                TokenKind::Punctuation(Punctuation::RightBracket) => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::Comma)
                    if angle_depth == 0 && bracket_depth == 0 =>
                {
                    return false;
                }
                TokenKind::Punctuation(
                    Punctuation::LeftParen
                    | Punctuation::LeftBrace
                    | Punctuation::RightParen
                    | Punctuation::RightBrace
                    | Punctuation::Semicolon,
                )
                | TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
    }

    pub(super) fn try_type_arguments(
        &mut self,
        accepts_suffix: fn(&Token) -> bool,
    ) -> Option<Vec<TypeNode>> {
        if !self.check_punct(Punctuation::Less) {
            return None;
        }
        let start = self.index;
        let observed_eof = self.observed_truncated_eof.get();
        if let Ok(arguments) = self.parse_type_arguments() {
            if accepts_suffix(self.current()) {
                return Some(arguments);
            }
        }
        self.index = start;
        self.observed_truncated_eof.set(observed_eof);
        None
    }

    pub(super) fn try_call_type_arguments(&mut self) -> Option<Vec<TypeNode>> {
        self.try_type_arguments(|next| {
            matches!(
                next.kind,
                TokenKind::Punctuation(Punctuation::LeftParen | Punctuation::LeftBrace)
            )
        })
    }

    pub(super) fn is_new_suffix(next: &Token) -> bool {
        next.line_break_before
            || matches!(
                next.kind,
                TokenKind::Eof
                    | TokenKind::Punctuation(
                        Punctuation::LeftParen
                            | Punctuation::LeftBrace
                            | Punctuation::Semicolon
                            | Punctuation::RightBrace
                            | Punctuation::RightParen
                            | Punctuation::RightBracket
                            | Punctuation::Comma
                            | Punctuation::Dot
                            | Punctuation::LeftBracket
                            | Punctuation::QuestionDot
                    )
            )
    }
}
