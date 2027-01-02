//! Arrow functions and `yield` expressions.

use tsp_diagnostics::Span;

use crate::ast::{ArrowBody, ArrowFnExpr, ArrowFnParams, Expr, ExprKind};
use crate::parser::{Checkpoint, Parser};
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn try_parse_arrow_function(&mut self) -> Option<Expr> {
        let start = self.current().span.start;
        let checkpoint = self.checkpoint();
        if self.at_keyword(Keyword::Async) {
            self.bump();
            if let Some(arrow) = self.try_parse_arrow_after_prefix(checkpoint, true, start) {
                return Some(arrow);
            }
            self.restore(checkpoint);
        }
        self.try_parse_arrow_after_prefix(checkpoint, false, start)
    }

    fn try_parse_arrow_after_prefix(
        &mut self,
        checkpoint: Checkpoint,
        is_async: bool,
        start: u32,
    ) -> Option<Expr> {
        if self.at_identifier() {
            let arrow_is_adjacent =
                self.peek_kind(1) == TokenKind::Arrow && !self.peek_token(1).preceded_by_newline;
            if arrow_is_adjacent {
                let Some(ident) = self.parse_identifier() else {
                    self.restore(checkpoint);
                    return None;
                };
                self.bump();
                let body = self.parse_arrow_body();
                let end = arrow_body_end(&body);
                let span = Span::new(self.source, start, end.max(start));
                let arrow = ArrowFnExpr {
                    is_async,
                    params: ArrowFnParams::Ident(ident),
                    return_type: None,
                    with_effects: Vec::new(),
                    body,
                    span,
                };
                return Some(self.expr(ExprKind::ArrowFunction(arrow), span));
            }
            self.restore(checkpoint);
            return None;
        }
        if self.at(TokenKind::LeftParen) || self.at(TokenKind::Less) {
            let type_params = self.parse_type_parameters();
            if !self.at(TokenKind::LeftParen) {
                self.restore(checkpoint);
                return None;
            }
            // Parameter-list recovery can stop on an inner `)` (e.g. the
            // parameter list of `(() => 42)`). Only the matching outer `)`
            // can introduce this speculative arrow's return type or `=>`.
            let mut depth = 0;
            let close = self.tokens[self.pos..]
                .iter()
                .position(|token| {
                    match token.kind {
                        TokenKind::LeftParen => depth += 1,
                        TokenKind::RightParen => {
                            depth -= 1;
                            return depth == 0;
                        }
                        _ => {}
                    }
                    false
                })
                .map(|offset| self.pos + offset);
            let Some(after_close) = close.map(|close| close + 1) else {
                self.restore(checkpoint);
                return None;
            };
            if !self
                .tokens
                .get(after_close)
                .is_some_and(|token| matches!(token.kind, TokenKind::Arrow | TokenKind::Colon))
            {
                self.restore(checkpoint);
                return None;
            }
            let params = self.parse_parameter_list();
            if self.pos != after_close {
                self.restore(checkpoint);
                return None;
            }
            let (return_type, with_effects) = if self.at(TokenKind::Colon) {
                self.bump();
                let ty = self.parse_type();
                let mut with_effects = Vec::new();
                if self.at_contextual_with() && self.has_no_line_terminator() {
                    self.bump();
                    with_effects.push(self.parse_type());
                    while self.at(TokenKind::Comma) {
                        if self.peek_token(1).preceded_by_newline
                            || !crate::parser::ty::starts_type(self.peek_kind(1))
                        {
                            break;
                        }
                        self.bump();
                        with_effects.push(self.parse_type());
                    }
                }
                (Some(Box::new(ty)), with_effects)
            } else {
                (None, Vec::new())
            };
            if !(self.at(TokenKind::Arrow) && self.has_no_line_terminator()) {
                self.restore(checkpoint);
                return None;
            }
            self.bump();
            let body = self.parse_arrow_body();
            let end = arrow_body_end(&body);
            let span = Span::new(self.source, start, end.max(start));
            let arrow = ArrowFnExpr {
                is_async,
                params: ArrowFnParams::List {
                    type_params,
                    params,
                },
                return_type,
                with_effects,
                body,
                span,
            };
            return Some(self.expr(ExprKind::ArrowFunction(arrow), span));
        }
        self.restore(checkpoint);
        None
    }

    fn parse_arrow_body(&mut self) -> ArrowBody {
        if self.at(TokenKind::LeftBrace) {
            ArrowBody::Block(self.parse_block_statement())
        } else {
            ArrowBody::Expr(Box::new(self.parse_assignment_expression()))
        }
    }
}

fn arrow_body_end(body: &ArrowBody) -> u32 {
    match body {
        ArrowBody::Block(block) => block.span.end,
        ArrowBody::Expr(expr) => expr.span.end,
    }
}
