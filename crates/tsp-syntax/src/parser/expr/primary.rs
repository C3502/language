//! Primary expressions: literals, arrays, parenthesized expressions, and
//! class/import/function expressions.

use tsp_diagnostics::Span;

use crate::ast::{
    ArrayElement, BlockStmt, Expr, ExprKind, GeneratorFnExpr, Literal, LiteralKind, TryExpr,
};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

use super::{starts_deleted_operand, starts_expression};

impl Parser<'_> {
    pub(super) fn parse_primary_expression(&mut self) -> Expr {
        if self.at(TokenKind::Slash) || self.at(TokenKind::SlashAssign) {
            let literal = self.rescan_regex_here();
            let span = literal.span;
            return self.expr(ExprKind::Literal(literal), span);
        }
        if let Some(literal) = self.parse_literal_token() {
            let span = literal.span;
            return self.expr(ExprKind::Literal(literal), span);
        }
        match self.current_kind() {
            TokenKind::TemplateNoSub | TokenKind::TemplateHead => {
                return self.parse_template_expression(None, Vec::new(), None)
            }
            TokenKind::LeftBracket => return self.parse_array_literal(),
            TokenKind::LeftBrace => {
                let token = self.current();
                self.error(token.span, "object literals were removed from TSP");
                self.skip_balanced_braces();
                let span = Span::new(self.source, token.span.start, self.prev_end());
                return self.placeholder_expr(span);
            }
            TokenKind::LeftParen => return self.parse_parenthesized_expression(),
            TokenKind::Keyword(Keyword::This) => {
                let token = self.bump();
                return self.expr(ExprKind::This, token.span);
            }
            TokenKind::Keyword(Keyword::Super) => {
                let token = self.bump();
                return self.expr(ExprKind::Super, token.span);
            }
            TokenKind::Keyword(Keyword::Class) => return self.reject_class_expression(),
            TokenKind::Keyword(Keyword::Import) => return self.parse_import_expression(),
            TokenKind::Keyword(Keyword::Try) => {
                let token = self.bump();
                let (body, catches, finally, span) =
                    self.parse_try_tail(token.span.start, token.span.start);
                return self.expr(
                    ExprKind::Try(TryExpr {
                        body,
                        catches,
                        finally,
                        span,
                    }),
                    span,
                );
            }
            TokenKind::Keyword(Keyword::Function) => return self.parse_function_expression(),
            TokenKind::Keyword(Keyword::Async)
                if self.peek_kind(1) == TokenKind::Keyword(Keyword::Function) =>
            {
                return self.parse_function_expression();
            }
            TokenKind::Keyword(Keyword::Match)
                if self.peek_kind(1) == TokenKind::LeftParen
                    && self.paren_group_followed_by_brace(1) =>
            {
                return self.parse_match_expression();
            }
            TokenKind::Keyword(Keyword::Quote) if self.peek_kind(1) == TokenKind::LeftBrace => {
                return self.parse_quote_expression();
            }
            TokenKind::Keyword(Keyword::Void) => {
                let keyword = self.bump();
                self.error(keyword.span, "the `void` operator was removed from TSP");
                if starts_expression(self.current_kind()) {
                    let _ = self.parse_unary_expression();
                }
                let span = Span::new(self.source, keyword.span.start, self.prev_end());
                return self.placeholder_expr(span);
            }
            TokenKind::Keyword(Keyword::Typeof) => {
                let keyword = self.bump();
                self.error(
                    keyword.span,
                    "`typeof` is only valid in type queries, not expressions",
                );
                if starts_expression(self.current_kind()) {
                    let _ = self.parse_unary_expression();
                }
                let span = Span::new(self.source, keyword.span.start, self.prev_end());
                return self.placeholder_expr(span);
            }
            _ => {}
        }
        if self.at_identifier() {
            if self.current_ident_text() == Some("delete")
                && starts_deleted_operand(self.peek_kind(1))
            {
                let token = self.bump();
                self.error(token.span, "the `delete` operator was removed from TSP");
                if starts_expression(self.current_kind()) {
                    let _ = self.parse_unary_expression();
                }
                let span = Span::new(self.source, token.span.start, self.prev_end());
                return self.placeholder_expr(span);
            }
            if let Some(ident) = self.parse_identifier() {
                let span = ident.span;
                return self.expr(ExprKind::Ident(ident), span);
            }
        }
        let token = self.current();
        self.error(token.span, "expected an expression");
        if !matches!(
            token.kind,
            TokenKind::Eof
                | TokenKind::RightBrace
                | TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::Comma
                | TokenKind::Semicolon
        ) {
            self.bump();
        }
        let span = Span::new(
            self.source,
            token.span.start,
            self.prev_end().max(token.span.end),
        );
        self.placeholder_expr(span)
    }

    /// Parses a literal token that carries no parser context. Regexp literals
    /// are handled separately by rescanning `/` in primary position.
    pub(in crate::parser) fn parse_literal_token(&mut self) -> Option<Literal> {
        let token = self.current();
        let kind = match token.kind {
            TokenKind::IntLiteral => LiteralKind::Int(self.token_text(&token).to_string()),
            TokenKind::FloatLiteral => LiteralKind::Float(self.token_text(&token).to_string()),
            TokenKind::StringLiteral => LiteralKind::String(self.token_text(&token).to_string()),
            TokenKind::Keyword(Keyword::True) => LiteralKind::Boolean(true),
            TokenKind::Keyword(Keyword::False) => LiteralKind::Boolean(false),
            TokenKind::Keyword(Keyword::Null) => LiteralKind::Null,
            TokenKind::Keyword(Keyword::Undefined) => LiteralKind::Undefined,
            _ => return None,
        };
        self.bump();
        Some(Literal {
            kind,
            span: token.span,
        })
    }

    fn parse_parenthesized_expression(&mut self) -> Expr {
        let open = self.bump();
        let inner = self.parse_expression();
        self.expect(
            TokenKind::RightParen,
            "`)` to close parenthesized expression",
        );
        let span = Span::new(self.source, open.span.start, self.prev_end());
        self.expr(ExprKind::Paren(Box::new(inner)), span)
    }

    fn parse_array_literal(&mut self) -> Expr {
        let open = self.bump();
        let mut elements: Vec<Option<ArrayElement>> = Vec::new();
        loop {
            if self.at(TokenKind::RightBracket) {
                self.bump();
                break;
            }
            if self.at_eof() {
                self.error(self.current().span, "expected `]` to close array literal");
                break;
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                elements.push(None);
                continue;
            }
            let start = self.current().span.start;
            let is_spread = self.eat(TokenKind::Ellipsis);
            let expr = self.parse_assignment_expression();
            let end = self.prev_end().max(expr.span.end);
            elements.push(Some(ArrayElement {
                is_spread,
                expr,
                span: Span::new(self.source, start, end),
            }));
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBracket) {
                self.bump();
                break;
            }
            self.error(self.current().span, "expected `,` or `]` in array literal");
            while !matches!(
                self.current_kind(),
                TokenKind::Comma | TokenKind::RightBracket | TokenKind::Eof
            ) {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBracket) {
                self.bump();
            }
            break;
        }
        let span = Span::new(self.source, open.span.start, self.prev_end());
        self.expr(ExprKind::Array(elements), span)
    }

    fn reject_class_expression(&mut self) -> Expr {
        let keyword = self.bump();
        self.error(
            keyword.span,
            "class expressions are not supported in TSP; use a class declaration",
        );
        if self.at_identifier() {
            self.bump();
        }
        if self.at(TokenKind::LeftBrace) {
            self.skip_balanced_braces();
        }
        let span = Span::new(self.source, keyword.span.start, self.prev_end());
        self.placeholder_expr(span)
    }

    fn parse_import_expression(&mut self) -> Expr {
        let keyword = self.bump();
        let start = keyword.span.start;
        self.expect(TokenKind::LeftParen, "`(` after `import`");
        let source = self.parse_string_literal_raw();
        self.expect(TokenKind::RightParen, "`)` to close import expression");
        let span = Span::new(self.source, start, self.prev_end());
        self.expr(ExprKind::Import(source), span)
    }

    fn parse_function_expression(&mut self) -> Expr {
        let start = self.current().span.start;
        let is_async = self.eat_keyword(Keyword::Async);
        let function_token = self.bump();
        if self.eat(TokenKind::Star) {
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = if self.eat(TokenKind::Colon) {
                Some(Box::new(self.parse_type()))
            } else {
                None
            };
            let body = if self.at(TokenKind::LeftBrace) {
                self.parse_block_statement()
            } else {
                self.error(
                    self.current().span,
                    "generator function expression requires a `{ ... }` body",
                );
                let end = self.prev_end();
                BlockStmt {
                    statements: Vec::new(),
                    span: Span::new(self.source, end, end),
                }
            };
            let end = self.prev_end();
            let span = Span::new(self.source, start, end);
            return self.expr(
                ExprKind::GeneratorFunction(GeneratorFnExpr {
                    is_async,
                    type_params,
                    params,
                    return_type,
                    body,
                    span,
                }),
                span,
            );
        }
        self.error(
            function_token.span,
            "anonymous `function` expressions were removed; use `function*` or a function declaration",
        );
        if self.at_identifier() {
            self.bump();
        }
        if self.at(TokenKind::LeftParen) {
            self.parse_parameter_list();
        }
        if self.eat(TokenKind::Colon) {
            let _ = self.parse_type();
        }
        if self.at(TokenKind::LeftBrace) {
            self.skip_balanced_braces();
        }
        let span = Span::new(self.source, start, self.prev_end().max(start));
        self.placeholder_expr(span)
    }
}
