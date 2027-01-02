//! Class declarations and class members (grammar.ebnf 4.3–4.4).

use tsp_diagnostics::Span;

use crate::ast::{Annotation, ClassDeclaration, ClassMember, ExportModifier};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn parse_class_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        export: ExportModifier,
        start: u32,
    ) -> ClassDeclaration {
        let is_abstract = self.eat_keyword(Keyword::Abstract);
        self.expect_keyword(Keyword::Class, "`class`");
        let name = self.parse_identifier();
        if name.is_none() && export != ExportModifier::ExportDefault {
            self.error(self.current().span, "class declaration requires a name");
        }
        let type_params = self.parse_type_parameters();
        let extends = if self.eat_keyword(Keyword::Extends) {
            Some(self.parse_type_reference())
        } else {
            None
        };
        let implements = if self.eat_keyword(Keyword::Implements) {
            self.parse_type_list_until_brace()
        } else {
            Vec::new()
        };
        let mut members = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start class body") {
            members = self.parse_class_members();
        }
        let end = self.prev_end();
        ClassDeclaration {
            annotations,
            export,
            is_abstract,
            name,
            type_params,
            extends,
            implements,
            members,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_class_members(&mut self) -> Vec<ClassMember> {
        let mut members = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            members.push(self.parse_class_member());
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
        self.expect(TokenKind::RightBrace, "`}` to close class body");
        members
    }

    fn parse_class_member(&mut self) -> ClassMember {
        let annotations = self.parse_annotations();
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        if self.at_keyword(Keyword::Static) && self.peek_kind(1) == TokenKind::LeftBrace {
            self.bump();
            let body = self.parse_block_statement();
            let span = Span::new(self.source, start, body.span.end);
            if !annotations.is_empty() {
                self.error(span, "static blocks cannot carry annotations");
            }
            return ClassMember::StaticBlock { body, span };
        }
        let access = self.parse_access_modifier();
        let is_static =
            self.at_modifier_keyword(Keyword::Static) && self.eat_keyword(Keyword::Static);
        let is_abstract =
            self.at_modifier_keyword(Keyword::Abstract) && self.eat_keyword(Keyword::Abstract);
        let is_readonly =
            self.at_modifier_keyword(Keyword::Readonly) && self.eat_keyword(Keyword::Readonly);
        if self.at_keyword(Keyword::Constructor)
            && matches!(self.peek_kind(1), TokenKind::LeftParen | TokenKind::Less)
        {
            self.bump();
            if is_static || is_abstract || is_readonly {
                self.error(
                    Span::new(self.source, start, self.prev_end()),
                    "class constructors cannot be static, abstract, or readonly",
                );
            }
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Constructor {
                annotations,
                access,
                type_params,
                params,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Get)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_readonly {
                self.error_with_code(
                    "E1101",
                    Span::new(self.source, start, self.prev_end()),
                    "class accessors cannot be readonly",
                );
            }
            let name = self.expect_member_name("after `get`");
            self.expect(TokenKind::LeftParen, "`(`");
            self.expect(TokenKind::RightParen, "`)`");
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Getter {
                annotations,
                access,
                is_static,
                is_abstract,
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
            if is_readonly {
                self.error_with_code(
                    "E1101",
                    Span::new(self.source, start, self.prev_end()),
                    "class accessors cannot be readonly",
                );
            }
            let name = self.expect_member_name("after `set`");
            self.expect(TokenKind::LeftParen, "`(`");
            let param = self.parse_parameter();
            self.expect(TokenKind::RightParen, "`)`");
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Setter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                param: Box::new(param),
                body,
                span: Span::new(self.source, start, end),
            };
        }
        let is_async = self.at_modifier_keyword(Keyword::Async) && self.eat_keyword(Keyword::Async);
        let is_generator = self.eat(TokenKind::Star);
        let name = self.expect_member_name("for class member");
        let is_optional = self.eat(TokenKind::Question);
        if self.at(TokenKind::Less) || self.at(TokenKind::LeftParen) {
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let (return_type, with_effects) = self.parse_optional_return_type_and_effects();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            if is_readonly {
                self.error(
                    Span::new(self.source, start, end),
                    "class methods cannot be readonly",
                );
            }
            return ClassMember::Method {
                annotations,
                access,
                is_static,
                is_abstract,
                is_async,
                is_generator,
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
        if is_async || is_generator {
            self.error(
                Span::new(self.source, start, self.prev_end()),
                "class fields cannot be async or generators",
            );
        }
        let ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        };
        let default = if self.eat(TokenKind::Assign) {
            Some(self.parse_assignment_expression())
        } else {
            None
        };
        let end = self.prev_end();
        self.expect_eos();
        ClassMember::Field {
            annotations,
            access,
            is_static,
            is_abstract,
            is_readonly,
            name,
            is_optional,
            ty,
            default,
            span: Span::new(self.source, start, end),
        }
    }
}
