//! Patterns and binding patterns (grammar.ebnf 4.8).
//!
//! Parses match/`catch`/enum patterns (`OrPattern`, `TypePattern`, wildcards,
//! literals, float constants, array and enum patterns) plus the restricted
//! binding patterns used by variables and parameters. Trailing commas are
//! rejected everywhere with a clear diagnostic and recovery.

use tsp_diagnostics::Span;

use super::Parser;
use crate::ast::{
    BindingPattern, FloatConstant, Ident, Literal, LiteralKind, Pattern, PatternKind, QualifiedName,
};
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn parse_pattern(&mut self) -> Pattern {
        let Some(_guard) = self.enter_nesting() else {
            return self.placeholder_pattern(self.current().span);
        };
        if self.at(TokenKind::LeftParen) {
            if let Some(pattern) = self.try_parse_type_pattern() {
                return pattern;
            }
            return self.parse_or_pattern();
        }
        self.parse_pattern_atom()
    }

    /// `"(" "let"? Identifier ":" TypeNode ")"`, disambiguated from `OrPattern`
    /// by speculatively parsing up to the closing parenthesis.
    fn try_parse_type_pattern(&mut self) -> Option<Pattern> {
        let checkpoint = self.checkpoint();
        let diagnostics_len = self.diagnostics.len();
        let open = self.bump();
        let is_mutable = self.eat_keyword(Keyword::Let);
        if !self.at_identifier() {
            self.restore(checkpoint);
            return None;
        }
        let Some(name) = self.parse_identifier() else {
            self.restore(checkpoint);
            return None;
        };
        if !self.eat(TokenKind::Colon) {
            self.restore(checkpoint);
            return None;
        }
        let ty = self.parse_type();
        if !self.at(TokenKind::RightParen) || self.diagnostics.len() != diagnostics_len {
            self.restore(checkpoint);
            return None;
        }
        self.bump();
        let span = Span::new(self.source, open.span.start, self.prev_end());
        Some(self.pattern(
            PatternKind::Type {
                is_mutable,
                name,
                ty,
            },
            span,
        ))
    }

    fn parse_or_pattern(&mut self) -> Pattern {
        let open = self.bump();
        let first = self.parse_pattern_atom();
        let mut elements = vec![first];
        let mut saw_operator = false;
        while self.eat(TokenKind::PipePipe) {
            saw_operator = true;
            elements.push(self.parse_pattern_atom());
        }
        if !saw_operator {
            self.error(
                open.span,
                "expected `||` between alternatives in an or-pattern",
            );
        }
        self.expect(TokenKind::RightParen, "`)` to close or-pattern");
        let span = Span::new(self.source, open.span.start, self.prev_end());
        let kind = if elements.len() == 1 {
            elements
                .pop()
                .map_or(PatternKind::Wildcard, |element| element.kind)
        } else {
            PatternKind::Or(elements)
        };
        self.pattern(kind, span)
    }

    fn parse_pattern_atom(&mut self) -> Pattern {
        if self.at(TokenKind::LeftBracket) {
            return self.parse_array_pattern();
        }
        if self.at(TokenKind::LeftParen) {
            if let Some(pattern) = self.try_parse_type_pattern() {
                return pattern;
            }
            let open = self.current();
            self.error(
                open.span,
                "expected a type pattern `(name: Type)` after `||`",
            );
            self.skip_balanced_parens();
            let span = Span::new(self.source, open.span.start, self.prev_end());
            return self.placeholder_pattern(span);
        }
        if self.at(TokenKind::Minus) {
            return self.parse_negative_pattern();
        }
        if let Some(literal) = self.parse_literal_token() {
            let span = literal.span;
            return self.pattern(PatternKind::Literal(literal), span);
        }
        let start_token = self.current();
        let start = start_token.span.start;
        let is_mutable = self.eat_keyword(Keyword::Let);
        if self.at_identifier() {
            let ident_token = self.current();
            let text = self.token_text(&ident_token);
            if !is_mutable
                && text == "_"
                && !matches!(self.peek_kind(1), TokenKind::Dot | TokenKind::LeftParen)
            {
                let token = self.bump();
                return self.pattern(PatternKind::Wildcard, token.span);
            }
            if !is_mutable && matches!(text, "NaN" | "Infinity") {
                let is_float_atom =
                    !matches!(self.peek_kind(1), TokenKind::Dot | TokenKind::LeftParen);
                if is_float_atom {
                    let token = self.bump();
                    let constant = if text == "NaN" {
                        FloatConstant::NaN
                    } else {
                        FloatConstant::Infinity
                    };
                    return self.pattern(PatternKind::FloatConstant(constant), token.span);
                }
            }
            if matches!(self.peek_kind(1), TokenKind::Dot | TokenKind::LeftParen) {
                // Pattern paths need to remain useful while the user is
                // typing the member after a trailing dot.  Unlike a
                // declaration/type qualified name, a pattern `Enum.` is a
                // valid incomplete editor state: retain the dot and an empty
                // final segment without emitting a parser error.  Name
                // resolution skips that empty segment until the member is
                // completed.
                let path = self.parse_pattern_qualified_name();
                let args = if self.at(TokenKind::LeftParen) {
                    self.bump();
                    Some(
                        self.parse_delimited_list(TokenKind::RightParen, "`)`", |parser| {
                            parser.parse_pattern()
                        }),
                    )
                } else {
                    None
                };
                let span = Span::new(self.source, start, self.prev_end());
                if is_mutable {
                    self.error(span, "`let` is only valid on identifier patterns");
                }
                return self.pattern(PatternKind::Enum { path, args }, span);
            }
            if let Some(name) = self.parse_identifier() {
                let end = name.span.end;
                return self.pattern(
                    PatternKind::Ident { is_mutable, name },
                    Span::new(self.source, start, end),
                );
            }
        }
        self.error(self.current().span, "expected a pattern");
        if !matches!(
            self.current_kind(),
            TokenKind::Eof
                | TokenKind::RightBrace
                | TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::Comma
                | TokenKind::Arrow
                | TokenKind::Semicolon
        ) {
            self.bump();
        }
        let span = Span::new(self.source, start, self.prev_end().max(start));
        self.placeholder_pattern(span)
    }

    /// Parses a qualified enum-pattern path with completion-friendly recovery.
    ///
    /// `parse_qualified_name` reports an error for a missing identifier after
    /// every dot.  That is appropriate for completed declarations, but it
    /// creates cascading diagnostics for an incomplete `match` arm such as
    /// `ArchitectureTarget.`.  Keep a zero-width final segment at the dot end
    /// so the AST/index can still expose the member completion site.
    fn parse_pattern_qualified_name(&mut self) -> QualifiedName {
        let first = self.expect_identifier("in qualified name");
        let start = first.span.start;
        let mut end = first.span.end;
        let mut parts = vec![first];
        while self.at(TokenKind::Dot) {
            let dot = self.bump();
            end = dot.span.end;
            if let Some(part) = self.parse_identifier() {
                end = part.span.end;
                parts.push(part);
            } else {
                parts.push(Ident {
                    name: String::new(),
                    span: Span::new(self.source, dot.span.end, dot.span.end),
                });
                break;
            }
        }
        QualifiedName {
            parts,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_negative_pattern(&mut self) -> Pattern {
        let minus = self.bump();
        if self.at_identifier() && self.current_ident_text() == Some("Infinity") {
            let token = self.bump();
            let span = Span::new(self.source, minus.span.start, token.span.end);
            return self.pattern(PatternKind::FloatConstant(FloatConstant::NegInfinity), span);
        }
        if matches!(
            self.current_kind(),
            TokenKind::IntLiteral | TokenKind::FloatLiteral
        ) {
            let token = self.bump();
            let raw = format!("-{}", self.token_text(&token));
            let kind = if token.kind == TokenKind::IntLiteral {
                LiteralKind::Int(raw)
            } else {
                LiteralKind::Float(raw)
            };
            let span = Span::new(self.source, minus.span.start, token.span.end);
            let literal = Literal { kind, span };
            return self.pattern(PatternKind::Literal(literal), span);
        }
        self.error(
            self.current().span,
            "expected a number or `Infinity` after `-` in pattern",
        );
        let span = Span::new(self.source, minus.span.start, self.prev_end());
        self.placeholder_pattern(span)
    }

    fn parse_array_pattern(&mut self) -> Pattern {
        let open = self.bump();
        let mut elements = Vec::new();
        let mut rest = None;
        self.parse_array_pattern_elements(
            |parser| parser.parse_pattern(),
            |_parser, element| {
                elements.push(element);
            },
            |_parser, pattern| {
                rest = Some(Box::new(pattern));
            },
        );
        self.expect(TokenKind::RightBracket, "`]` to close array pattern");
        let span = Span::new(self.source, open.span.start, self.prev_end());
        self.pattern(PatternKind::Array { elements, rest }, span)
    }

    pub(super) fn parse_binding_pattern(&mut self) -> BindingPattern {
        let Some(_guard) = self.enter_nesting() else {
            let span = self.current().span;
            return BindingPattern::Ident {
                is_mutable: false,
                name: crate::ast::Ident {
                    name: String::new(),
                    span,
                },
                span,
            };
        };
        if self.at(TokenKind::LeftBracket) {
            return self.parse_array_binding_pattern();
        }
        if let Some(name) = self.parse_identifier() {
            let span = name.span;
            return BindingPattern::Ident {
                is_mutable: false,
                name,
                span,
            };
        }
        let span = self.current().span;
        self.error(span, "expected a binding pattern");
        BindingPattern::Ident {
            is_mutable: false,
            name: crate::ast::Ident {
                name: String::new(),
                span,
            },
            span,
        }
    }

    fn parse_array_binding_pattern(&mut self) -> BindingPattern {
        let open = self.bump();
        let mut elements = Vec::new();
        let mut rest = None;
        self.parse_array_pattern_elements(
            |parser| parser.parse_binding_pattern(),
            |_parser, element| elements.push(element),
            |_parser, pattern| rest = Some(Box::new(pattern)),
        );
        self.expect(TokenKind::RightBracket, "`]` to close array pattern");
        let span = Span::new(self.source, open.span.start, self.prev_end());
        BindingPattern::Array {
            elements,
            rest,
            span,
        }
    }

    /// Shared hole/rest/trailing-comma loop for `Pattern` and `BindingPattern`
    /// array forms. The opening `[` has already been consumed.
    fn parse_array_pattern_elements<T>(
        &mut self,
        mut parse_element: impl FnMut(&mut Self) -> T,
        mut push_element: impl FnMut(&mut Self, Option<T>),
        mut set_rest: impl FnMut(&mut Self, T),
    ) {
        loop {
            if self.at(TokenKind::RightBracket) {
                return;
            }
            if self.at_eof() {
                self.error(self.current().span, "expected `]` to close array pattern");
                return;
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    return;
                }
                push_element(self, None);
                continue;
            }
            if self.at(TokenKind::Ellipsis) {
                let ellipsis = self.bump();
                let pattern = parse_element(self);
                if self.at(TokenKind::Comma) {
                    let comma = self.bump();
                    self.report_trailing_comma(comma.span);
                    while !self.at(TokenKind::RightBracket) && !self.at_eof() {
                        self.bump();
                    }
                } else if !self.at(TokenKind::RightBracket) {
                    self.error(
                        ellipsis.span,
                        "rest pattern must be the last element of an array pattern",
                    );
                    while !self.at(TokenKind::RightBracket) && !self.at_eof() {
                        self.bump();
                    }
                }
                set_rest(self, pattern);
                return;
            }
            let element = parse_element(self);
            push_element(self, Some(element));
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    return;
                }
                continue;
            }
            if self.at(TokenKind::RightBracket) {
                return;
            }
            self.error(self.current().span, "expected `,` or `]` in array pattern");
            while !matches!(
                self.current_kind(),
                TokenKind::RightBracket | TokenKind::Comma | TokenKind::Eof
            ) {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    return;
                }
                continue;
            }
            return;
        }
    }

    fn placeholder_pattern(&mut self, span: Span) -> Pattern {
        self.pattern(
            PatternKind::Ident {
                is_mutable: false,
                name: crate::ast::Ident {
                    name: String::new(),
                    span,
                },
            },
            span,
        )
    }
}
