//! Parser implementation: statement and control-flow parsing.

use super::*;

impl Parser {
    pub(super) fn parse_variable_statement(&mut self) -> ParseResult<Statement> {
        let start = self.current().span.start;
        let kind_token = self.bump();
        let kind = match kind_token.kind {
            TokenKind::Keyword(Keyword::Let) => VariableKind::Let,
            TokenKind::Keyword(Keyword::Const) => VariableKind::Const,
            _ => unreachable!("caller checked variable keyword"),
        };
        let declarations = self.parse_variable_declarations()?;

        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Variable(VariableStatement {
                span,
                kind,
                declarations,
            }),
        })
    }

    pub(super) fn parse_variable_declarations(&mut self) -> ParseResult<Vec<VariableDeclarator>> {
        let mut declarations = Vec::new();
        loop {
            let declaration_start = self.current().span.start;
            let pattern = self.parse_binding_pattern()?;
            let type_node = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_type_node()?)
            } else {
                None
            };
            if self.in_ambient_declaration
                && type_node.is_none()
                && !self.check_punct(Punctuation::Assign)
            {
                return Err(Diagnostic::error_with_code(
                    pattern.span(),
                    "declaration-context-type-required",
                    "a variable declaration requires an explicit type",
                ));
            }
            let initializer = if self.eat_punct(Punctuation::Assign) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.previous().span,
                        "declaration-context-initializer",
                        "declaration contexts cannot contain variable initializers",
                    ));
                }
                let mut initializer = self.parse_expression()?;
                if !self.defer_quote_validation {
                    if let Some(type_node) = &type_node {
                        self.apply_quote_category(&mut initializer, type_node)?;
                    }
                }
                Some(initializer)
            } else {
                None
            };
            let declaration_end = self.previous().span.end;
            declarations.push(VariableDeclarator {
                span: Span::new(declaration_start, declaration_end),
                pattern,
                type_node,
                initializer,
            });

            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        Ok(declarations)
    }

    pub(super) fn parse_return_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Return, "expected `return`")?
            .span
            .start;

        let mut argument = if self.at_eof()
            || self.check_punct(Punctuation::Semicolon)
            || self.check_punct(Punctuation::RightBrace)
            || self.current().line_break_before
        {
            None
        } else {
            Some(self.parse_expression()?)
        };

        if !self.defer_quote_validation {
            if let (Some(argument), ReturnContext::Callable(Some(return_type))) =
                (argument.as_mut(), &self.return_context)
            {
                self.apply_quote_category(argument, return_type)?;
            }
            if let (Some(argument), ReturnContext::InferredMacro(category)) =
                (argument.as_mut(), &self.return_context)
            {
                if category.is_statement_position() {
                    self.promote_returned_expression_quotes(argument);
                }
            }
        }

        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Return(ReturnStatement { span, argument }),
        })
    }

    /// A macro targeting a statement/declaration returns statements. Without a
    /// type annotation, a quote body that is a single complete expression
    /// (such as `quote { Console.log("x") }`) is otherwise parsed as an
    /// expression node by the generic quote rules, which a macro statement
    /// sequence cannot accept. At a statement return position it is an
    /// expression statement.
    pub(super) fn promote_returned_expression_quotes(&self, expression: &mut Expression) {
        match &mut expression.kind {
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    if let ArrayElement::Expression(element) = element {
                        self.promote_returned_expression_quotes(element);
                    }
                }
            }
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::As {
                expression: inner, ..
            } => self.promote_returned_expression_quotes(inner),
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                self.promote_returned_expression_quotes(when_true);
                self.promote_returned_expression_quotes(when_false);
            }
            ExpressionKind::Quote(quote) => {
                if quote.category != QuoteCategory::Generic
                    || !matches!(quote.body.node.as_deref(), Some(QuoteNode::Expression(_)))
                {
                    return;
                }
                let Some(QuoteNode::Expression(inner)) = quote.body.node.take().map(|node| *node)
                else {
                    return;
                };
                let span = inner.span;
                quote.category = QuoteCategory::Statement;
                quote.body.node = Some(Box::new(QuoteNode::Statement(Box::new(Statement {
                    span,
                    kind: StatementKind::Expression(ExpressionStatement {
                        span,
                        has_semicolon: false,
                        expression: *inner,
                    }),
                }))));
            }
            _ => {}
        }
    }

    pub(super) fn parse_if_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::If, "expected `if`")?
            .span
            .start;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `if`")?;
        let condition = self.parse_expression()?;
        self.expect_punct(Punctuation::RightParen, "expected `)` after the condition")?;
        let then_branch = self.parse_embedded_statement()?;
        let else_branch = if self.eat_keyword(Keyword::Else) {
            Some(self.parse_embedded_statement()?)
        } else {
            None
        };
        let end = else_branch
            .as_ref()
            .map(|branch| branch.span.end)
            .unwrap_or(then_branch.span.end);
        let span = Span::new(start, end);

        Ok(Statement {
            span,
            kind: StatementKind::If(IfStatement {
                span,
                condition,
                then_branch,
                else_branch,
            }),
        })
    }

    pub(super) fn parse_while_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::While, "expected `while`")?
            .span
            .start;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `while`")?;
        let condition = self.parse_expression()?;
        self.expect_punct(Punctuation::RightParen, "expected `)` after the condition")?;
        let body = self.parse_embedded_statement()?;
        let span = Span::new(start, body.span.end);

        Ok(Statement {
            span,
            kind: StatementKind::While(WhileStatement {
                span,
                condition,
                body,
            }),
        })
    }

    pub(super) fn parse_do_while_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Do, "expected `do`")?
            .span
            .start;
        let body = self.parse_embedded_statement()?;
        self.expect_keyword(Keyword::While, "expected `while` after the do body")?;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `while`")?;
        let condition = self.parse_expression()?;
        self.expect_punct(Punctuation::RightParen, "expected `)` after the condition")?;
        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);

        Ok(Statement {
            span,
            kind: StatementKind::DoWhile(DoWhileStatement {
                span,
                body,
                condition,
            }),
        })
    }

    pub(super) fn parse_for_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::For, "expected `for`")?
            .span
            .start;
        let is_await = self.eat_keyword(Keyword::Await);
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `for`")?;

        if self.eat_punct(Punctuation::Semicolon) {
            if is_await {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "`for await` requires a `for...of` head",
                ));
            }
            return self.parse_classic_for_rest(start, None);
        }

        let binding = self.parse_for_binding()?;
        if self.check_keyword(Keyword::In) || self.check_keyword(Keyword::Of) {
            if let ForEachBinding::Variable(variable) = &binding {
                if variable.declarations.len() > 1 {
                    return Err(Diagnostic::error(
                        variable.span,
                        "for...in and for...of declarations require exactly one binding declarator",
                    ));
                }
                if let Some(declaration) = variable
                    .declarations
                    .iter()
                    .find(|declaration| declaration.initializer.is_some())
                {
                    return Err(Diagnostic::error(
                        declaration.span,
                        "for...in and for...of declarations cannot have an initializer",
                    ));
                }
            }
        }
        if self.eat_keyword(Keyword::In) {
            let expression = self.parse_expression()?;
            self.expect_punct(
                Punctuation::RightParen,
                "expected `)` after the loop expression",
            )?;
            let body = self.parse_embedded_statement()?;
            if is_await {
                return Err(Diagnostic::error(
                    Span::new(start, body.span.end),
                    "`for await` only supports `for...of`",
                ));
            }
            let span = Span::new(start, body.span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::ForIn(ForInStatement {
                    span,
                    binding,
                    expression,
                    body,
                }),
            });
        }

        if self.eat_keyword(Keyword::Of) {
            let expression = self.parse_expression()?;
            self.expect_punct(
                Punctuation::RightParen,
                "expected `)` after the loop expression",
            )?;
            let body = self.parse_embedded_statement()?;
            let span = Span::new(start, body.span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::ForOf(ForOfStatement {
                    span,
                    is_await,
                    binding,
                    expression,
                    body,
                }),
            });
        }

        if is_await {
            return Err(self.error_current("expected `of` in a `for await` loop"));
        }

        self.expect_punct(
            Punctuation::Semicolon,
            "expected `;` after the for initializer",
        )?;
        let initializer = Some(match binding {
            ForEachBinding::Variable(variable) => ForInitializer::Variable(variable),
            ForEachBinding::Expression(expression) => ForInitializer::Expression(expression),
        });
        self.parse_classic_for_rest(start, initializer)
    }

    pub(super) fn parse_classic_for_rest(
        &mut self,
        start: usize,
        initializer: Option<ForInitializer>,
    ) -> ParseResult<Statement> {
        let condition = if self.check_punct(Punctuation::Semicolon) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect_punct(
            Punctuation::Semicolon,
            "expected `;` after the for condition",
        )?;
        let update = if self.check_punct(Punctuation::RightParen) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect_punct(Punctuation::RightParen, "expected `)` after the for update")?;
        let body = self.parse_embedded_statement()?;
        let span = Span::new(start, body.span.end);

        Ok(Statement {
            span,
            kind: StatementKind::For(ForStatement {
                span,
                initializer,
                condition,
                update,
                body,
            }),
        })
    }

    pub(super) fn parse_for_binding(&mut self) -> ParseResult<ForEachBinding> {
        if self.check_keyword(Keyword::Let) || self.check_keyword(Keyword::Const) {
            let start = self.current().span.start;
            let kind = variable_kind(&self.bump().kind);
            let declarations = self.parse_variable_declarations()?;
            let end = declarations
                .last()
                .map(|declaration| declaration.span.end)
                .unwrap_or(start);
            return Ok(ForEachBinding::Variable(VariableStatement {
                span: Span::new(start, end),
                kind,
                declarations,
            }));
        }

        Ok(ForEachBinding::Expression(self.parse_expression()?))
    }

    pub(super) fn parse_break_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Break, "expected `break`")?
            .span
            .start;
        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Break(BreakStatement { span }),
        })
    }

    pub(super) fn parse_continue_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Continue, "expected `continue`")?
            .span
            .start;
        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Continue(ContinueStatement { span }),
        })
    }

    pub(super) fn parse_try_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Try, "expected `try`")?
            .span
            .start;
        let body = self.parse_block()?;
        let mut catch_clauses = Vec::new();

        while self.eat_keyword(Keyword::Catch) {
            let catch_start = self.previous().span.start;
            let parameter = if self.check_punct(Punctuation::LeftParen) {
                let pattern = self.parse_pattern()?;
                if !is_catch_pattern(&pattern) {
                    return Err(Diagnostic::error(
                        pattern.span,
                        "expected a binding, type pattern, or `||` alternative in `catch`",
                    ));
                }
                let (name, type_node) = match &pattern.kind {
                    PatternKind::Binding(identifier) => (identifier.clone(), None),
                    PatternKind::Type {
                        binding: Some(identifier),
                        type_node,
                    } => (identifier.clone(), Some(type_node.clone())),
                    _ => (Identifier::new(Span::empty(pattern.span.start), ""), None),
                };
                let guard = if self.eat_keyword(Keyword::If) {
                    self.expect_punct(Punctuation::LeftParen, "expected `(` after `if`")?;
                    let guard = self.parse_expression()?;
                    self.expect_punct(Punctuation::RightParen, "expected `)` after the guard")?;
                    Some(guard)
                } else {
                    None
                };
                let parameter_end = guard
                    .as_ref()
                    .map(|guard| guard.span.end)
                    .unwrap_or(pattern.span.end);
                Some(CatchParameter {
                    span: Span::new(pattern.span.start, parameter_end),
                    name,
                    type_node,
                    pattern: Some(pattern),
                    guard,
                })
            } else {
                None
            };
            let catch_body = self.parse_block()?;
            let span = Span::new(catch_start, catch_body.span.end);
            catch_clauses.push(CatchClause {
                span,
                parameter,
                body: catch_body,
            });
        }

        let finally_body = if self.eat_keyword(Keyword::Finally) {
            Some(self.parse_block()?)
        } else {
            None
        };

        if catch_clauses.is_empty() && finally_body.is_none() {
            return Err(self.error_current("expected `catch` or `finally` after a `try` block"));
        }

        let end = finally_body
            .as_ref()
            .map(|block| block.span.end)
            .or_else(|| catch_clauses.last().map(|clause| clause.span.end))
            .unwrap_or(body.span.end);
        let span = Span::new(start, end);
        Ok(Statement {
            span,
            kind: StatementKind::Try(TryStatement {
                span,
                body,
                catch_clauses,
                finally_body,
            }),
        })
    }

    pub(super) fn parse_using_statement(&mut self, is_await: bool) -> ParseResult<Statement> {
        let start = self.current().span.start;
        if is_await {
            self.expect_keyword(Keyword::Await, "expected `await`")?;
        }
        self.expect_keyword(Keyword::Using, "expected `using`")?;
        let mut declarations = Vec::new();

        loop {
            let declaration_start = self.current().span.start;
            let name = self.expect_identifier()?;
            let type_node = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_type_node()?)
            } else {
                None
            };
            self.expect_punct(
                Punctuation::Assign,
                "`using` declarations must be initialized",
            )?;
            let mut initializer = self.parse_expression()?;
            if !self.defer_quote_validation {
                if let Some(type_node) = &type_node {
                    self.apply_quote_category(&mut initializer, type_node)?;
                }
            }
            let declaration_end = self.previous().span.end;
            declarations.push(UsingDeclarator {
                span: Span::new(declaration_start, declaration_end),
                name,
                type_node,
                initializer,
            });

            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Using(UsingStatement {
                span,
                is_await,
                declarations,
            }),
        })
    }

    pub(super) fn parse_block_statement(&mut self) -> ParseResult<Statement> {
        let block = self.parse_block()?;
        let span = block.span;
        Ok(Statement {
            span,
            kind: StatementKind::Block(block),
        })
    }

    pub(super) fn parse_embedded_statement(&mut self) -> ParseResult<Box<Statement>> {
        let statement = self.parse_statement()?;
        if matches!(
            statement.kind,
            StatementKind::Variable(_) | StatementKind::Using(_)
        ) {
            return Err(Diagnostic::error(
                statement.span,
                "lexical declarations require a block body",
            ));
        }
        Ok(Box::new(statement))
    }

    pub(super) fn parse_block(&mut self) -> ParseResult<BlockStatement> {
        let start = self
            .expect_punct(Punctuation::LeftBrace, "expected `{`")?
            .span
            .start;
        let mut statements = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            statements.push(self.parse_statement()?);
        }

        let end = if self.check_punct(Punctuation::RightBrace) {
            self.bump().span.end
        } else if self.recover_quotes && self.at_eof() {
            self.source_length
        } else {
            self.expect_punct(Punctuation::RightBrace, "expected `}` after block")?
                .span
                .end
        };
        let span = Span::new(start, end);
        Ok(BlockStatement { span, statements })
    }

    pub(super) fn parse_block_with_return_type(
        &mut self,
        return_type: Option<&TypeNode>,
    ) -> ParseResult<BlockStatement> {
        self.with_return_context(
            ReturnContext::Callable(return_type.cloned()),
            Self::parse_block,
        )
    }

    pub(super) fn with_return_context<T>(
        &mut self,
        context: ReturnContext,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        let previous = std::mem::replace(&mut self.return_context, context);
        let result = parse(self);
        self.return_context = previous;
        result
    }

    pub(super) fn parse_expression_statement(&mut self) -> ParseResult<Statement> {
        let expression = self.parse_expression()?;
        let start = expression.span.start;
        let has_semicolon = self.check_punct(Punctuation::Semicolon);
        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);

        Ok(Statement {
            span,
            kind: StatementKind::Expression(ExpressionStatement {
                span,
                has_semicolon,
                expression,
            }),
        })
    }
}
