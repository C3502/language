//! Template literals, `match` expressions, and `quote` expressions.

use tsp_diagnostics::Span;

use crate::ast::{
    Expr, ExprKind, Interpolation, MatchArm, MatchArmBody, MatchExpr, QuoteExpr, QuotePart,
    TemplateExpr, TemplatePart, TypeNode,
};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    fn parse_template_parts(&mut self) -> (Vec<TemplatePart>, u32) {
        let first = self.current();
        let mut parts = Vec::new();
        match first.kind {
            TokenKind::TemplateNoSub => {
                self.bump();
                let raw_start = first.span.start + 1;
                let raw_end = if self.slice(first.span).ends_with('`') {
                    first.span.end.saturating_sub(1)
                } else {
                    first.span.end
                };
                push_raw_part(&mut parts, self.source, raw_start, raw_end);
                (parts, first.span.end)
            }
            TokenKind::TemplateHead => {
                let head = self.bump();
                let raw_start = head.span.start + 1;
                let raw_end = if self.slice(head.span).ends_with("${") {
                    head.span.end.saturating_sub(2)
                } else {
                    head.span.end
                };
                push_raw_part(&mut parts, self.source, raw_start, raw_end);
                let mut interpolation_start = head.span.end.saturating_sub(2);
                loop {
                    let expr = if matches!(
                        self.current_kind(),
                        TokenKind::TemplateMiddle | TokenKind::TemplateTail
                    ) {
                        let span = self.current().span;
                        self.error(span, "expected an expression in template interpolation");
                        self.placeholder_expr(span)
                    } else {
                        self.parse_expression()
                    };
                    let token = self.current();
                    match token.kind {
                        TokenKind::TemplateMiddle => {
                            let mid = self.bump();
                            let interpolation_end = mid.span.start + 1;
                            parts.push(TemplatePart::Interpolation(Interpolation {
                                expr,
                                is_spread: false,
                                span: Span::new(
                                    self.source,
                                    interpolation_start,
                                    interpolation_end,
                                ),
                            }));
                            let raw_start = mid.span.start + 1;
                            let raw_end = if self.slice(mid.span).ends_with("${") {
                                mid.span.end.saturating_sub(2)
                            } else {
                                mid.span.end
                            };
                            push_raw_part(&mut parts, self.source, raw_start, raw_end);
                            interpolation_start = mid.span.end.saturating_sub(2);
                        }
                        TokenKind::TemplateTail => {
                            let tail = self.bump();
                            let interpolation_end = tail.span.start + 1;
                            parts.push(TemplatePart::Interpolation(Interpolation {
                                expr,
                                is_spread: false,
                                span: Span::new(
                                    self.source,
                                    interpolation_start,
                                    interpolation_end,
                                ),
                            }));
                            let raw_start = tail.span.start + 1;
                            let raw_end = if self.slice(tail.span).ends_with('`') {
                                tail.span.end.saturating_sub(1)
                            } else {
                                tail.span.end
                            };
                            push_raw_part(&mut parts, self.source, raw_start, raw_end);
                            return (parts, tail.span.end);
                        }
                        _ => {
                            self.error(token.span, "expected `}` to close template interpolation");
                            let end = self.prev_end();
                            return (parts, end);
                        }
                    }
                }
            }
            _ => {
                self.error(first.span, "expected a template literal");
                (parts, first.span.end)
            }
        }
    }

    pub(super) fn parse_template_expression(
        &mut self,
        tag: Option<Box<Expr>>,
        type_args: Vec<TypeNode>,
        tag_start: Option<u32>,
    ) -> Expr {
        let template_start = self.current().span.start;
        let tag_start = tag
            .as_ref()
            .map(|expr| expr.span.start)
            .or(tag_start)
            .unwrap_or(template_start);
        let (parts, end) = self.parse_template_parts();
        let span = Span::new(self.source, tag_start, end.max(tag_start));
        self.expr(
            ExprKind::Template(TemplateExpr {
                tag,
                type_args,
                parts,
                span,
            }),
            span,
        )
    }

    pub(super) fn parse_match_expression(&mut self) -> Expr {
        let keyword = self.bump();
        let start = keyword.span.start;
        self.expect(TokenKind::LeftParen, "`(` after `match`");
        let scrutinee = self.parse_expression();
        self.expect(TokenKind::RightParen, "`)` after match scrutinee");
        let mut arms = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start match expression") {
            loop {
                if self.at(TokenKind::RightBrace) {
                    self.bump();
                    break;
                }
                if self.at_eof() {
                    self.error(
                        self.current().span,
                        "expected `}` to close match expression",
                    );
                    break;
                }
                let before = (self.pos, self.pending_gt);
                let arm_start = self.current().span.start;
                let pattern = self.parse_pattern();
                let guard = if self.eat_keyword(Keyword::If) {
                    self.expect(TokenKind::LeftParen, "`(` after `if` in match guard");
                    let guard = self.parse_expression();
                    self.expect(TokenKind::RightParen, "`)` after match guard");
                    Some(Box::new(guard))
                } else {
                    None
                };
                self.expect(TokenKind::Arrow, "`=>` in match arm");
                let body = if self.at(TokenKind::LeftBrace) {
                    MatchArmBody::Block(self.parse_block_statement())
                } else {
                    MatchArmBody::Expr(Box::new(self.parse_expression()))
                };
                let arm_end = self.prev_end().max(arm_start);
                arms.push(MatchArm {
                    pattern,
                    guard,
                    body,
                    span: Span::new(self.source, arm_start, arm_end),
                });
                if self.at(TokenKind::Comma) {
                    let comma = self.bump();
                    if self.at(TokenKind::RightBrace) {
                        self.report_trailing_comma(comma.span);
                        self.bump();
                        break;
                    }
                    continue;
                }
                if self.at(TokenKind::RightBrace) {
                    self.bump();
                    break;
                }
                self.error(
                    self.current().span,
                    "expected `,` or `}` in match expression",
                );
                if (self.pos, self.pending_gt) == before {
                    self.bump();
                }
                while !self.at(TokenKind::Comma)
                    && !self.at(TokenKind::RightBrace)
                    && !self.at_eof()
                {
                    self.bump();
                }
                if self.at(TokenKind::Comma) {
                    let comma = self.bump();
                    if self.at(TokenKind::RightBrace) {
                        self.report_trailing_comma(comma.span);
                        self.bump();
                        break;
                    }
                    continue;
                }
                if self.at(TokenKind::RightBrace) {
                    self.bump();
                }
                break;
            }
        }
        let end = self.prev_end().max(start);
        let span = Span::new(self.source, start, end);
        self.expr(
            ExprKind::Match(MatchExpr {
                scrutinee: Box::new(scrutinee),
                arms,
                span,
            }),
            span,
        )
    }

    pub(super) fn parse_quote_expression(&mut self) -> Expr {
        let keyword = self.bump();
        let start = keyword.span.start;
        let opening = self.bump();
        let mut parts = Vec::new();
        let mut raw_start: Option<u32> = None;
        let mut raw_end = opening.span.end;
        let mut cursor = opening.span.end;
        let mut saw_part = false;
        let mut depth = 0usize;
        let mut closed = false;
        let mut end = start;
        while !self.at_eof() {
            if depth == 0 && self.at(TokenKind::RightBrace) {
                flush_quote_raw(&mut parts, self.source, &mut raw_start, raw_end);
                let close = self.bump();
                end = close.span.end;
                closed = true;
                break;
            }
            if self.at_quote_interpolation_start() {
                let interpolation_start = self.current().span.start;
                if raw_start.is_some() {
                    raw_end = raw_end.max(interpolation_start);
                } else if saw_part && cursor < interpolation_start {
                    parts.push(QuotePart::Raw(Span::new(
                        self.source,
                        cursor,
                        interpolation_start,
                    )));
                }
                flush_quote_raw(&mut parts, self.source, &mut raw_start, raw_end);
                let dollar = self.bump();
                let interpolation_start = dollar.span.start;
                self.bump();
                let is_spread = self.eat(TokenKind::Ellipsis);
                let expr = if self.at(TokenKind::RightBrace) {
                    let span = self.current().span;
                    self.error(span, "expected an expression in quote interpolation");
                    self.placeholder_expr(span)
                } else {
                    self.parse_expression()
                };
                let interpolation_end = if self.at(TokenKind::RightBrace) {
                    self.bump().span.end
                } else {
                    self.error(
                        self.current().span,
                        "expected `}` to close quote interpolation",
                    );
                    self.prev_end()
                };
                parts.push(QuotePart::Interpolation(Interpolation {
                    expr,
                    is_spread,
                    span: Span::new(self.source, interpolation_start, interpolation_end),
                }));
                cursor = interpolation_end;
                saw_part = true;
                continue;
            }
            let token = self.current();
            if raw_start.is_none() {
                raw_start = Some(if saw_part { cursor } else { token.span.start });
            }
            if token.kind == TokenKind::LeftBrace {
                depth += 1;
            } else if token.kind == TokenKind::RightBrace {
                depth = depth.saturating_sub(1);
            }
            raw_end = token.span.end;
            saw_part = true;
            self.bump();
        }
        if !closed {
            flush_quote_raw(&mut parts, self.source, &mut raw_start, raw_end);
            let span = Span::new(self.source, start, self.prev_end().max(start));
            self.error(span, "unterminated quote expression");
            end = self.prev_end().max(start);
        }
        let span = Span::new(self.source, start, end.max(start));
        self.expr(ExprKind::Quote(QuoteExpr { parts, span }), span)
    }

    fn at_quote_interpolation_start(&self) -> bool {
        if self.current_kind() != TokenKind::Ident || self.current_ident_text() != Some("$") {
            return false;
        }
        let next = self.peek_token(1);
        next.kind == TokenKind::LeftBrace && self.current().span.end == next.span.start
    }
}

fn push_raw_part(
    parts: &mut Vec<TemplatePart>,
    source: tsp_diagnostics::SourceId,
    start: u32,
    end: u32,
) {
    if start < end {
        parts.push(TemplatePart::Raw(Span::new(source, start, end)));
    }
}

fn flush_quote_raw(
    parts: &mut Vec<QuotePart>,
    source: tsp_diagnostics::SourceId,
    raw_start: &mut Option<u32>,
    raw_end: u32,
) {
    if let Some(start) = raw_start.take() {
        if start < raw_end {
            parts.push(QuotePart::Raw(Span::new(source, start, raw_end)));
        }
    }
}
