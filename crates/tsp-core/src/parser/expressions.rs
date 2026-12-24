//! Parser implementation: expression, arrow-function, literal and match parsing.

use super::*;

impl Parser {
    pub(super) fn parse_expression(&mut self) -> ParseResult<Expression> {
        self.parse_assignment_expression()
    }

    pub(super) fn parse_assignment_expression(&mut self) -> ParseResult<Expression> {
        if self.check_keyword(Keyword::Yield) {
            return self.parse_yield_expression();
        }

        let target = self.parse_conditional_expression()?;
        let Some((operator, token_count)) = self.assignment_operator() else {
            return Ok(target);
        };

        for _ in 0..token_count {
            self.bump();
        }
        let value = self.parse_assignment_expression()?;
        let span = target.span.cover(value.span);
        Ok(Expression {
            span,
            kind: ExpressionKind::Assignment {
                target: Box::new(target),
                operator,
                value: Box::new(value),
            },
        })
    }

    pub(super) fn parse_yield_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::Yield, "expected `yield`")?
            .span
            .start;
        let delegate = !self.current().line_break_before && self.eat_punct(Punctuation::Star);
        let argument = if self.at_eof()
            || self.check_punct(Punctuation::Semicolon)
            || self.check_punct(Punctuation::RightBrace)
            || self.check_punct(Punctuation::RightParen)
            || self.check_punct(Punctuation::RightBracket)
            || self.current().line_break_before
        {
            None
        } else {
            Some(Box::new(self.parse_assignment_expression()?))
        };
        let end = argument
            .as_ref()
            .map(|argument| argument.span.end)
            .unwrap_or(self.previous().span.end);
        let span = Span::new(start, end);
        Ok(Expression {
            span,
            kind: ExpressionKind::Yield(YieldExpression {
                span,
                delegate,
                argument,
            }),
        })
    }

    pub(super) fn parse_conditional_expression(&mut self) -> ParseResult<Expression> {
        let condition = self.parse_binary_expression(0)?;
        if !self.eat_punct(Punctuation::Question) {
            return Ok(condition);
        }

        let when_true = self.parse_assignment_expression()?;
        self.expect_punct(
            Punctuation::Colon,
            "expected `:` in the conditional expression",
        )?;
        let when_false = self.parse_assignment_expression()?;
        let span = condition.span.cover(when_false.span);

        Ok(Expression {
            span,
            kind: ExpressionKind::Conditional {
                condition: Box::new(condition),
                when_true: Box::new(when_true),
                when_false: Box::new(when_false),
            },
        })
    }

    pub(super) fn parse_binary_expression(
        &mut self,
        minimum_precedence: u8,
    ) -> ParseResult<Expression> {
        let mut left = self.parse_unary_expression()?;

        loop {
            if let Some((operator, precedence, token_count)) = self.shift_operator() {
                if precedence < minimum_precedence {
                    break;
                }
                for _ in 0..token_count {
                    self.bump();
                }
                let right = self.parse_binary_expression(precedence + 1)?;
                let span = left.span.cover(right.span);
                left = Expression {
                    span,
                    kind: ExpressionKind::Binary {
                        left: Box::new(left),
                        operator,
                        right: Box::new(right),
                    },
                };
                continue;
            }

            if self.check_keyword(Keyword::InstanceOf) {
                let precedence = 7;
                if precedence < minimum_precedence {
                    break;
                }
                self.bump();
                let type_node = self.parse_postfix_type()?;
                let span = left.span.cover(type_node.span);
                left = Expression {
                    span,
                    kind: ExpressionKind::InstanceOf {
                        value: Box::new(left),
                        type_node,
                    },
                };
                continue;
            }

            let Some((operator, precedence, right_associative)) =
                binary_operator(&self.current().kind)
            else {
                break;
            };
            if precedence < minimum_precedence {
                break;
            }

            let operator_span = self.current().span;
            self.bump();
            let next_precedence = if right_associative {
                precedence
            } else {
                precedence + 1
            };
            let right = self.parse_binary_expression(next_precedence)?;
            if operator == BinaryOperator::Exponent
                && matches!(
                    left.kind,
                    ExpressionKind::Unary { .. } | ExpressionKind::Await(_)
                )
            {
                return Err(Diagnostic::error(
                    operator_span,
                    "a unary or await expression must be parenthesized before `**`",
                ));
            }
            if logical_nullish_conflict(&left, operator, &right) {
                return Err(Diagnostic::error(
                    operator_span,
                    "`??` cannot be mixed with `||` or `&&` without parentheses",
                ));
            }
            let span = left.span.cover(right.span);
            left = Expression {
                span,
                kind: ExpressionKind::Binary {
                    left: Box::new(left),
                    operator,
                    right: Box::new(right),
                },
            };
        }

        Ok(left)
    }

    pub(super) fn at_adjacent_pair(&self, punctuation: Punctuation) -> bool {
        let first = self.current();
        if first.kind != TokenKind::Punctuation(punctuation) {
            return false;
        }
        let next = self.peek(1);
        next.kind == first.kind && first.span.end == next.span.start
    }

    pub(super) fn shift_operator(&self) -> Option<(BinaryOperator, u8, usize)> {
        if !self.at_adjacent_pair(Punctuation::Less) {
            if !self.at_adjacent_pair(Punctuation::Greater) {
                return None;
            }
            let next = self.peek(1);
            let third = self.peek(2);
            if third.kind == TokenKind::Punctuation(Punctuation::Assign)
                && next.span.end == third.span.start
            {
                return None;
            }
            if third.kind == TokenKind::Punctuation(Punctuation::Greater)
                && next.span.end == third.span.start
            {
                let fourth = self.peek(3);
                if fourth.kind == TokenKind::Punctuation(Punctuation::Assign)
                    && third.span.end == fourth.span.start
                {
                    return None;
                }
                return Some((BinaryOperator::UnsignedShiftRight, 8, 3));
            }
            return Some((BinaryOperator::ShiftRight, 8, 2));
        }

        let next = self.peek(1);
        let third = self.peek(2);
        if third.kind == TokenKind::Punctuation(Punctuation::Assign)
            && next.span.end == third.span.start
        {
            return None;
        }
        Some((BinaryOperator::ShiftLeft, 8, 2))
    }

    pub(super) fn assignment_operator(&self) -> Option<(AssignmentOperator, usize)> {
        if self.at_adjacent_pair(Punctuation::Less) {
            let next = self.peek(1);
            let third = self.peek(2);
            if third.kind == TokenKind::Punctuation(Punctuation::Assign)
                && next.span.end == third.span.start
            {
                return Some((AssignmentOperator::ShiftLeftAssign, 3));
            }
        }
        if self.at_adjacent_pair(Punctuation::Greater) {
            let next = self.peek(1);
            let third = self.peek(2);
            if third.kind == TokenKind::Punctuation(Punctuation::Assign)
                && next.span.end == third.span.start
            {
                return Some((AssignmentOperator::ShiftRightAssign, 3));
            }
            if third.kind == TokenKind::Punctuation(Punctuation::Greater)
                && next.span.end == third.span.start
            {
                let fourth = self.peek(3);
                if fourth.kind == TokenKind::Punctuation(Punctuation::Assign)
                    && third.span.end == fourth.span.start
                {
                    return Some((AssignmentOperator::UnsignedShiftRightAssign, 4));
                }
            }
        }

        let operator = match &self.current().kind {
            TokenKind::Punctuation(Punctuation::Assign) => AssignmentOperator::Assign,
            TokenKind::Punctuation(Punctuation::PlusAssign) => AssignmentOperator::AddAssign,
            TokenKind::Punctuation(Punctuation::MinusAssign) => AssignmentOperator::SubtractAssign,
            TokenKind::Punctuation(Punctuation::StarAssign) => AssignmentOperator::MultiplyAssign,
            TokenKind::Punctuation(Punctuation::SlashAssign) => AssignmentOperator::DivideAssign,
            TokenKind::Punctuation(Punctuation::PercentAssign) => {
                AssignmentOperator::RemainderAssign
            }
            TokenKind::Punctuation(Punctuation::StarStarAssign) => {
                AssignmentOperator::ExponentAssign
            }
            TokenKind::Punctuation(Punctuation::AmpersandAmpersandAssign) => {
                AssignmentOperator::LogicalAndAssign
            }
            TokenKind::Punctuation(Punctuation::PipePipeAssign) => {
                AssignmentOperator::LogicalOrAssign
            }
            TokenKind::Punctuation(Punctuation::QuestionQuestionAssign) => {
                AssignmentOperator::NullishAssign
            }
            TokenKind::Punctuation(Punctuation::AmpersandAssign) => {
                AssignmentOperator::BitwiseAndAssign
            }
            TokenKind::Punctuation(Punctuation::PipeAssign) => AssignmentOperator::BitwiseOrAssign,
            TokenKind::Punctuation(Punctuation::CaretAssign) => {
                AssignmentOperator::BitwiseXorAssign
            }
            TokenKind::Punctuation(Punctuation::LessLessAssign) => {
                AssignmentOperator::ShiftLeftAssign
            }
            TokenKind::Punctuation(Punctuation::GreaterGreaterAssign) => {
                AssignmentOperator::ShiftRightAssign
            }
            TokenKind::Punctuation(Punctuation::GreaterGreaterGreaterAssign) => {
                AssignmentOperator::UnsignedShiftRightAssign
            }
            _ => return None,
        };
        Some((operator, 1))
    }

    pub(super) fn parse_unary_expression(&mut self) -> ParseResult<Expression> {
        let update = match self.current().kind {
            TokenKind::Punctuation(Punctuation::PlusPlus) => Some(UpdateOperator::Increment),
            TokenKind::Punctuation(Punctuation::MinusMinus) => Some(UpdateOperator::Decrement),
            _ => None,
        };
        if let Some(operator) = update {
            let start = self.bump().span.start;
            let operand = self.parse_unary_expression()?;
            let span = Span::new(start, operand.span.end);
            return Ok(Expression {
                span,
                kind: ExpressionKind::Update {
                    operator,
                    prefix: true,
                    operand: Box::new(operand),
                },
            });
        }

        let operator = match self.current().kind {
            TokenKind::Punctuation(Punctuation::Bang) => Some(UnaryOperator::Not),
            TokenKind::Punctuation(Punctuation::Minus) => Some(UnaryOperator::Negate),
            TokenKind::Punctuation(Punctuation::Plus) => Some(UnaryOperator::Positive),
            TokenKind::Punctuation(Punctuation::Tilde) => Some(UnaryOperator::BitwiseNot),
            _ => None,
        };

        if let Some(operator) = operator {
            let start = self.bump().span.start;
            let operand = self.parse_unary_expression()?;
            let span = Span::new(start, operand.span.end);
            return Ok(Expression {
                span,
                kind: ExpressionKind::Unary {
                    operator,
                    operand: Box::new(operand),
                },
            });
        }

        if self.eat_keyword(Keyword::Await) {
            let start = self.previous().span.start;
            let operand = self.parse_unary_expression()?;
            let span = Span::new(start, operand.span.end);
            return Ok(Expression {
                span,
                kind: ExpressionKind::Await(Box::new(operand)),
            });
        }

        self.parse_postfix_expression()
    }

    pub(super) fn parse_postfix_expression(&mut self) -> ParseResult<Expression> {
        let mut expression = self.parse_primary_expression()?;

        loop {
            let optional = self.eat_punct(Punctuation::QuestionDot);
            if optional {
                if self.eat_punct(Punctuation::LeftBracket) {
                    let index = self.parse_expression()?;
                    let end = self
                        .expect_punct(Punctuation::RightBracket, "expected `]` after index")?
                        .span
                        .end;
                    let span = Span::new(expression.span.start, end);
                    expression = Expression {
                        span,
                        kind: ExpressionKind::Index {
                            object: Box::new(expression),
                            index: Box::new(index),
                            optional: true,
                        },
                    };
                    continue;
                }

                if self.check_punct(Punctuation::LeftParen) {
                    let arguments = self.parse_arguments()?;
                    let trailing_closure = if self.check_punct(Punctuation::LeftBrace)
                        && !self.current().line_break_before
                        && !self.suppress_trailing_closure
                    {
                        Some(Box::new(self.parse_trailing_closure()?))
                    } else {
                        None
                    };
                    let end = trailing_closure
                        .as_ref()
                        .map(|closure| closure.span.end)
                        .unwrap_or(self.previous().span.end);
                    let span = Span::new(expression.span.start, end);
                    expression = Expression {
                        span,
                        kind: ExpressionKind::Call {
                            callee: Box::new(expression),
                            type_arguments: Vec::new(),
                            arguments,
                            trailing_closure,
                            optional: true,
                        },
                    };
                    continue;
                }

                if let Some(type_arguments) = self.try_call_type_arguments() {
                    let arguments = if self.check_punct(Punctuation::LeftParen) {
                        self.parse_arguments()?
                    } else {
                        Vec::new()
                    };
                    let trailing_closure = if self.check_punct(Punctuation::LeftBrace)
                        && !self.current().line_break_before
                        && !self.suppress_trailing_closure
                    {
                        Some(Box::new(self.parse_trailing_closure()?))
                    } else {
                        None
                    };
                    let end = trailing_closure
                        .as_ref()
                        .map(|closure| closure.span.end)
                        .unwrap_or(self.previous().span.end);
                    let span = Span::new(expression.span.start, end);
                    expression = Expression {
                        span,
                        kind: ExpressionKind::Call {
                            callee: Box::new(expression),
                            type_arguments,
                            arguments,
                            trailing_closure,
                            optional: true,
                        },
                    };
                    continue;
                }

                let property = self.expect_word_identifier()?;
                let span = expression.span.cover(property.span);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Member {
                        object: Box::new(expression),
                        property,
                        optional: true,
                    },
                };
            } else if self.eat_punct(Punctuation::Dot) {
                let property = self.expect_word_identifier()?;
                let span = expression.span.cover(property.span);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Member {
                        object: Box::new(expression),
                        property,
                        optional: false,
                    },
                };
            } else if self.eat_punct(Punctuation::LeftBracket) {
                let index = self.parse_expression()?;
                let end = self
                    .expect_punct(Punctuation::RightBracket, "expected `]` after index")?
                    .span
                    .end;
                let span = Span::new(expression.span.start, end);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Index {
                        object: Box::new(expression),
                        index: Box::new(index),
                        optional: false,
                    },
                };
            } else if let Some(type_arguments) = self.try_call_type_arguments() {
                let arguments = if self.check_punct(Punctuation::LeftParen) {
                    self.parse_arguments()?
                } else {
                    Vec::new()
                };
                let trailing_closure = if self.check_punct(Punctuation::LeftBrace)
                    && !self.current().line_break_before
                    && !self.suppress_trailing_closure
                {
                    Some(Box::new(self.parse_trailing_closure()?))
                } else {
                    None
                };
                let end = trailing_closure
                    .as_ref()
                    .map(|closure| closure.span.end)
                    .unwrap_or(self.previous().span.end);
                let span = Span::new(expression.span.start, end);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Call {
                        callee: Box::new(expression),
                        type_arguments,
                        arguments,
                        trailing_closure,
                        optional: false,
                    },
                };
            } else if self.check_punct(Punctuation::LeftParen) {
                let arguments = self.parse_arguments()?;
                let trailing_closure = if self.check_punct(Punctuation::LeftBrace)
                    && !self.current().line_break_before
                    && !self.suppress_trailing_closure
                {
                    Some(Box::new(self.parse_trailing_closure()?))
                } else {
                    None
                };
                let end = trailing_closure
                    .as_ref()
                    .map(|closure| closure.span.end)
                    .unwrap_or(self.previous().span.end);
                let span = Span::new(expression.span.start, end);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Call {
                        callee: Box::new(expression),
                        type_arguments: Vec::new(),
                        arguments,
                        trailing_closure,
                        optional: false,
                    },
                };
            } else if self.check_punct(Punctuation::LeftBrace)
                && !self.current().line_break_before
                && !self.suppress_trailing_closure
            {
                if matches!(
                    &expression.kind,
                    ExpressionKind::Call {
                        trailing_closure: Some(_),
                        ..
                    } | ExpressionKind::New {
                        trailing_closure: Some(_),
                        ..
                    }
                ) {
                    return Err(Diagnostic::error(
                        self.current().span,
                        "each call allows at most one trailing closure",
                    ));
                }
                let closure = Box::new(self.parse_trailing_closure()?);
                let span = Span::new(expression.span.start, closure.span.end);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Call {
                        callee: Box::new(expression),
                        type_arguments: Vec::new(),
                        arguments: Vec::new(),
                        trailing_closure: Some(closure),
                        optional: false,
                    },
                };
            } else if self.eat_keyword(Keyword::As) {
                let type_node = self.parse_type_node()?;
                if !self.defer_quote_validation {
                    self.apply_quote_category(&mut expression, &type_node)?;
                }
                let span = expression.span.cover(type_node.span);
                expression = Expression {
                    span,
                    kind: ExpressionKind::As {
                        expression: Box::new(expression),
                        type_node,
                    },
                };
            } else if !self.current().line_break_before && self.eat_punct(Punctuation::PlusPlus) {
                let span = expression.span.cover(self.previous().span);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Update {
                        operator: UpdateOperator::Increment,
                        prefix: false,
                        operand: Box::new(expression),
                    },
                };
            } else if !self.current().line_break_before && self.eat_punct(Punctuation::MinusMinus) {
                let span = expression.span.cover(self.previous().span);
                expression = Expression {
                    span,
                    kind: ExpressionKind::Update {
                        operator: UpdateOperator::Decrement,
                        prefix: false,
                        operand: Box::new(expression),
                    },
                };
            } else {
                break;
            }
        }

        Ok(expression)
    }

    pub(super) fn parse_trailing_closure(&mut self) -> ParseResult<ArrowFunctionExpression> {
        let body = self.parse_block_with_return_type(None)?;
        let span = body.span;
        Ok(ArrowFunctionExpression {
            span,
            parameter_list_end: None,
            type_parameters: Vec::new(),
            parameters: Vec::new(),
            return_type: None,
            body: ArrowFunctionBody::Block(body),
            is_async: false,
        })
    }

    pub(super) fn parse_primary_expression(&mut self) -> ParseResult<Expression> {
        let token = self.current().clone();

        match token.kind {
            TokenKind::Int => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::IntLiteral(token.text),
                })
            }
            TokenKind::Float => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::FloatLiteral(token.text),
                })
            }
            TokenKind::String => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::StringLiteral(StringLiteral {
                        span: token.span,
                        value: token.text,
                    }),
                })
            }
            TokenKind::Template => {
                self.bump();
                self.parse_template_literal(token)
            }
            TokenKind::Punctuation(Punctuation::At) => {
                let annotation = self.parse_annotation()?;
                let span = annotation.span;
                Ok(Expression {
                    span,
                    kind: ExpressionKind::Annotation(Box::new(annotation)),
                })
            }
            TokenKind::Identifier => {
                if self.peek(1).kind == TokenKind::Punctuation(Punctuation::Arrow)
                    && !self.peek(1).line_break_before
                {
                    let start = token.span.start;
                    self.parse_single_parameter_arrow(start, false)
                } else {
                    let identifier = self.expect_identifier()?;
                    Ok(Expression {
                        span: identifier.span,
                        kind: ExpressionKind::Identifier(identifier),
                    })
                }
            }
            TokenKind::Keyword(Keyword::Abstract)
                if self.peek(1).kind == TokenKind::Keyword(Keyword::Class) =>
            {
                self.parse_class_expression()
            }
            TokenKind::Keyword(keyword) if is_contextual_identifier_keyword(keyword) => {
                if self.peek(1).kind == TokenKind::Punctuation(Punctuation::Arrow)
                    && !self.peek(1).line_break_before
                {
                    self.parse_single_parameter_arrow(token.span.start, false)
                } else {
                    self.bump();
                    Ok(Expression {
                        span: token.span,
                        kind: ExpressionKind::Identifier(Identifier::new(token.span, token.text)),
                    })
                }
            }
            TokenKind::Keyword(Keyword::True | Keyword::False) => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::BooleanLiteral(
                        token.kind == TokenKind::Keyword(Keyword::True),
                    ),
                })
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::NullLiteral,
                })
            }
            TokenKind::Keyword(Keyword::Undefined) => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::UndefinedLiteral,
                })
            }
            TokenKind::Keyword(Keyword::This) => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::This,
                })
            }
            TokenKind::Keyword(Keyword::Super) => {
                self.bump();
                Ok(Expression {
                    span: token.span,
                    kind: ExpressionKind::Super,
                })
            }
            TokenKind::Keyword(Keyword::New) => self.parse_new_expression(),
            TokenKind::Keyword(Keyword::Import) => self.parse_import_expression(),
            TokenKind::Keyword(Keyword::Match) => self.parse_match_expression(),
            TokenKind::Keyword(Keyword::Quote) => self.parse_quote_expression(),
            TokenKind::Keyword(Keyword::Function)
                if self.peek(1).kind == TokenKind::Punctuation(Punctuation::Star) =>
            {
                self.parse_function_expression(false)
            }
            TokenKind::Punctuation(Punctuation::LeftParen) => {
                if self.looks_like_arrow_parameters() {
                    self.parse_parenthesized_arrow(token.span.start, false)
                } else {
                    self.parse_parenthesized_expression()
                }
            }
            TokenKind::Punctuation(Punctuation::Less) => {
                self.parse_generic_arrow(token.span.start, false)
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => self.parse_array_literal(),
            TokenKind::Keyword(Keyword::Class) => self.parse_class_expression(),
            TokenKind::Keyword(Keyword::Async) => {
                if self.peek(1).kind == TokenKind::Punctuation(Punctuation::Arrow)
                    && !self.peek(1).line_break_before
                {
                    self.parse_single_parameter_arrow(token.span.start, false)
                } else if self.peek(1).kind == TokenKind::Keyword(Keyword::Function)
                    && !self.peek(1).line_break_before
                    && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Star)
                {
                    self.parse_function_expression(true)
                } else if !self.peek(1).line_break_before
                    && ((self.starts_identifier_at(1)
                        && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Arrow)
                        && !self.peek(2).line_break_before)
                        || (self.peek(1).kind == TokenKind::Punctuation(Punctuation::LeftParen)
                            && self.looks_like_arrow_parameters_at(self.index + 1))
                        || self.peek(1).kind == TokenKind::Punctuation(Punctuation::Less))
                {
                    self.parse_async_arrow_expression()
                } else {
                    self.bump();
                    Ok(Expression {
                        span: token.span,
                        kind: ExpressionKind::Identifier(Identifier::new(token.span, token.text)),
                    })
                }
            }
            TokenKind::Eof => Err(Diagnostic::error(
                token.span,
                "expected an expression, found end of file",
            )),
            _ => Err(Diagnostic::error(
                token.span,
                format!("expected an expression, found `{}`", token.text),
            )),
        }
    }

    pub(super) fn parse_function_expression(&mut self, is_async: bool) -> ParseResult<Expression> {
        let start = self.current().span.start;
        if is_async {
            self.expect_keyword(Keyword::Async, "expected `async`")?;
        }
        self.expect_keyword(Keyword::Function, "expected `function`")?;
        self.expect_punct(Punctuation::Star, "expected `*` after `function`")?;
        let type_parameters = self.parse_type_parameters()?;
        let parameters = self.parse_parameter_list()?;
        let return_type = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_type_node()?)
        } else {
            None
        };
        let body = self.parse_block_with_return_type(return_type.as_ref())?;
        let span = Span::new(start, body.span.end);
        Ok(Expression {
            span,
            kind: ExpressionKind::Function(Box::new(FunctionExpression {
                span,
                type_parameters,
                parameters,
                return_type,
                body,
                is_async,
            })),
        })
    }

    pub(super) fn parse_class_expression(&mut self) -> ParseResult<Expression> {
        let start = self.current().span.start;
        let is_abstract = self.eat_keyword(Keyword::Abstract);
        self.expect_keyword(Keyword::Class, "expected `class`")?;
        let name = if self.starts_identifier() {
            Some(self.expect_identifier()?)
        } else {
            None
        };
        let type_parameters = self.parse_type_parameters()?;
        let extends = if self.eat_keyword(Keyword::Extends) {
            Some(self.parse_class_heritage()?)
        } else {
            None
        };
        let mut implements = Vec::new();
        if self.eat_keyword(Keyword::Implements) {
            loop {
                implements.push(self.parse_type_node()?);
                if !self.eat_punct(Punctuation::Comma) {
                    break;
                }
            }
        }
        let (members, end) = self.parse_class_body()?;
        let span = Span::new(start, end);

        Ok(Expression {
            span,
            kind: ExpressionKind::Class(Box::new(ClassExpression {
                span,
                name,
                is_abstract,
                type_parameters,
                extends,
                implements,
                members,
            })),
        })
    }

    pub(super) fn parse_import_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::Import, "expected `import`")?
            .span
            .start;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `import`")?;
        let argument = Box::new(self.parse_expression()?);
        let end = self
            .expect_punct(
                Punctuation::RightParen,
                "expected `)` after the import path",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Expression {
            span,
            kind: ExpressionKind::Import(Box::new(ImportExpression { span, argument })),
        })
    }

    pub(super) fn parse_match_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::Match, "expected `match`")?
            .span
            .start;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `match`")?;
        let subject = Box::new(self.parse_expression()?);
        self.expect_punct(
            Punctuation::RightParen,
            "expected `)` after the match value",
        )?;
        self.expect_punct(Punctuation::LeftBrace, "expected `{` after `match (...)`")?;
        let mut arms = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            let arm_start = self.current().span.start;
            let pattern = self.parse_pattern()?;
            let guard = if self.eat_keyword(Keyword::If) {
                self.expect_punct(Punctuation::LeftParen, "expected `(` after `if`")?;
                let guard = self.parse_expression()?;
                self.expect_punct(Punctuation::RightParen, "expected `)` after the guard")?;
                Some(guard)
            } else {
                None
            };
            self.expect_punct(Punctuation::Arrow, "expected `=>` after the match pattern")?;
            let body = if self.check_punct(Punctuation::LeftBrace) {
                MatchArmBody::Block(self.parse_block()?)
            } else {
                MatchArmBody::Expression(Box::new(self.parse_expression()?))
            };
            let arm_end = match &body {
                MatchArmBody::Expression(expression) => expression.span.end,
                MatchArmBody::Block(block) => block.span.end,
            };
            arms.push(MatchArm {
                span: Span::new(arm_start, arm_end),
                pattern,
                guard,
                body,
            });

            if self.eat_punct(Punctuation::Comma) {
                continue;
            }
            if self.check_punct(Punctuation::RightBrace) || self.current().line_break_before {
                continue;
            }
            return Err(self.error_current("expected `,` or a line break after the match arm"));
        }

        let end = self
            .expect_punct(Punctuation::RightBrace, "expected `}` after the match arms")?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Expression {
            span,
            kind: ExpressionKind::Match(Box::new(MatchExpression {
                span,
                subject,
                arms,
            })),
        })
    }

    pub(super) fn parse_template_literal(&self, token: Token) -> ParseResult<Expression> {
        let raw = token.text;
        let raw_start = token.span.start + 1;
        let mut quasis = Vec::new();
        let mut expressions = Vec::new();
        let mut segment_start = 0usize;
        let mut index = 0usize;

        while index < raw.len() {
            if raw.as_bytes()[index] == b'$'
                && index + 1 < raw.len()
                && raw.as_bytes()[index + 1] == b'{'
                && !is_escaped(&raw, index)
            {
                let quasi_end = index;
                quasis.push(TemplateQuasi {
                    span: Span::new(raw_start + segment_start, raw_start + quasi_end),
                    raw: raw[segment_start..quasi_end].to_owned(),
                });
                let expression_start = index + 2;
                let expression_end = find_template_expression_end(&raw, expression_start)
                    .ok_or_else(|| {
                        Diagnostic::error(token.span, "unterminated template interpolation")
                    })?;
                let expression_source = &raw[expression_start..expression_end];
                let expression = self
                    .parse_embedded_expression(expression_source, raw_start + expression_start)?;
                expressions.push(expression);
                index = expression_end + 1;
                segment_start = index;
                continue;
            }
            index += 1;
        }

        quasis.push(TemplateQuasi {
            span: Span::new(raw_start + segment_start, raw_start + raw.len()),
            raw: raw[segment_start..].to_owned(),
        });
        Ok(Expression {
            span: token.span,
            kind: ExpressionKind::Template(TemplateLiteral {
                span: token.span,
                quasis,
                expressions,
            }),
        })
    }

    pub(super) fn parse_embedded_expression(
        &self,
        source: &str,
        offset: usize,
    ) -> ParseResult<Expression> {
        self.embedded_parser(source, offset).parse_delimited(
            Parser::parse_expression,
            false,
            || "unexpected token in the template interpolation".into(),
        )
    }

    pub(super) fn embedded_parser(&self, source: &str, offset: usize) -> Self {
        let mut parser = Parser::new(
            lexer::tokenize_for_parser(source, offset),
            self.source.clone(),
            self.source.len(),
            self.quote_types.clone(),
            self.defer_quote_validation,
            self.kind,
        );
        parser.type_position = self.type_position;
        parser
    }

    pub(super) fn parse_async_arrow_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::Async, "expected `async`")?
            .span
            .start;

        if self.starts_identifier()
            && self.peek(1).kind == TokenKind::Punctuation(Punctuation::Arrow)
            && !self.peek(1).line_break_before
        {
            return self.parse_single_parameter_arrow(start, true);
        }
        if self.check_punct(Punctuation::LeftParen) && self.looks_like_arrow_parameters() {
            return self.parse_parenthesized_arrow(start, true);
        }
        if self.check_punct(Punctuation::Less) {
            return self.parse_generic_arrow(start, true);
        }

        Err(self.error_current(
            "expected an identifier, type parameters, or parameter list for an async arrow function",
        ))
    }

    pub(super) fn parse_single_parameter_arrow(
        &mut self,
        start: usize,
        is_async: bool,
    ) -> ParseResult<Expression> {
        let name = self.expect_identifier()?;
        let parameter_span = name.span;
        let parameter = Parameter {
            span: parameter_span,
            annotations: Vec::new(),
            pattern: BindingPattern::Identifier(name),
            type_node: None,
            default_value: None,
            is_rest: false,
            optional: false,
            modifiers: Vec::new(),
        };
        if self.current().line_break_before {
            return Err(self.error_current("expected `=>` on the same line as the parameter"));
        }
        self.expect_punct(Punctuation::Arrow, "expected `=>`")?;
        let body = self.parse_arrow_body(None)?;
        let end = arrow_body_end(&body);
        let span = Span::new(start, end);

        Ok(Expression {
            span,
            kind: ExpressionKind::Arrow(Box::new(ArrowFunctionExpression {
                span,
                parameter_list_end: Some(parameter_span.end),
                type_parameters: Vec::new(),
                parameters: vec![parameter],
                return_type: None,
                body,
                is_async,
            })),
        })
    }

    pub(super) fn parse_parenthesized_arrow(
        &mut self,
        start: usize,
        is_async: bool,
    ) -> ParseResult<Expression> {
        let parameters = self.parse_parameter_list()?;
        self.finish_arrow_expression(start, Vec::new(), parameters, is_async)
    }

    pub(super) fn parse_generic_arrow(
        &mut self,
        start: usize,
        is_async: bool,
    ) -> ParseResult<Expression> {
        let type_parameters = self.parse_type_parameters()?;
        if !self.check_punct(Punctuation::LeftParen) {
            return Err(self.error_current("expected a parameter list after arrow type parameters"));
        }
        let parameters = self.parse_parameter_list()?;
        self.finish_arrow_expression(start, type_parameters, parameters, is_async)
    }

    pub(super) fn finish_arrow_expression(
        &mut self,
        start: usize,
        type_parameters: Vec<TypeParameter>,
        parameters: Vec<Parameter>,
        is_async: bool,
    ) -> ParseResult<Expression> {
        let parameter_list_end = self.previous().span.end;
        let return_type = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_type_node()?)
        } else {
            None
        };
        self.expect_punct(Punctuation::Arrow, "expected `=>`")?;
        let body = self.parse_arrow_body(return_type.as_ref())?;
        let end = arrow_body_end(&body);
        let span = Span::new(start, end);

        Ok(Expression {
            span,
            kind: ExpressionKind::Arrow(Box::new(ArrowFunctionExpression {
                span,
                parameter_list_end: Some(parameter_list_end),
                type_parameters,
                parameters,
                return_type,
                body,
                is_async,
            })),
        })
    }

    pub(super) fn parse_arrow_body(
        &mut self,
        return_type: Option<&TypeNode>,
    ) -> ParseResult<ArrowFunctionBody> {
        if self.check_punct(Punctuation::LeftBrace) {
            let block = self.parse_block_with_return_type(return_type)?;
            Ok(ArrowFunctionBody::Block(block))
        } else {
            let mut expression = self.with_return_context(
                ReturnContext::Callable(return_type.cloned()),
                Self::parse_expression,
            )?;
            if !self.defer_quote_validation {
                if let Some(return_type) = return_type {
                    self.apply_quote_category(&mut expression, return_type)?;
                }
            }
            Ok(ArrowFunctionBody::Expression(Box::new(expression)))
        }
    }

    pub(super) fn parse_parenthesized_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_punct(Punctuation::LeftParen, "expected `(`")?
            .span
            .start;
        let expression = self.parse_expression()?;
        let end = self
            .expect_punct(Punctuation::RightParen, "expected `)` after expression")?
            .span
            .end;
        let span = Span::new(start, end);

        Ok(Expression {
            span,
            kind: ExpressionKind::Parenthesized(Box::new(expression)),
        })
    }

    pub(super) fn parse_array_literal(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_punct(Punctuation::LeftBracket, "expected `[`")?
            .span
            .start;
        let mut elements = Vec::new();

        while !self.check_punct(Punctuation::RightBracket) && !self.at_eof() {
            if self.check_punct(Punctuation::Comma) {
                elements.push(ArrayElement::Hole);
                self.bump();
                continue;
            }
            if self.check_punct(Punctuation::Ellipsis) {
                elements.push(ArrayElement::Spread(self.parse_spread_element()?));
            } else {
                elements.push(ArrayElement::Expression(self.parse_expression()?));
            }
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBracket,
                "expected `]` after array literal",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Expression {
            span,
            kind: ExpressionKind::ArrayLiteral(elements),
        })
    }

    pub(super) fn parse_arguments(&mut self) -> ParseResult<Vec<CallArgument>> {
        self.expect_punct(Punctuation::LeftParen, "expected `(` before arguments")?;
        let mut arguments = Vec::new();

        while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
            if self.check_punct(Punctuation::Ellipsis) {
                arguments.push(CallArgument::Spread(self.parse_spread_element()?));
            } else {
                arguments.push(CallArgument::Expression(self.parse_expression()?));
            }
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.expect_punct(Punctuation::RightParen, "expected `)` after arguments")?;
        Ok(arguments)
    }

    pub(super) fn parse_spread_element(&mut self) -> ParseResult<SpreadElement> {
        let start = self
            .expect_punct(Punctuation::Ellipsis, "expected `...`")?
            .span
            .start;
        let argument = self.parse_expression()?;
        let span = Span::new(start, argument.span.end);
        Ok(SpreadElement {
            span,
            argument: Box::new(argument),
        })
    }

    pub(super) fn parse_new_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::New, "expected `new`")?
            .span
            .start;
        let mut callee = self.parse_primary_expression()?;

        loop {
            if self.eat_punct(Punctuation::Dot) {
                let property = self.expect_word_identifier()?;
                let span = callee.span.cover(property.span);
                callee = Expression {
                    span,
                    kind: ExpressionKind::Member {
                        object: Box::new(callee),
                        property,
                        optional: false,
                    },
                };
            } else if self.eat_punct(Punctuation::LeftBracket) {
                let index = self.parse_expression()?;
                let end = self
                    .expect_punct(Punctuation::RightBracket, "expected `]` after index")?
                    .span
                    .end;
                let span = Span::new(callee.span.start, end);
                callee = Expression {
                    span,
                    kind: ExpressionKind::Index {
                        object: Box::new(callee),
                        index: Box::new(index),
                        optional: false,
                    },
                };
            } else {
                break;
            }
        }

        let type_arguments = self
            .try_type_arguments(Self::is_new_suffix)
            .unwrap_or_default();

        let arguments = if self.check_punct(Punctuation::LeftParen) {
            self.parse_arguments()?
        } else {
            Vec::new()
        };
        let trailing_closure = if self.check_punct(Punctuation::LeftBrace)
            && !self.current().line_break_before
            && !self.suppress_trailing_closure
        {
            Some(Box::new(self.parse_trailing_closure()?))
        } else {
            None
        };
        let end = trailing_closure
            .as_ref()
            .map(|closure| closure.span.end)
            .unwrap_or(self.previous().span.end);
        let span = Span::new(start, end);

        Ok(Expression {
            span,
            kind: ExpressionKind::New {
                callee: Box::new(callee),
                type_arguments,
                arguments,
                trailing_closure,
            },
        })
    }
}
