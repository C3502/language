//! Expressions and Pratt precedence (grammar.ebnf 4.6).
//!
//! Precedence is encoded in one explicit binding-power table that mirrors the
//! grammar layers from assignment (right-associative) through conditional,
//! nullish, logical, bitwise, equality, relational/`instanceof`/`as`, shift,
//! additive, multiplicative, and exponentiation (right-associative). The
//! submodules hold primary expressions, closures, postfix suffixes and
//! templates/match/quote; this module owns the Pratt driver itself.

mod closures;
mod postfix;
mod primary;
mod templates;

use tsp_diagnostics::Span;

use crate::ast::{AssignOp, BinaryOp, Expr, ExprKind, UnaryOp, UpdateOp, YieldValue};
use crate::parser::Parser;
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
            let valid_target = if op == AssignOp::Assign {
                is_valid_destructuring_assignment_target(&left)
            } else {
                is_valid_assignment_target(&left)
            };
            if !valid_target {
                self.error(
                    left.span,
                    "invalid assignment target; expected an identifier, member access, or index access",
                );
            }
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
            let right = if right_bp == left_bp {
                let Some(_guard) = self.enter_nesting() else {
                    return self.placeholder_expr(self.current().span);
                };
                self.parse_binary_expression(right_bp)
            } else {
                self.parse_binary_expression(right_bp)
            };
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
                if !is_valid_assignment_target(&operand) {
                    self.error(
                        operand.span,
                        "invalid update operand; expected an identifier, member access, or index access",
                    );
                }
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
                self.parse_suffixes(expr, true)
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
                self.parse_suffixes(primary, true)
            }
        }
    }
}

pub(super) fn is_valid_assignment_target(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => is_valid_assignment_target(inner),
        ExprKind::Ident(_)
        | ExprKind::Member {
            optional: false, ..
        }
        | ExprKind::Index {
            optional: false, ..
        } => true,
        _ => false,
    }
}

fn is_valid_destructuring_assignment_target(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => is_valid_destructuring_assignment_target(inner),
        ExprKind::Array(elements) => elements
            .iter()
            .flatten()
            .all(|element| is_valid_destructuring_assignment_target(&element.expr)),
        _ => is_valid_assignment_target(expr),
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
                        | Keyword::Try
                        | Keyword::Typeof
                        | Keyword::Void
                )
    )
}

fn starts_deleted_operand(kind: TokenKind) -> bool {
    starts_expression(kind) && !matches!(kind, TokenKind::LeftParen | TokenKind::LeftBracket)
}
