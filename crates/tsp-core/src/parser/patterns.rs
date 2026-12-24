//! Parser implementation: pattern parsing.

use super::*;

impl Parser {
    pub(super) fn parse_pattern(&mut self) -> ParseResult<Pattern> {
        let start = self.current().span.start;

        if self.check_punct(Punctuation::Ellipsis) {
            return Err(Diagnostic::error(
                self.current().span,
                "rest patterns are only allowed inside array patterns",
            ));
        }

        if self.eat_punct(Punctuation::LeftParen) {
            let paren_start = self.previous().span.start;
            if matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            ) && self.peek(1).kind == TokenKind::Punctuation(Punctuation::Colon)
            {
                let binding = self.expect_identifier()?;
                self.expect_punct(Punctuation::Colon, "expected `:` in the type pattern")?;
                let type_node =
                    self.with_type_position(TypePosition::MatchPattern, Self::parse_type_node)?;
                let end = self
                    .expect_punct(
                        Punctuation::RightParen,
                        "expected `)` after the type pattern",
                    )?
                    .span
                    .end;
                return Ok(Pattern {
                    span: Span::new(paren_start, end),
                    kind: PatternKind::Type {
                        binding: Some(binding),
                        type_node,
                    },
                });
            }

            let first = self.parse_pattern()?;
            if self.eat_punct(Punctuation::PipePipe) {
                let mut alternatives = vec![first];
                loop {
                    alternatives.push(self.parse_pattern()?);
                    if !self.eat_punct(Punctuation::PipePipe) {
                        break;
                    }
                }
                let end = self
                    .expect_punct(Punctuation::RightParen, "expected `)` after the pattern")?
                    .span
                    .end;
                return Ok(Pattern {
                    span: Span::new(paren_start, end),
                    kind: PatternKind::Or(alternatives),
                });
            }
            let end = self
                .expect_punct(Punctuation::RightParen, "expected `)` after the pattern")?
                .span
                .end;
            return Ok(Pattern {
                span: Span::new(paren_start, end),
                kind: first.kind,
            });
        }

        if self.check_punct(Punctuation::LeftBracket) {
            return self.parse_array_pattern();
        }

        match self.current().kind {
            TokenKind::Int => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Int(token.text)),
                });
            }
            TokenKind::Float => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Float(token.text)),
                });
            }
            TokenKind::String => {
                let value = self.parse_string_literal()?;
                return Ok(Pattern {
                    span: value.span,
                    kind: PatternKind::Literal(PatternLiteral::String(value)),
                });
            }
            TokenKind::Keyword(Keyword::True | Keyword::False) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Boolean(
                        token.kind == TokenKind::Keyword(Keyword::True),
                    )),
                });
            }
            TokenKind::Keyword(Keyword::Null) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Null),
                });
            }
            TokenKind::Keyword(Keyword::Undefined) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Undefined),
                });
            }
            TokenKind::Punctuation(Punctuation::Minus) => {
                let minus = self.bump();
                if self.check(TokenKind::Int) {
                    let number = self.bump();
                    let span = minus.span.cover(number.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::Literal(PatternLiteral::Int(format!(
                            "-{}",
                            number.text
                        ))),
                    });
                }
                if self.check(TokenKind::Float) {
                    let number = self.bump();
                    let span = minus.span.cover(number.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::Literal(PatternLiteral::Float(format!(
                            "-{}",
                            number.text
                        ))),
                    });
                }
                if self.check_word("Infinity") {
                    let name = self.expect_word_identifier()?;
                    let span = minus.span.cover(name.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::FloatConstant(Identifier::new(span, "-Infinity")),
                    });
                }
                return Err(Diagnostic::error(
                    minus.span,
                    "only `-Infinity` is allowed as a negative pattern literal",
                ));
            }
            _ => {}
        }

        if matches!(
            self.current().kind,
            TokenKind::Identifier | TokenKind::Keyword(_)
        ) {
            if self.check_word("_") {
                let span = self.bump().span;
                return Ok(Pattern {
                    span,
                    kind: PatternKind::Wildcard,
                });
            }
            if self.check_word("NaN") || self.check_word("Infinity") {
                let identifier = self.expect_word_identifier()?;
                return Ok(Pattern {
                    span: identifier.span,
                    kind: PatternKind::FloatConstant(identifier),
                });
            }

            let first = self.expect_identifier()?;
            let first_span = first.span;
            let mut segments = vec![first.clone()];
            while self.eat_punct(Punctuation::Dot) {
                segments.push(self.expect_word_identifier()?);
            }

            let payload = if self.eat_punct(Punctuation::LeftParen) {
                let mut patterns = Vec::new();
                while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
                    patterns.push(self.parse_pattern()?);
                    if !self.eat_punct(Punctuation::Comma) {
                        break;
                    }
                }
                self.expect_punct(
                    Punctuation::RightParen,
                    "expected `)` after the enum pattern payload",
                )?;
                Some(patterns)
            } else {
                None
            };

            if segments.len() > 1 || payload.is_some() {
                let member = segments.last().unwrap().clone();
                let name_segments = if segments.len() > 1 {
                    segments[..segments.len() - 1].to_vec()
                } else {
                    vec![member.clone()]
                };
                let name_span = Span::new(
                    name_segments.first().unwrap().span.start,
                    name_segments.last().unwrap().span.end,
                );
                let name = EntityName {
                    span: name_span,
                    segments: name_segments,
                };
                let end = payload
                    .as_ref()
                    .map(|_| self.previous().span.end)
                    .unwrap_or(member.span.end);
                return Ok(Pattern {
                    span: Span::new(start, end),
                    kind: PatternKind::Enum {
                        name,
                        member,
                        payload,
                    },
                });
            }

            return Ok(Pattern {
                span: first_span,
                kind: PatternKind::Binding(first),
            });
        }

        Err(self.error_current("expected a pattern"))
    }

    pub(super) fn parse_array_pattern(&mut self) -> ParseResult<Pattern> {
        let start = self
            .expect_punct(Punctuation::LeftBracket, "expected `[`")?
            .span
            .start;
        let mut elements = Vec::new();

        while !self.check_punct(Punctuation::RightBracket) && !self.at_eof() {
            if self.eat_punct(Punctuation::Comma) {
                elements.push(Pattern {
                    span: self.previous().span,
                    kind: PatternKind::Hole,
                });
                continue;
            }
            if self.check_punct(Punctuation::Ellipsis) {
                let rest_start = self.bump().span.start;
                let inner = self.parse_pattern()?;
                let span = Span::new(rest_start, inner.span.end);
                elements.push(Pattern {
                    span,
                    kind: PatternKind::Rest(Box::new(inner)),
                });
                if self.eat_punct(Punctuation::Comma) {
                    return Err(self.error_current("an array rest pattern must be last"));
                }
                break;
            }
            elements.push(self.parse_pattern()?);
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBracket,
                "expected `]` after the array pattern",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Pattern {
            span,
            kind: PatternKind::Array(ArrayPattern { span, elements }),
        })
    }
}
