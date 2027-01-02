//! Annotations, type parameters, parameter lists, and modifiers.

use tsp_diagnostics::Span;

use crate::ast::{AccessModifier, Annotation, AnnotationArg, Parameter, TypeKind, TypeParameter};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(in crate::parser) fn parse_annotations(&mut self) -> Vec<Annotation> {
        let mut annotations = Vec::new();
        while self.at(TokenKind::At) {
            annotations.push(self.parse_annotation());
        }
        annotations
    }

    fn parse_annotation(&mut self) -> Annotation {
        let at = self.bump();
        let name = self.parse_qualified_name();
        let arguments = if self.at(TokenKind::LeftParen) {
            self.bump();
            Some(self.parse_delimited_list(
                TokenKind::RightParen,
                "`)`",
                Parser::parse_annotation_argument,
            ))
        } else {
            None
        };
        let end = self.prev_end();
        Annotation {
            name,
            arguments,
            span: Span::new(self.source, at.span.start, end),
        }
    }

    /// Parses one annotation argument.
    ///
    /// Generic type references (`@Inject(Repository<User>)`,
    /// `@Throws(MyError<Int>)`) are parsed as types so the type-argument
    /// brackets never degrade into `<` / `>` comparison operators. Everything
    /// else, including qualified names and string tags, stays an expression.
    fn parse_annotation_argument(&mut self) -> AnnotationArg {
        if self.eat(TokenKind::Ellipsis) {
            return AnnotationArg::Spread(self.parse_assignment_expression());
        }
        if let Some(ty) = self.try_parse_annotation_type_argument() {
            return AnnotationArg::Type(ty);
        }
        AnnotationArg::Expr(self.parse_assignment_expression())
    }

    fn try_parse_annotation_type_argument(&mut self) -> Option<crate::ast::TypeNode> {
        if self.at_keyword(Keyword::Never) {
            return Some(self.parse_type());
        }
        if !self.at_identifier() {
            return None;
        }
        let checkpoint = self.checkpoint();
        let diagnostics_len = self.diagnostics.len();
        let reference = self.parse_type_reference();
        let parsed = !reference.type_args.is_empty()
            && self.diagnostics.len() == diagnostics_len
            && (self.at(TokenKind::Comma) || self.at(TokenKind::RightParen));
        if !parsed {
            self.restore(checkpoint);
            return None;
        }
        let span = reference.span;
        Some(self.type_node(TypeKind::Reference(reference), span))
    }

    pub(in crate::parser) fn parse_type_parameters(&mut self) -> Vec<TypeParameter> {
        if !self.at(TokenKind::Less) {
            return Vec::new();
        }
        self.bump();
        if self.at_gt() {
            self.error(self.current().span, "type parameter list cannot be empty");
            self.consume_gt();
            return Vec::new();
        }
        let mut params = Vec::new();
        let mut in_effect_rows = false;
        loop {
            if self.at_eof() {
                self.error(self.current().span, "expected `>` to close type parameters");
                break;
            }
            if !in_effect_rows && self.at_contextual_with() {
                self.bump();
                in_effect_rows = true;
                if self.at_gt() {
                    self.error(
                        self.current().span,
                        "expected an effect-row identifier after `with`",
                    );
                    self.consume_gt();
                    break;
                }
            }
            if in_effect_rows {
                // After `with`, only effect-row identifiers are allowed.
                if self.at_gt() {
                    break;
                }
                let name = self.expect_identifier("in effect row parameter list");
                let end = self.prev_end();
                params.push(TypeParameter {
                    name: name.clone(),
                    is_effect_row: true,
                    constraint: None,
                    default: None,
                    span: Span::new(self.source, name.span.start, end),
                });
            } else {
                let name = self.expect_identifier("in type parameter list");
                let constraint = if self.eat_keyword(Keyword::Extends) {
                    Some(self.parse_type())
                } else {
                    None
                };
                let default = if self.eat(TokenKind::Assign) {
                    Some(self.parse_type())
                } else {
                    None
                };
                let end = self.prev_end();
                params.push(TypeParameter {
                    name: name.clone(),
                    is_effect_row: false,
                    constraint,
                    default,
                    span: Span::new(self.source, name.span.start, end),
                });
                // `<T with E>` introduces effect rows without a separating comma.
                if self.at_contextual_with() {
                    self.bump();
                    in_effect_rows = true;
                    if self.at_gt() {
                        self.error(
                            self.current().span,
                            "expected an effect-row identifier after `with`",
                        );
                        self.consume_gt();
                        break;
                    }
                    continue;
                }
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                if in_effect_rows && self.at_contextual_with() {
                    self.error(
                        self.current().span,
                        "`with` may only appear once in a type parameter list",
                    );
                    self.bump();
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
                break;
            }
            self.error(
                self.current().span,
                "expected `,` or `>` in type parameter list",
            );
            let before = self.pos;
            while !self.at_gt()
                && !self.at(TokenKind::Comma)
                && !self.at_eof()
                && !self.at(TokenKind::Semicolon)
                && !self.at(TokenKind::RightBrace)
            {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
            } else if self.pos == before {
                self.bump();
            }
            break;
        }
        params
    }

    pub(in crate::parser) fn parse_parameter_list(&mut self) -> Vec<Parameter> {
        if !self.expect(TokenKind::LeftParen, "`(` to start parameter list") {
            return Vec::new();
        }
        self.parse_delimited_list(TokenKind::RightParen, "`)`", Parser::parse_parameter)
    }

    pub(super) fn parse_parameter(&mut self) -> Parameter {
        let start = self.current().span.start;
        let annotations = self.parse_annotations();
        let access = self.parse_access_modifier();
        let is_readonly =
            self.at_modifier_keyword(Keyword::Readonly) && self.eat_keyword(Keyword::Readonly);
        let is_rest = self.eat(TokenKind::Ellipsis);
        let pattern = self.parse_binding_pattern();
        let is_optional = self.eat(TokenKind::Question);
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
        let end = self.prev_end().max(start);
        let span = Span::new(self.source, start, end);
        if is_rest && (is_optional || default.is_some()) {
            self.error(
                span,
                "rest parameter cannot be optional or have a default value",
            );
        }
        Parameter {
            annotations,
            access,
            is_readonly,
            is_rest,
            pattern,
            is_optional,
            ty,
            default,
            span,
        }
    }

    pub(super) fn parse_access_modifier(&mut self) -> Option<AccessModifier> {
        let access = if self.at_modifier_keyword(Keyword::Public) {
            Some(AccessModifier::Public)
        } else if self.at_modifier_keyword(Keyword::Protected) {
            Some(AccessModifier::Protected)
        } else if self.at_modifier_keyword(Keyword::Private) {
            Some(AccessModifier::Private)
        } else {
            None
        };
        if access.is_some() {
            self.bump();
        }
        access
    }

    /// Whether a contextual modifier keyword is used as a modifier rather than
    /// as a member name (`abstract: Int` or `readonly = true`).
    pub(super) fn at_modifier_keyword(&self, keyword: Keyword) -> bool {
        self.at_keyword(keyword)
            && !matches!(
                self.peek_kind(1),
                TokenKind::Colon
                    | TokenKind::Question
                    | TokenKind::Assign
                    | TokenKind::LeftParen
                    | TokenKind::Less
                    | TokenKind::Semicolon
                    | TokenKind::RightBrace
                    | TokenKind::Comma
                    | TokenKind::RightParen
                    | TokenKind::RightBracket
            )
    }

    // ------------------------------------------------------------------
    // Declarations (4.3)
    // ------------------------------------------------------------------
}
