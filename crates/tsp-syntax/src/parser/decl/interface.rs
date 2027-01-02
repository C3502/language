//! Interface declarations and interface members (grammar.ebnf 4.3–4.4).

use tsp_diagnostics::Span;

use crate::ast::{Annotation, InterfaceDeclaration, InterfaceMember};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn parse_interface_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> InterfaceDeclaration {
        self.bump();
        let name = self.expect_identifier("after `interface`");
        let type_params = self.parse_type_parameters();
        let extends = if self.eat_keyword(Keyword::Extends) {
            self.parse_type_list_until_brace()
        } else {
            Vec::new()
        };
        let mut members = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start interface body") {
            members = self.parse_interface_members();
        }
        let end = self.prev_end();
        InterfaceDeclaration {
            annotations,
            is_export,
            name,
            type_params,
            extends,
            members,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_interface_members(&mut self) -> Vec<InterfaceMember> {
        let mut members = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            members.push(self.parse_interface_member());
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
        self.expect(TokenKind::RightBrace, "`}` to close interface body");
        members
    }

    fn parse_interface_member(&mut self) -> InterfaceMember {
        let annotations = self.parse_annotations();
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        let is_default =
            self.at_modifier_keyword(Keyword::Default) && self.eat_keyword(Keyword::Default);
        if self.at_keyword(Keyword::New)
            && matches!(self.peek_kind(1), TokenKind::Less | TokenKind::LeftParen)
        {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            self.bump();
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = self.parse_optional_return_type();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at(TokenKind::LeftParen) || self.at(TokenKind::Less) {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let (return_type, with_effects) = self.parse_optional_return_type_and_effects();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                with_effects,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Get)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let name = self.expect_member_name("after `get`");
            self.expect(TokenKind::LeftParen, "`(`");
            self.expect(TokenKind::RightParen, "`)`");
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            // Outside declaration files, an interface member is a default
            // implementation exactly when it carries a body.
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Getter {
                annotations,
                is_default,
                name,
                return_type,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Set)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let name = self.expect_member_name("after `set`");
            self.expect(TokenKind::LeftParen, "`(`");
            let param = self.parse_parameter();
            self.expect(TokenKind::RightParen, "`)`");
            let body = self.parse_optional_block_or_eos();
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Setter {
                annotations,
                is_default,
                name,
                param: Box::new(param),
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_modifier_keyword(Keyword::Readonly) {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            self.bump();
            let name = self.expect_member_name("after `readonly`");
            let is_optional = self.eat(TokenKind::Question);
            self.expect(TokenKind::Colon, "`:` before interface field type");
            let ty = self.parse_type();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::Field {
                annotations,
                is_readonly: true,
                name,
                is_optional,
                ty,
                span: Span::new(self.source, start, end),
            };
        }
        let name = self.expect_member_name("for interface member");
        let is_optional = self.eat(TokenKind::Question);
        if self.at(TokenKind::Less) || self.at(TokenKind::LeftParen) {
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let (return_type, with_effects) = self.parse_optional_return_type_and_effects();
            let body = self.parse_optional_block_or_eos();
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Method {
                annotations,
                is_default,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                with_effects,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if is_default {
            self.error(
                Span::new(self.source, start, self.prev_end()),
                "`default` is only allowed on interface methods and accessors",
            );
        }
        self.expect(TokenKind::Colon, "`:` before interface field type");
        let ty = self.parse_type();
        let end = self.prev_end();
        self.expect_eos();
        InterfaceMember::Field {
            annotations,
            is_readonly: false,
            name,
            is_optional,
            ty,
            span: Span::new(self.source, start, end),
        }
    }
}
