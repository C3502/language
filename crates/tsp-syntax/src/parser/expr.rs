//! Expressions and Pratt precedence (grammar.ebnf 4.6).
//!
//! Precedence is encoded in one explicit binding-power table that mirrors the
//! grammar layers from assignment (right-associative) through conditional,
//! nullish, logical, bitwise, equality, relational/`instanceof`/`as`, shift,
//! additive, multiplicative, and exponentiation (right-associative). Postfix
//! suffixes, trailing closures, tagged templates, and the deleted-syntax
//! rejections all live here as well.

use tsp_diagnostics::Span;

use super::{Checkpoint, Parser};
use crate::ast::{
    Argument, ArrayElement, ArrowBody, ArrowFnExpr, ArrowFnParams, AssignOp, BinaryOp, BlockStmt,
    Expr, ExprKind, GeneratorFnExpr, Interpolation, Literal, LiteralKind, MatchArm, MatchArmBody,
    MatchExpr, QuoteExpr, QuotePart, TemplateExpr, TemplatePart, TypeNode, UnaryOp, UpdateOp,
    YieldValue,
};
use crate::token::{Keyword, TokenKind};

const BP_CONDITIONAL: u8 = 2;
const BP_NULLISH: u8 = 3;
const BP_LOGICAL_OR: u8 = 4;
const BP_LOGICAL_AND: u8 = 5;
const BP_BIT_OR: u8 = 6;
const BP_BIT_XOR: u8 = 7;
const BP_BIT_AND: u8 = 8;
const BP_EQUALITY: u8 = 9;
const BP_RELATIONAL: u8 = 10;
const BP_SHIFT: u8 = 11;
const BP_ADDITIVE: u8 = 12;
const BP_MULTIPLICATIVE: u8 = 13;
const BP_EXPONENT: u8 = 14;

/// Binding powers for infix binary operators: `(left, right)`.
fn binding_power(op: BinaryOp) -> (u8, u8) {
    match op {
        BinaryOp::NullishCoalescing => (BP_NULLISH, BP_NULLISH + 1),
        BinaryOp::LogicalOr => (BP_LOGICAL_OR, BP_LOGICAL_OR + 1),
        BinaryOp::LogicalAnd => (BP_LOGICAL_AND, BP_LOGICAL_AND + 1),
        BinaryOp::BitwiseOr => (BP_BIT_OR, BP_BIT_OR + 1),
        BinaryOp::BitwiseXor => (BP_BIT_XOR, BP_BIT_XOR + 1),
        BinaryOp::BitwiseAnd => (BP_BIT_AND, BP_BIT_AND + 1),
        BinaryOp::Equal | BinaryOp::NotEqual | BinaryOp::StrictEqual | BinaryOp::StrictNotEqual => {
            (BP_EQUALITY, BP_EQUALITY + 1)
        }
        BinaryOp::LessThan
        | BinaryOp::LessThanOrEqual
        | BinaryOp::GreaterThan
        | BinaryOp::GreaterThanOrEqual => (BP_RELATIONAL, BP_RELATIONAL + 1),
        BinaryOp::ShiftLeft | BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned => {
            (BP_SHIFT, BP_SHIFT + 1)
        }
        BinaryOp::Add | BinaryOp::Subtract => (BP_ADDITIVE, BP_ADDITIVE + 1),
        BinaryOp::Multiply | BinaryOp::Divide | BinaryOp::Remainder => {
            (BP_MULTIPLICATIVE, BP_MULTIPLICATIVE + 1)
        }
        BinaryOp::Exponent => (BP_EXPONENT, BP_EXPONENT),
    }
}

impl Parser<'_> {
    pub(super) fn parse_expression(&mut self) -> Expr {
        self.parse_assignment_expression()
    }

    pub(super) fn parse_assignment_expression(&mut self) -> Expr {
        let Some(_guard) = self.enter_nesting() else {
            return self.placeholder_expr(self.current().span);
        };
        if self.at_keyword(Keyword::Yield) {
            return self.parse_yield_expression();
        }
        if let Some(arrow) = self.try_parse_arrow_function() {
            return arrow;
        }
        let left = self.parse_binary_expression(1);
        if let Some(op) = self.current_assignment_operator() {
            self.bump();
            let right = self.parse_assignment_expression();
            let span = Span::new(
                self.source,
                left.span.start,
                right.span.end.max(left.span.end),
            );
            return self.expr(
                ExprKind::Assign {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        left
    }

    fn parse_yield_expression(&mut self) -> Expr {
        let keyword = self.bump();
        let start = keyword.span.start;
        let mut delegate = false;
        let value = if self.at_asi_operand_end() {
            None
        } else if self.eat(TokenKind::Star) {
            delegate = true;
            Some(YieldValue::Expr(Box::new(
                self.parse_assignment_expression(),
            )))
        } else {
            Some(YieldValue::Expr(Box::new(
                self.parse_assignment_expression(),
            )))
        };
        let end = self.prev_end().max(keyword.span.end);
        let span = Span::new(self.source, start, end);
        self.expr(ExprKind::Yield { delegate, value }, span)
    }

    fn current_assignment_operator(&self) -> Option<AssignOp> {
        Some(match self.current_kind() {
            TokenKind::Assign => AssignOp::Assign,
            TokenKind::PlusAssign => AssignOp::AddAssign,
            TokenKind::MinusAssign => AssignOp::SubtractAssign,
            TokenKind::StarAssign => AssignOp::MultiplyAssign,
            TokenKind::SlashAssign => AssignOp::DivideAssign,
            TokenKind::PercentAssign => AssignOp::RemainderAssign,
            TokenKind::StarStarAssign => AssignOp::ExponentAssign,
            TokenKind::LessLessAssign => AssignOp::ShiftLeftAssign,
            TokenKind::GreaterGreaterAssign => AssignOp::ShiftRightAssign,
            TokenKind::GreaterGreaterGreaterAssign => AssignOp::ShiftRightUnsignedAssign,
            TokenKind::AmpAssign => AssignOp::BitwiseAndAssign,
            TokenKind::PipeAssign => AssignOp::BitwiseOrAssign,
            TokenKind::CaretAssign => AssignOp::BitwiseXorAssign,
            TokenKind::AmpAmpAssign => AssignOp::LogicalAndAssign,
            TokenKind::PipePipeAssign => AssignOp::LogicalOrAssign,
            TokenKind::QuestionQuestionAssign => AssignOp::NullishAssign,
            _ => return None,
        })
    }

    fn current_binary_operator(&self) -> Option<BinaryOp> {
        Some(match self.current_kind() {
            TokenKind::Equal => BinaryOp::Equal,
            TokenKind::NotEqual => BinaryOp::NotEqual,
            TokenKind::StrictEqual => BinaryOp::StrictEqual,
            TokenKind::StrictNotEqual => BinaryOp::StrictNotEqual,
            TokenKind::Less => BinaryOp::LessThan,
            TokenKind::LessEqual => BinaryOp::LessThanOrEqual,
            TokenKind::Greater => BinaryOp::GreaterThan,
            TokenKind::GreaterEqual => BinaryOp::GreaterThanOrEqual,
            TokenKind::LessLess => BinaryOp::ShiftLeft,
            TokenKind::GreaterGreater => BinaryOp::ShiftRight,
            TokenKind::GreaterGreaterGreater => BinaryOp::ShiftRightUnsigned,
            TokenKind::Plus => BinaryOp::Add,
            TokenKind::Minus => BinaryOp::Subtract,
            TokenKind::Star => BinaryOp::Multiply,
            TokenKind::Slash => BinaryOp::Divide,
            TokenKind::Percent => BinaryOp::Remainder,
            TokenKind::StarStar => BinaryOp::Exponent,
            TokenKind::Amp => BinaryOp::BitwiseAnd,
            TokenKind::Pipe => BinaryOp::BitwiseOr,
            TokenKind::Caret => BinaryOp::BitwiseXor,
            TokenKind::AmpAmp => BinaryOp::LogicalAnd,
            TokenKind::PipePipe => BinaryOp::LogicalOr,
            TokenKind::QuestionQuestion => BinaryOp::NullishCoalescing,
            _ => return None,
        })
    }

    fn parse_binary_expression(&mut self, min_bp: u8) -> Expr {
        let mut left = self.parse_unary_expression();
        loop {
            if min_bp <= BP_CONDITIONAL && self.at(TokenKind::Question) {
                self.bump();
                let then_branch = self.parse_assignment_expression();
                self.expect(TokenKind::Colon, "`:` in conditional expression");
                let else_branch = self.parse_assignment_expression();
                let span = Span::new(
                    self.source,
                    left.span.start,
                    else_branch.span.end.max(left.span.end),
                );
                left = self.expr(
                    ExprKind::Conditional {
                        condition: Box::new(left),
                        then_branch: Box::new(then_branch),
                        else_branch: Box::new(else_branch),
                    },
                    span,
                );
                break;
            }
            if min_bp <= BP_RELATIONAL && self.at_keyword(Keyword::Instanceof) {
                self.bump();
                let ty = self.parse_type();
                let span = Span::new(self.source, left.span.start, ty.span.end);
                left = self.expr(
                    ExprKind::InstanceOf {
                        expr: Box::new(left),
                        ty,
                    },
                    span,
                );
                // `instanceof` / `as` take a type, not a shift expression, so a
                // following operator binds tighter than the grammar allows
                // after this node; leave it for the enclosing context to reject.
                if self
                    .current_binary_operator()
                    .is_some_and(|op| binding_power(op).0 > BP_RELATIONAL)
                {
                    break;
                }
                continue;
            }
            if min_bp <= BP_RELATIONAL && self.at_keyword(Keyword::As) {
                self.bump();
                let ty = self.parse_type();
                let span = Span::new(self.source, left.span.start, ty.span.end);
                left = self.expr(
                    ExprKind::As {
                        expr: Box::new(left),
                        ty,
                    },
                    span,
                );
                if self
                    .current_binary_operator()
                    .is_some_and(|op| binding_power(op).0 > BP_RELATIONAL)
                {
                    break;
                }
                continue;
            }
            let Some(op) = self.current_binary_operator() else {
                break;
            };
            let (left_bp, right_bp) = binding_power(op);
            if left_bp < min_bp {
                break;
            }
            self.bump();
            let right = self.parse_binary_expression(right_bp);
            let span = Span::new(
                self.source,
                left.span.start,
                right.span.end.max(left.span.end),
            );
            left = self.expr(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            );
        }
        left
    }

    fn parse_unary_expression(&mut self) -> Expr {
        let Some(_guard) = self.enter_nesting() else {
            return self.placeholder_expr(self.current().span);
        };
        match self.current_kind() {
            TokenKind::Plus | TokenKind::Minus | TokenKind::Bang | TokenKind::Tilde => {
                let token = self.bump();
                let op = match token.kind {
                    TokenKind::Plus => UnaryOp::Plus,
                    TokenKind::Minus => UnaryOp::Minus,
                    TokenKind::Bang => UnaryOp::Not,
                    _ => UnaryOp::BitwiseNot,
                };
                let operand = self.parse_unary_expression();
                let span = Span::new(self.source, token.span.start, operand.span.end);
                self.expr(
                    ExprKind::Unary {
                        op,
                        operand: Box::new(operand),
                    },
                    span,
                )
            }
            TokenKind::PlusPlus | TokenKind::MinusMinus => {
                let token = self.bump();
                let op = if token.kind == TokenKind::PlusPlus {
                    UpdateOp::Increment
                } else {
                    UpdateOp::Decrement
                };
                let operand = self.parse_unary_expression();
                let span = Span::new(self.source, token.span.start, operand.span.end);
                self.expr(
                    ExprKind::Update {
                        op,
                        prefix: true,
                        operand: Box::new(operand),
                    },
                    span,
                )
            }
            TokenKind::Keyword(Keyword::Await) => {
                let keyword = self.bump();
                let operand = self.parse_unary_expression();
                let span = Span::new(self.source, keyword.span.start, operand.span.end);
                self.expr(ExprKind::Await(Box::new(operand)), span)
            }
            TokenKind::Keyword(Keyword::New) => {
                let expr = self.parse_new_expression();
                self.parse_postfix_suffixes(expr)
            }
            TokenKind::Keyword(Keyword::Yield) => {
                let keyword = self.bump();
                self.error(
                    keyword.span,
                    "`yield` is only allowed at the start of an assignment expression",
                );
                if starts_expression(self.current_kind()) {
                    let _ = self.parse_unary_expression();
                }
                let span = Span::new(self.source, keyword.span.start, self.prev_end());
                self.placeholder_expr(span)
            }
            TokenKind::Keyword(Keyword::In) => {
                let keyword = self.bump();
                self.error(
                    keyword.span,
                    "the `in` operator is only valid in a `for...in` statement",
                );
                let span = Span::new(self.source, keyword.span.start, self.prev_end());
                self.placeholder_expr(span)
            }
            _ => {
                let primary = self.parse_primary_expression();
                self.parse_postfix_suffixes(primary)
            }
        }
    }

    // ------------------------------------------------------------------
    // Primary expressions
    // ------------------------------------------------------------------

    fn parse_primary_expression(&mut self) -> Expr {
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
            let ident = self
                .parse_identifier()
                .expect("checked identifier in primary expression");
            let span = ident.span;
            return self.expr(ExprKind::Ident(ident), span);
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
    pub(super) fn parse_literal_token(&mut self) -> Option<Literal> {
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

    // ------------------------------------------------------------------
    // Arrow functions and yield
    // ------------------------------------------------------------------

    fn try_parse_arrow_function(&mut self) -> Option<Expr> {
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
                let ident = self
                    .parse_identifier()
                    .expect("checked identifier before arrow");
                self.bump();
                let body = self.parse_arrow_body();
                let end = arrow_body_end(&body);
                let span = Span::new(self.source, start, end.max(start));
                let arrow = ArrowFnExpr {
                    is_async,
                    params: ArrowFnParams::Ident(ident),
                    return_type: None,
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
            let params = self.parse_parameter_list();
            let return_type = if self.at(TokenKind::Colon) {
                self.bump();
                Some(Box::new(self.parse_type()))
            } else {
                None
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

    // ------------------------------------------------------------------
    // Member / call / postfix suffixes
    // ------------------------------------------------------------------

    fn parse_member_expression(&mut self) -> Expr {
        let primary = self.parse_primary_expression();
        self.parse_member_suffixes(primary)
    }

    fn parse_member_suffixes(&mut self, mut expr: Expr) -> Expr {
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
                TokenKind::QuestionDot if self.peek_kind(1) != TokenKind::LeftParen => {
                    self.bump();
                    if !self.at_member_name() {
                        break;
                    }
                    let property = self
                        .parse_member_name()
                        .expect("checked member name after `?.`");
                    let span = Span::new(self.source, expr.span.start, property.span.end);
                    expr = self.expr(
                        ExprKind::Member {
                            object: Box::new(expr),
                            property,
                            optional: true,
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
                _ => break,
            }
        }
        expr
    }

    fn parse_postfix_suffixes(&mut self, mut expr: Expr) -> Expr {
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
                TokenKind::QuestionDot
                    if matches!(self.peek_kind(1), TokenKind::LeftParen | TokenKind::Less) =>
                {
                    self.bump();
                    let type_args = self.parse_call_type_arguments();
                    let args = self.parse_arguments();
                    let trailing_closure = self.parse_optional_trailing_closure();
                    let span = Span::new(self.source, expr.span.start, self.prev_end());
                    expr = self.expr(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            is_new: false,
                            is_optional: true,
                            type_args,
                            args,
                            trailing_closure,
                        },
                        span,
                    );
                }
                TokenKind::QuestionDot => {
                    self.bump();
                    if self.at_member_name() {
                        let property = self
                            .parse_member_name()
                            .expect("checked member name after `?.`");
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
                        self.error(
                            self.current().span,
                            "expected an identifier, type arguments, or `(` after `?.`",
                        );
                        break;
                    }
                }
                TokenKind::LeftParen => {
                    let args = self.parse_arguments();
                    let trailing_closure = self.parse_optional_trailing_closure();
                    let span = Span::new(self.source, expr.span.start, self.prev_end());
                    expr = self.expr(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            is_new: false,
                            is_optional: false,
                            type_args: Vec::new(),
                            args,
                            trailing_closure,
                        },
                        span,
                    );
                }
                TokenKind::TemplateNoSub | TokenKind::TemplateHead => {
                    expr = self.parse_template_expression(Some(Box::new(expr)), Vec::new(), None);
                }
                TokenKind::Less => {
                    let checkpoint = self.checkpoint();
                    let diagnostics_len = self.diagnostics.len();
                    let type_args = self.parse_type_arguments();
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
                TokenKind::LeftBrace if self.has_no_line_terminator() => {
                    let block = self.parse_block_statement();
                    let span = Span::new(self.source, expr.span.start, block.span.end);
                    expr = self.expr(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            is_new: false,
                            is_optional: false,
                            type_args: Vec::new(),
                            args: Vec::new(),
                            trailing_closure: Some(block),
                        },
                        span,
                    );
                }
                TokenKind::PlusPlus | TokenKind::MinusMinus if self.has_no_line_terminator() => {
                    let token = self.bump();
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
                TokenKind::Bang => {
                    let token = self.bump();
                    self.error(token.span, "postfix `!` was removed from TSP");
                }
                _ => break,
            }
        }
        expr
    }

    fn parse_new_expression(&mut self) -> Expr {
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
        if self.at(TokenKind::Less) {
            let checkpoint = self.checkpoint();
            let diagnostics_len = self.diagnostics.len();
            let args = self.parse_type_arguments();
            if self.diagnostics.len() == diagnostics_len {
                type_args = args;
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
                args,
                trailing_closure,
            },
            span,
        )
    }

    /// Optional `TypeArguments` before an argument list following `?.`.
    fn parse_call_type_arguments(&mut self) -> Vec<TypeNode> {
        if !self.at(TokenKind::Less) {
            return Vec::new();
        }
        let checkpoint = self.checkpoint();
        let diagnostics_len = self.diagnostics.len();
        let args = self.parse_type_arguments();
        if self.diagnostics.len() == diagnostics_len && self.at(TokenKind::LeftParen) {
            args
        } else {
            self.restore(checkpoint);
            Vec::new()
        }
    }

    /// Parses `( Argument ( "," Argument )* )?`, rejecting trailing commas.
    pub(super) fn parse_arguments(&mut self) -> Vec<Argument> {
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

    // ------------------------------------------------------------------
    // Templates, match, and quote
    // ------------------------------------------------------------------

    /// Parses a template literal in the current token stream. Returns the
    /// parts and the end offset of the closing template token.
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

    fn parse_template_expression(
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

    fn parse_match_expression(&mut self) -> Expr {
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

    fn parse_quote_expression(&mut self) -> Expr {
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

fn arrow_body_end(body: &ArrowBody) -> u32 {
    match body {
        ArrowBody::Block(block) => block.span.end,
        ArrowBody::Expr(expr) => expr.span.end,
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

fn starts_expression(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Ident
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::LeftBrace
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
            | TokenKind::Slash
            | TokenKind::SlashAssign
            | TokenKind::IntLiteral
            | TokenKind::FloatLiteral
            | TokenKind::StringLiteral
            | TokenKind::TemplateNoSub
            | TokenKind::TemplateHead
    ) || matches!(
        kind,
        TokenKind::Keyword(keyword)
            if !keyword.is_reserved()
                || matches!(
                    keyword,
                    Keyword::True
                        | Keyword::False
                        | Keyword::Null
                        | Keyword::Undefined
                        | Keyword::This
                        | Keyword::Super
                        | Keyword::New
                        | Keyword::Await
                        | Keyword::Function
                        | Keyword::Class
                        | Keyword::Import
                        | Keyword::Typeof
                        | Keyword::Void
                )
    )
}

fn starts_deleted_operand(kind: TokenKind) -> bool {
    starts_expression(kind) && !matches!(kind, TokenKind::LeftParen | TokenKind::LeftBracket)
}
