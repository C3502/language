//! `effect` declarations and their abstract operation signatures.
//!
//! `effect` is a contextual keyword: it only starts a declaration when it is
//! directly followed by an identifier in declaration position. It remains an
//! ordinary identifier everywhere else (`const effect = 1`, `obj.effect`).

use tsp_diagnostics::Span;

use crate::ast::{EffectDeclaration, EffectOperation};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    /// Whether the current token begins `effect Identifier ...`.
    pub(super) fn at_effect_start(&self) -> bool {
        self.at_identifier()
            && self.current_ident_text() == Some("effect")
            && super::super::is_identifier_kind(self.peek_kind(1))
    }

    pub(super) fn parse_effect_declaration(
        &mut self,
        annotations: Vec<crate::ast::Annotation>,
        is_export: bool,
        start: u32,
    ) -> EffectDeclaration {
        self.bump(); // contextual `effect`
        let name = self.expect_identifier("after `effect`");
        let type_params = self.parse_type_parameters();
        let mut extends = Vec::new();
        if self.eat_keyword(Keyword::Extends) {
            extends.push(self.parse_type_reference());
            while self.eat(TokenKind::Comma) {
                extends.push(self.parse_type_reference());
            }
        }
        let mut operations = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start effect body") {
            while !self.at(TokenKind::RightBrace) && !self.at_eof() {
                let before = (self.pos, self.pending_gt);
                let operation = self.parse_effect_operation();
                operations.push(operation);
                if (self.pos, self.pending_gt) == before
                    && !self.at(TokenKind::RightBrace)
                    && !self.at_eof()
                {
                    self.recover_to_statement();
                    if (self.pos, self.pending_gt) == before {
                        self.bump();
                    }
                }
            }
            self.expect(TokenKind::RightBrace, "`}` to close effect body");
        }
        let end = self.prev_end();
        EffectDeclaration {
            annotations,
            is_export,
            name,
            type_params,
            extends,
            operations,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_effect_operation(&mut self) -> EffectOperation {
        let annotations = self.parse_annotations();
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });

        // Modifiers that only make sense on interface members are rejected
        // with a direct diagnostic instead of being misread as operation names.
        if self.at_keyword(Keyword::Default) {
            self.error(
                self.current().span,
                "`default` is not allowed in an `effect` body; effect operations are abstract signatures only",
            );
            self.bump();
        }
        if self.at_keyword(Keyword::Static)
            || self.at_keyword(Keyword::Private)
            || self.at_keyword(Keyword::Protected)
            || self.at_keyword(Keyword::Public)
            || self.at_keyword(Keyword::Readonly)
        {
            self.error(
                self.current().span,
                "modifiers are not allowed in an `effect` body; effect operations are abstract signatures only",
            );
            self.bump();
        }

        // Accessors are not effect operations.
        if (self.at_keyword(Keyword::Get) || self.at_keyword(Keyword::Set))
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.error(
                self.current().span,
                "accessors are not allowed in an `effect` body; declare an operation method instead",
            );
            // Consume `get name ( ) (: Type)? (Block)? EOS`.
            self.bump();
            let _ = self.expect_member_name("after accessor keyword");
            if self.at(TokenKind::LeftParen) {
                self.skip_balanced_parens();
            }
            if self.at(TokenKind::Colon) {
                self.bump();
                let _ = self.parse_type();
            }
            if self.at(TokenKind::LeftBrace) {
                let _ = self.parse_block_statement();
            }
            self.expect_eos();
            return self.placeholder_effect_operation(annotations, start);
        }

        let name = self.expect_member_name("for effect operation");

        // Fields: `name: Type`, `name?: Type` (or a bare property without a
        // parameter list).
        if !self.at(TokenKind::Less) && !self.at(TokenKind::LeftParen) {
            self.error(
                name.span,
                "fields are not allowed in an `effect` body; declare an operation method `name(...): ReturnType`",
            );
            let is_optional = self.eat(TokenKind::Question);
            let mut return_type = self.placeholder_type(name.span);
            if self.eat(TokenKind::Colon) {
                return_type = self.parse_type();
            } else if self.at(TokenKind::Assign) {
                self.bump();
                let _ = self.parse_expression();
            } else if !is_optional {
                self.error(
                    self.current().span,
                    "expected `(` after an effect operation name",
                );
            }
            self.expect_eos();
            let end = self.prev_end();
            return EffectOperation {
                annotations,
                name,
                type_params: Vec::new(),
                params: Vec::new(),
                return_type,
                span: Span::new(self.source, start, end),
            };
        }

        let type_params = self.parse_type_parameters();
        let params = if self.at(TokenKind::LeftParen) {
            self.parse_parameter_list()
        } else {
            self.error(
                self.current().span,
                "expected `(` after an effect operation name",
            );
            Vec::new()
        };

        // Body on an operation signature: reject with a clear diagnostic.
        if self.at(TokenKind::LeftBrace) {
            self.error(
                self.current().span,
                "effect operations cannot have a body; only abstract signatures are allowed",
            );
            let _ = self.parse_block_statement();
            let end = self.prev_end();
            let return_type = self.placeholder_type(name.span);
            return EffectOperation {
                annotations,
                name,
                type_params,
                params,
                return_type,
                span: Span::new(self.source, start, end),
            };
        }

        let mut return_type = self.placeholder_type(name.span);
        if self.eat(TokenKind::Colon) {
            return_type = self.parse_type();
        } else {
            self.error(
                self.current().span,
                "expected `:` and a return type after an effect operation signature",
            );
        }
        if self.at(TokenKind::LeftBrace) {
            self.error(
                self.current().span,
                "effect operations cannot have a body; only abstract signatures are allowed",
            );
            let _ = self.parse_block_statement();
            let end = self.prev_end();
            return EffectOperation {
                annotations,
                name,
                type_params,
                params,
                return_type,
                span: Span::new(self.source, start, end),
            };
        }
        let end = self.prev_end();
        self.expect_eos();
        EffectOperation {
            annotations,
            name,
            type_params,
            params,
            return_type,
            span: Span::new(self.source, start, end),
        }
    }

    fn placeholder_effect_operation(
        &mut self,
        annotations: Vec<crate::ast::Annotation>,
        start: u32,
    ) -> EffectOperation {
        let span = Span::new(self.source, start, self.prev_end().max(start));
        let name = crate::ast::Ident {
            name: String::new(),
            span,
        };
        let return_type = self.placeholder_type(span);
        EffectOperation {
            annotations,
            name,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type,
            span,
        }
    }
}
