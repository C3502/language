//! Member access, calls, trailing closures, and postfix operators.
//!
//! Member-only suffixes (used for the callee of `new`) and full postfix
//! suffixes share one parameterized loop; the only difference is whether call,
//! template, tagged-trailing-closure, and update suffixes are accepted.

use tsp_diagnostics::Span;

use crate::ast::{Argument, BlockStmt, Expr, ExprKind, TypeNode, UpdateOp};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

use super::is_valid_assignment_target;

impl Parser<'_> {
    fn parse_member_expression(&mut self) -> Expr {
        let primary = self.parse_primary_expression();
        self.parse_suffixes(primary, false)
    }

    /// Parses member/index suffixes after `expr`, and — when `allow_calls` is
    /// set — call, template, trailing-closure, and postfix-update suffixes.
    pub(super) fn parse_suffixes(&mut self, mut expr: Expr, allow_calls: bool) -> Expr {
        loop {
            match self.current_kind() {
                TokenKind::Dot => {
                    self.bump();
                    let property = self.expect_member_name("after `.`");
                    let span = Span::new(self.source, expr.span.start, property.span.end);
                    expr = self.expr(
                        ExprKind::Member {
                            object: Box::new(expr),
                            property,
                            optional: false,
                        },
                        span,
                    );
                }
                TokenKind::QuestionDotBracket => {
                    self.bump();
                    let index = self.parse_expression();
                    self.expect(
                        TokenKind::RightBracket,
                        "`]` to close optional index access",
                    );
                    let span = Span::new(self.source, expr.span.start, self.prev_end());
                    expr = self.expr(
                        ExprKind::Index {
                            object: Box::new(expr),
                            index: Box::new(index),
                            optional: true,
                        },
                        span,
                    );
                }
                TokenKind::LeftBracket => {
                    self.bump();
                    let index = self.parse_expression();
                    self.expect(TokenKind::RightBracket, "`]` to close index access");
                    let span = Span::new(self.source, expr.span.start, self.prev_end());
                    expr = self.expr(
                        ExprKind::Index {
                            object: Box::new(expr),
                            index: Box::new(index),
                            optional: false,
                        },
                        span,
                    );
                }
                TokenKind::QuestionDot => {
                    if allow_calls
                        && matches!(self.peek_kind(1), TokenKind::LeftParen | TokenKind::Less)
                    {
                        self.bump();
                        let (type_args, effect_args) = self.parse_call_type_arguments();
                        let args = self.parse_arguments();
                        let trailing_closure = self.parse_optional_trailing_closure();
                        let span = Span::new(self.source, expr.span.start, self.prev_end());
                        expr = self.expr(
                            ExprKind::Call {
                                callee: Box::new(expr),
                                is_new: false,
                                is_optional: true,
                                type_args,
                                effect_args,
                                args,
                                trailing_closure,
                            },
                            span,
                        );
                        continue;
                    }
                    // In member-only mode a `?.(` is left for the caller; the
                    // `new` callee grammar has no call suffix.
                    if !allow_calls && self.peek_kind(1) == TokenKind::LeftParen {
                        break;
                    }
                    let operator = self.bump();
                    if let Some(property) = self.parse_member_name() {
                        let span = Span::new(self.source, expr.span.start, property.span.end);
                        expr = self.expr(
                            ExprKind::Member {
                                object: Box::new(expr),
                                property,
                                optional: true,
                            },
                            span,
                        );
                    } else {
                        if allow_calls {
                            self.error(
                                self.current().span,
                                "expected an identifier, type arguments, or `(` after `?.`",
                            );
                            // Retain the receiver in a member expression, just
                            // as for a bare `.`. Recovery does not consume the
                            // next token or pretend it is a property name.
                            let property = crate::ast::Ident {
                                name: String::new(),
                                span: Span::new(self.source, operator.span.end, operator.span.end),
                            };
                            let span = Span::new(self.source, expr.span.start, operator.span.end);
                            expr = self.expr(
                                ExprKind::Member {
                                    object: Box::new(expr),
                                    property,
                                    optional: true,
                                },
                                span,
                            );
                        }
                        break;
                    }
                }
                TokenKind::LeftParen if allow_calls => {
                    let args = self.parse_arguments();
                    let trailing_closure = self.parse_optional_trailing_closure();
                    let span = Span::new(self.source, expr.span.start, self.prev_end());
                    expr = self.expr(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            is_new: false,
                            is_optional: false,
                            type_args: Vec::new(),
                            effect_args: Vec::new(),
                            args,
                            trailing_closure,
                        },
                        span,
                    );
                }
                TokenKind::TemplateNoSub | TokenKind::TemplateHead if allow_calls => {
                    expr = self.parse_template_expression(Some(Box::new(expr)), Vec::new(), None);
                }
                TokenKind::Less if allow_calls => {
                    let checkpoint = self.checkpoint();
                    let diagnostics_len = self.diagnostics.len();
                    let (type_args, effect_args) = self.parse_type_arguments_with_effects();
                    if self.diagnostics.len() != diagnostics_len {
                        self.restore(checkpoint);
                        break;
                    }
                    if self.at(TokenKind::LeftParen) {
                        let args = self.parse_arguments();
                        let trailing_closure = self.parse_optional_trailing_closure();
                        let span = Span::new(self.source, expr.span.start, self.prev_end());
                        expr = self.expr(
                            ExprKind::Call {
                                callee: Box::new(expr),
                                is_new: false,
                                is_optional: false,
                                type_args,
                                effect_args,
                                args,
                                trailing_closure,
                            },
                            span,
                        );
                    } else if matches!(
                        self.current_kind(),
                        TokenKind::TemplateNoSub | TokenKind::TemplateHead
                    ) {
                        expr =
                            self.parse_template_expression(Some(Box::new(expr)), type_args, None);
                    } else if self.at(TokenKind::LeftBrace) && self.has_no_line_terminator() {
                        let block = self.parse_block_statement();
                        let span = Span::new(self.source, expr.span.start, block.span.end);
                        expr = self.expr(
                            ExprKind::Call {
                                callee: Box::new(expr),
                                is_new: false,
                                is_optional: false,
                                type_args,
                                effect_args,
                                args: Vec::new(),
                                trailing_closure: Some(block),
                            },
                            span,
                        );
                    } else {
                        self.restore(checkpoint);
                        break;
                    }
                }
                TokenKind::LeftBrace if allow_calls && self.has_no_line_terminator() => {
                    let block = self.parse_block_statement();
                    let span = Span::new(self.source, expr.span.start, block.span.end);
                    expr = self.expr(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            is_new: false,
                            is_optional: false,
                            type_args: Vec::new(),
                            effect_args: Vec::new(),
                            args: Vec::new(),
                            trailing_closure: Some(block),
                        },
                        span,
                    );
                }
                TokenKind::PlusPlus | TokenKind::MinusMinus
                    if allow_calls && self.has_no_line_terminator() =>
                {
                    let token = self.bump();
                    if !is_valid_assignment_target(&expr) {
                        self.error(
                            expr.span,
                            "invalid update operand; expected an identifier, member access, or index access",
                        );
                    }
                    let op = if token.kind == TokenKind::PlusPlus {
                        UpdateOp::Increment
                    } else {
                        UpdateOp::Decrement
                    };
                    let span = Span::new(self.source, expr.span.start, token.span.end);
                    return self.expr(
                        ExprKind::Update {
                            op,
                            prefix: false,
                            operand: Box::new(expr),
                        },
                        span,
                    );
                }
                TokenKind::Bang if allow_calls => {
                    let token = self.bump();
                    self.error(token.span, "postfix `!` was removed from TSP");
                }
                _ => break,
            }
        }
        expr
    }

    pub(super) fn parse_new_expression(&mut self) -> Expr {
        let Some(_guard) = self.enter_nesting() else {
            return self.placeholder_expr(self.current().span);
        };
        let keyword = self.bump();
        let start = keyword.span.start;
        let callee = if self.at_keyword(Keyword::New) {
            self.parse_new_expression()
        } else {
            self.parse_member_expression()
        };
        let mut type_args = Vec::new();
        let mut effect_args = Vec::new();
        if self.at(TokenKind::Less) {
            let checkpoint = self.checkpoint();
            let diagnostics_len = self.diagnostics.len();
            let (args, effects) = self.parse_type_arguments_with_effects();
            if self.diagnostics.len() == diagnostics_len {
                type_args = args;
                effect_args = effects;
            } else {
                self.restore(checkpoint);
            }
        }
        let mut args = Vec::new();
        let mut trailing_closure = None;
        if self.at(TokenKind::LeftParen) {
            args = self.parse_arguments();
            trailing_closure = self.parse_optional_trailing_closure();
        } else if self.at(TokenKind::LeftBrace) && self.has_no_line_terminator() {
            trailing_closure = Some(self.parse_block_statement());
        }
        let end = trailing_closure
            .as_ref()
            .map_or_else(|| self.prev_end(), |block| block.span.end);
        let span = Span::new(self.source, start, end.max(start));
        self.expr(
            ExprKind::Call {
                callee: Box::new(callee),
                is_new: true,
                is_optional: false,
                type_args,
                effect_args,
                args,
                trailing_closure,
            },
            span,
        )
    }

    /// Optional `TypeArguments` before an argument list following `?.`.
    fn parse_call_type_arguments(&mut self) -> (Vec<TypeNode>, Vec<TypeNode>) {
        if !self.at(TokenKind::Less) {
            return (Vec::new(), Vec::new());
        }
        let checkpoint = self.checkpoint();
        let diagnostics_len = self.diagnostics.len();
        let args = self.parse_type_arguments_with_effects();
        if self.diagnostics.len() == diagnostics_len && self.at(TokenKind::LeftParen) {
            args
        } else {
            self.restore(checkpoint);
            (Vec::new(), Vec::new())
        }
    }

    /// Parses `( Argument ( "," Argument )* )?`, rejecting trailing commas.
    pub(in crate::parser) fn parse_arguments(&mut self) -> Vec<Argument> {
        if !self.expect(TokenKind::LeftParen, "`(` to start argument list") {
            return Vec::new();
        }
        self.parse_delimited_list(TokenKind::RightParen, "`)`", |parser| {
            let start = parser.current().span.start;
            let is_spread = parser.eat(TokenKind::Ellipsis);
            let expr = parser.parse_assignment_expression();
            let end = parser.prev_end().max(expr.span.end);
            Argument {
                is_spread,
                expr,
                span: Span::new(parser.source, start, end),
            }
        })
    }

    fn parse_optional_trailing_closure(&mut self) -> Option<BlockStmt> {
        if self.at(TokenKind::LeftBrace) && self.has_no_line_terminator() {
            Some(self.parse_block_statement())
        } else {
            None
        }
    }
}
