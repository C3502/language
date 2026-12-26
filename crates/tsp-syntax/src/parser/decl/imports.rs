//! Import clauses and export clause bodies (grammar.ebnf 4.2).

use tsp_diagnostics::Span;

use crate::ast::{
    Annotation, ExportDeclaration, ExportKind, ExportSpecifier, Ident, ImportClause,
    ImportDeclaration, ImportSpecifier,
};
use crate::parser::{is_identifier_kind, Parser};
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn parse_import_declaration(
        &mut self,
        annotations: Vec<Annotation>,
    ) -> ImportDeclaration {
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        self.bump();
        if self.at(TokenKind::StringLiteral) {
            let source_span = self.current().span;
            let source = self.parse_string_literal_raw();
            let end = self.prev_end();
            self.expect_eos();
            return ImportDeclaration {
                annotations,
                is_type_only: false,
                clause: None,
                source,
                source_span: Some(source_span),
                span: Span::new(self.source, start, end),
            };
        }
        let is_type_only = self.at_keyword(Keyword::Type) && self.type_is_import_modifier();
        if is_type_only {
            self.bump();
        }
        let clause = self.parse_import_clause();
        self.expect_keyword(Keyword::From, "`from`");
        let source_span = self
            .at(TokenKind::StringLiteral)
            .then(|| self.current().span);
        let source = self.parse_string_literal_raw();
        let end = self.prev_end();
        self.expect_eos();
        ImportDeclaration {
            annotations,
            is_type_only,
            clause: Some(clause),
            source,
            source_span,
            span: Span::new(self.source, start, end),
        }
    }

    fn type_is_import_modifier(&self) -> bool {
        match self.peek_kind(1) {
            TokenKind::LeftBrace | TokenKind::Star => true,
            TokenKind::Keyword(Keyword::From) | TokenKind::Comma => false,
            kind => is_identifier_kind(kind),
        }
    }

    fn parse_import_clause(&mut self) -> ImportClause {
        let start = self.current().span.start;
        let mut default = None;
        let mut namespace = None;
        let mut named = None;
        if self.at_identifier() {
            default = self.parse_identifier();
            if self.eat(TokenKind::Comma) {
                if self.at(TokenKind::Star) {
                    namespace = Some(self.parse_namespace_import());
                } else if self.at(TokenKind::LeftBrace) {
                    named = Some(self.parse_named_imports());
                } else {
                    self.error(
                        self.current().span,
                        "expected `* as` or `{` after `,` in import clause",
                    );
                }
            }
        } else if self.at(TokenKind::Star) {
            namespace = Some(self.parse_namespace_import());
        } else if self.at(TokenKind::LeftBrace) {
            named = Some(self.parse_named_imports());
        } else {
            self.error(self.current().span, "expected import clause");
        }
        let end = self.prev_end().max(start);
        ImportClause {
            default,
            namespace,
            named,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_namespace_import(&mut self) -> Ident {
        self.expect(TokenKind::Star, "`*`");
        self.expect_keyword(Keyword::As, "`as`");
        self.expect_identifier("after `as`")
    }

    fn parse_named_imports(&mut self) -> Vec<ImportSpecifier> {
        self.expect(TokenKind::LeftBrace, "`{`");
        self.parse_delimited_list(TokenKind::RightBrace, "`}`", Parser::parse_import_specifier)
    }

    fn parse_import_specifier(&mut self) -> ImportSpecifier {
        let start = self.current().span.start;
        let is_type_only = self.at_keyword(Keyword::Type) && self.type_is_specifier_modifier();
        if is_type_only {
            self.bump();
        }
        let name = self.expect_identifier("in import/export specifier");
        let alias = if self.eat_keyword(Keyword::As) {
            Some(self.expect_identifier("after `as`"))
        } else {
            None
        };
        let end = self.prev_end();
        ImportSpecifier {
            is_type_only,
            name,
            alias,
            span: Span::new(self.source, start, end),
        }
    }

    fn type_is_specifier_modifier(&self) -> bool {
        match self.peek_kind(1) {
            TokenKind::Comma | TokenKind::RightBrace | TokenKind::Keyword(Keyword::As) => false,
            kind => is_identifier_kind(kind),
        }
    }

    pub(super) fn parse_export_declaration_body(
        &mut self,
        annotations: Vec<Annotation>,
        is_type_only: bool,
        start: u32,
    ) -> ExportDeclaration {
        let mut source_span = None;
        let kind = if self.eat(TokenKind::Star) {
            let alias = if self.eat_keyword(Keyword::As) {
                Some(self.expect_identifier("after `as`"))
            } else {
                None
            };
            self.expect_keyword(Keyword::From, "`from`");
            source_span = self
                .at(TokenKind::StringLiteral)
                .then(|| self.current().span);
            let source = self.parse_string_literal_raw();
            ExportKind::All(alias, source)
        } else if self.at(TokenKind::LeftBrace) {
            self.bump();
            let specifiers: Vec<ExportSpecifier> = self.parse_delimited_list(
                TokenKind::RightBrace,
                "`}`",
                Parser::parse_import_specifier,
            );
            let source = if self.eat_keyword(Keyword::From) {
                source_span = self
                    .at(TokenKind::StringLiteral)
                    .then(|| self.current().span);
                Some(self.parse_string_literal_raw())
            } else {
                None
            };
            ExportKind::Named(specifiers, source)
        } else {
            self.error(
                self.current().span,
                "expected `{` or `*` in export declaration",
            );
            ExportKind::Named(Vec::new(), None)
        };
        let end = self.prev_end();
        self.expect_eos();
        ExportDeclaration {
            annotations,
            is_type_only,
            kind,
            source_span,
            span: Span::new(self.source, start, end),
        }
    }
}
