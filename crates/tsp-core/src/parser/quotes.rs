//! Parser implementation: quote-expression parsing, normalization and category handling.

use super::*;

impl Parser {
    pub(super) fn parse_quote_expression(&mut self) -> ParseResult<Expression> {
        let start = self
            .expect_keyword(Keyword::Quote, "expected `quote`")?
            .span
            .start;
        let body_open = self.expect_punct(Punctuation::LeftBrace, "expected `{` after `quote`")?;
        let mut items = Vec::new();
        let mut segment_start = body_open.span.end;
        let mut depth = 0usize;

        loop {
            if self.at_eof() {
                if self.recover_quotes {
                    let end = self.source_length;
                    if segment_start < end {
                        items.push(QuoteItem::Syntax(QuoteSyntax {
                            span: Span::new(segment_start, end),
                            text: self.source[segment_start..end].to_owned(),
                        }));
                    }
                    return self.finish_quote_expression(start, body_open.span, items, end, false);
                }
                return Err(Diagnostic::error(
                    Span::new(start, self.current().span.end),
                    "unterminated quote body",
                ));
            }

            if self.check_punct(Punctuation::RightBrace) && depth == 0 {
                if segment_start < self.current().span.start {
                    items.push(QuoteItem::Syntax(QuoteSyntax {
                        span: Span::new(segment_start, self.current().span.start),
                        text: self.source[segment_start..self.current().span.start].to_owned(),
                    }));
                }
                let end = self.bump().span.end;
                return self.finish_quote_expression(start, body_open.span, items, end, true);
            }

            if self.check(TokenKind::Identifier)
                && self.current().text == "$"
                && self.peek(1).kind == TokenKind::Punctuation(Punctuation::LeftBrace)
                && self.current().span.end == self.peek(1).span.start
            {
                if segment_start < self.current().span.start {
                    items.push(QuoteItem::Syntax(QuoteSyntax {
                        span: Span::new(segment_start, self.current().span.start),
                        text: self.source[segment_start..self.current().span.start].to_owned(),
                    }));
                }
                let interpolation_start = self.bump().span.start;
                self.expect_punct(Punctuation::LeftBrace, "expected `{` after `$`")?;
                let is_spread = self.eat_punct(Punctuation::Ellipsis);
                self.quote_interpolation_depth += 1;
                let expression = self.parse_expression();
                self.quote_interpolation_depth -= 1;
                let expression = expression?;
                let end = self
                    .expect_punct(
                        Punctuation::RightBrace,
                        "expected `}` after the quote interpolation",
                    )?
                    .span
                    .end;
                let span = Span::new(interpolation_start, end);
                items.push(QuoteItem::Interpolation(QuoteInterpolation {
                    span,
                    is_spread,
                    expression,
                }));
                segment_start = end;
                continue;
            }

            match self.current().kind {
                TokenKind::Punctuation(Punctuation::LeftBrace) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightBrace) if depth > 0 => depth -= 1,
                _ => {}
            }
            self.bump();
        }
    }

    pub(super) fn finish_quote_expression(
        &mut self,
        start: usize,
        body_open: Span,
        items: Vec<QuoteItem>,
        end: usize,
        has_closing_brace: bool,
    ) -> ParseResult<Expression> {
        let body_span = Span::new(body_open.end, end);
        let span = Span::new(start, end);
        let (category, node) = if self.defer_quote_validation {
            (QuoteCategory::Generic, None)
        } else {
            let preferred = if self.quote_interpolation_depth > 0 {
                Some(QuoteCategory::Expression)
            } else if let ReturnContext::InferredMacro(category) = self.return_context {
                Some(category)
            } else {
                None
            };
            let preferred_node = preferred.and_then(|category| {
                let node = self
                    .validate_quote_body(Some(category), None, &items, body_span, has_closing_brace)
                    .ok()?;
                Some((category, node))
            });
            let (category, node) = match preferred_node {
                Some(result) => result,
                None => (
                    QuoteCategory::Generic,
                    self.validate_quote_body(None, None, &items, body_span, has_closing_brace)?,
                ),
            };
            (category, Some(Box::new(node)))
        };
        Ok(Expression {
            span,
            kind: ExpressionKind::Quote(QuoteExpression {
                span,
                category,
                body: QuoteBody {
                    span: body_span,
                    items,
                    node,
                },
            }),
        })
    }

    pub(super) fn validate_quote_body(
        &self,
        category: Option<QuoteCategory>,
        expected_type_name: Option<&str>,
        items: &[QuoteItem],
        span: Span,
        has_closing_brace: bool,
    ) -> ParseResult<QuoteNode> {
        let normalized = self.normalize_quote_body(items, span, has_closing_brace)?;
        match self.parse_quote_body_normalized(
            category,
            expected_type_name,
            items,
            span,
            &normalized,
            true,
        ) {
            Ok(node) => Ok(node),
            Err(_error) if self.recover_quotes => Ok(self
                .recover_quote_body(category, items, span, &normalized)
                .unwrap_or_else(|_| {
                    QuoteNode::SourceFile(Box::new(SourceFile::new(
                        Span::empty(span.start),
                        Vec::new(),
                        SourceFileKind::Source,
                        Vec::new(),
                    )))
                })),
            Err(error) => Err(error),
        }
    }

    pub(super) fn normalize_quote_body(
        &self,
        items: &[QuoteItem],
        span: Span,
        has_closing_brace: bool,
    ) -> ParseResult<String> {
        let mut normalized = String::with_capacity(span.len());
        let mut interpolation_index = 0usize;
        for item in items {
            match item {
                QuoteItem::Syntax(syntax) => normalized.push_str(&syntax.text),
                QuoteItem::Interpolation(interpolation) => {
                    if interpolation.is_spread {
                        let placeholder_length = interpolation.span.len().saturating_sub(3);
                        if placeholder_length == 0 {
                            return Err(Diagnostic::error(
                                interpolation.span,
                                "a spread quote interpolation requires an expression",
                            ));
                        }
                        normalized.push_str(&quote_spread_placeholder(
                            interpolation_index,
                            interpolation.span.len(),
                        ));
                    } else {
                        if interpolation.span.is_empty() {
                            return Err(Diagnostic::error(
                                interpolation.span,
                                "a quote interpolation requires an expression",
                            ));
                        }
                        normalized.push_str(&quote_placeholder(
                            interpolation_index,
                            interpolation.span.len(),
                        ));
                    }
                    interpolation_index += 1;
                }
            }
        }

        let quoted_body_length = if has_closing_brace {
            span.len().saturating_sub(1)
        } else {
            span.len()
        };
        if normalized.len() != quoted_body_length {
            return Err(Diagnostic::error(
                span,
                "quote interpolation offsets do not match the quoted syntax",
            ));
        }
        Ok(normalized)
    }

    pub(super) fn parse_quote_body_normalized(
        &self,
        category: Option<QuoteCategory>,
        expected_type_name: Option<&str>,
        items: &[QuoteItem],
        span: Span,
        normalized: &str,
        wrap_error_span: bool,
    ) -> ParseResult<QuoteNode> {
        let mut parser = Parser::new(
            lexer::tokenize_for_parser(normalized, span.start),
            self.source.clone(),
            self.source.len(),
            self.quote_types.clone(),
            self.defer_quote_validation,
            self.kind,
        );
        parser.recover_quotes = self.recover_quotes;
        let result = parser.parse_normalized_quote(
            category,
            expected_type_name,
            items,
            span,
            wrap_error_span,
        );
        parser.finish(result)
    }

    pub(super) fn recover_quote_body(
        &self,
        category: Option<QuoteCategory>,
        items: &[QuoteItem],
        span: Span,
        normalized: &str,
    ) -> ParseResult<QuoteNode> {
        if category != Some(QuoteCategory::Generic) {
            if let Ok(node) = self.parse_quote_body_normalized(
                Some(QuoteCategory::Generic),
                None,
                items,
                span,
                normalized,
                false,
            ) {
                return Ok(node);
            }
        }
        if !matches!(
            category,
            Some(QuoteCategory::SourceFile | QuoteCategory::SourceFileNode)
        ) {
            if let Ok(node) = self.parse_quote_body_normalized(
                Some(QuoteCategory::SourceFile),
                None,
                items,
                span,
                normalized,
                false,
            ) {
                return Ok(node);
            }
        }
        let mut repaired = normalized.to_owned();
        let max_attempts = repaired.lines().count().max(1) + 2;
        for _ in 0..max_attempts {
            let mut source_file_offset = None;
            let mut fallback_offset = None;
            for attempt_category in [QuoteCategory::SourceFile, QuoteCategory::Generic] {
                match self.parse_quote_body_normalized(
                    Some(attempt_category),
                    None,
                    items,
                    span,
                    &repaired,
                    false,
                ) {
                    Ok(node) => return Ok(node),
                    Err(error) => {
                        let offset = error.span.start.saturating_sub(span.start);
                        if attempt_category == QuoteCategory::SourceFile {
                            source_file_offset = Some(offset);
                        } else {
                            fallback_offset = Some(offset);
                        }
                    }
                }
            }
            let offset = source_file_offset.or(fallback_offset).unwrap_or(0);
            let candidates = quote_recovery_line_ranges(&repaired, offset);
            if candidates.is_empty() {
                break;
            }
            // An error can be reported on a token after the real problem, such
            // as a closing brace that follows an unfinished `u.` line. Mask
            // nearby lines and keep the attempt that preserves the most
            // top-level declarations instead of always discarding the
            // reported line.
            let mut best: Option<(QuoteNode, usize)> = None;
            for (line_start, line_end) in &candidates {
                let mut candidate = repaired.clone();
                mask_quote_range(&mut candidate, *line_start, *line_end);
                for attempt_category in [QuoteCategory::SourceFile, QuoteCategory::Generic] {
                    if let Ok(node) = self.parse_quote_body_normalized(
                        Some(attempt_category),
                        None,
                        items,
                        span,
                        &candidate,
                        false,
                    ) {
                        let score = quote_recovery_score(&node);
                        if best
                            .as_ref()
                            .is_none_or(|(_, best_score)| score > *best_score)
                        {
                            best = Some((node, score));
                        }
                        break;
                    }
                }
            }
            if let Some((node, _)) = best {
                return Ok(node);
            }
            let (line_start, line_end) = candidates[0];
            mask_quote_range(&mut repaired, line_start, line_end);
        }
        Ok(QuoteNode::SourceFile(Box::new(SourceFile::new(
            Span::empty(span.start),
            Vec::new(),
            SourceFileKind::Source,
            Vec::new(),
        ))))
    }

    pub(super) fn parse_normalized_quote(
        &mut self,
        category: Option<QuoteCategory>,
        expected_type_name: Option<&str>,
        items: &[QuoteItem],
        span: Span,
        wrap_error_span: bool,
    ) -> ParseResult<QuoteNode> {
        let interpolation_items = items.iter().filter_map(|item| match item {
            QuoteItem::Interpolation(interpolation) => Some(interpolation),
            QuoteItem::Syntax(_) => None,
        });
        for interpolation in interpolation_items.clone() {
            let span = interpolation.span;
            if interpolation.is_spread {
                let is_list_position = self
                    .tokens
                    .binary_search_by_key(&span.start, |token| token.span.start)
                    .is_ok_and(|index| {
                        self.tokens[index].span == span
                            && quote_spread_is_in_list_position(&self.tokens, index)
                    });
                self.quote_spread_positions.insert(span, is_list_position);
            } else {
                self.quote_member_placeholders.insert(span);
            }
        }
        let category = category.unwrap_or(QuoteCategory::Generic);
        let node = self.parse_quote_category(category, expected_type_name);
        for interpolation in interpolation_items {
            if self.quote_spread_positions.get(&interpolation.span) == Some(&false) {
                return Err(Diagnostic::error(
                    interpolation.span,
                    "a spread quote interpolation is only allowed in a node list position",
                ));
            }
        }
        let node = node.map_err(|diagnostic| {
            Diagnostic::error(
                if wrap_error_span {
                    span
                } else {
                    diagnostic.span
                },
                format!("invalid quoted syntax: {}", diagnostic.message),
            )
        })?;
        if !self.at_eof() {
            return Err(Diagnostic::error(
                if wrap_error_span {
                    span
                } else {
                    self.current().span
                },
                "unexpected trailing token in the quoted syntax",
            ));
        }
        Ok(node)
    }

    pub(super) fn apply_quote_category(
        &self,
        expression: &mut Expression,
        type_node: &TypeNode,
    ) -> ParseResult<()> {
        let resolved = self.quote_types.resolve(type_node);
        self.apply_quote_category_to_expression(
            expression,
            resolved.category,
            resolved.expected_name.as_deref(),
        )
    }

    pub(super) fn apply_quote_category_to_expression(
        &self,
        expression: &mut Expression,
        category: QuoteCategory,
        expected_type_name: Option<&str>,
    ) -> ParseResult<()> {
        match &mut expression.kind {
            ExpressionKind::Quote(quote) => {
                let node = match self.validate_quote_body(
                    Some(category),
                    expected_type_name,
                    &quote.body.items,
                    quote.body.span,
                    true,
                ) {
                    Ok(node) => node,
                    Err(_error) if self.recover_quotes => {
                        match self.validate_quote_body(
                            Some(category),
                            expected_type_name,
                            &quote.body.items,
                            quote.body.span,
                            false,
                        ) {
                            Ok(node) => node,
                            Err(_) => return Ok(()),
                        }
                    }
                    Err(error) => return Err(error),
                };
                quote.category = category;
                quote.body.node = Some(Box::new(node));
                Ok(())
            }
            ExpressionKind::Parenthesized(inner) => {
                self.apply_quote_category_to_expression(inner, category, expected_type_name)
            }
            ExpressionKind::As {
                expression: inner, ..
            } => self.apply_quote_category_to_expression(inner, category, expected_type_name),
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                self.apply_quote_category_to_expression(when_true, category, expected_type_name)?;
                self.apply_quote_category_to_expression(when_false, category, expected_type_name)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn parse_quote_category(
        &mut self,
        category: QuoteCategory,
        expected_type_name: Option<&str>,
    ) -> ParseResult<QuoteNode> {
        match category {
            QuoteCategory::SourceFile | QuoteCategory::SourceFileNode => {
                let start = self.current().span.start;
                let mut statements = Vec::new();
                while !self.at_eof() {
                    statements.push(self.parse_statement()?);
                }
                let end = statements
                    .last()
                    .map_or(start, |statement| statement.span.end);
                Ok(QuoteNode::SourceFile(Box::new(SourceFile::new(
                    Span::new(start, end),
                    statements,
                    SourceFileKind::Source,
                    Vec::new(),
                ))))
            }
            QuoteCategory::TypeNode => {
                let type_node = self.parse_type_node()?;
                self.expect_quoted_node_name(
                    expected_type_name,
                    type_node_matches_name(&type_node, expected_type_name),
                )?;
                Ok(QuoteNode::Type(type_node))
            }
            QuoteCategory::ClassDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Class(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::FunctionDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Function(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::InterfaceDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Interface(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::EnumDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Enum(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::TypeAliasDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::TypeAlias(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::NamespaceDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Namespace(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::AnnotationDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Annotation(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::MacroDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Macro(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::ImportDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Import(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::ExportDeclaration => self
                .parse_quoted_declaration(|kind| matches!(kind, StatementKind::Export(_)))
                .map(|statement| QuoteNode::Statement(Box::new(statement))),
            QuoteCategory::Expression => {
                let expression = self.parse_expression()?;
                self.expect_quoted_node_name(
                    expected_type_name,
                    expression_matches_name(&expression.kind, expected_type_name),
                )?;
                Ok(QuoteNode::Expression(Box::new(expression)))
            }
            QuoteCategory::Statement => {
                let statement = self.parse_statement()?;
                self.expect_quoted_node_name(
                    expected_type_name,
                    statement_matches_name(&statement.kind, expected_type_name),
                )?;
                Ok(QuoteNode::Statement(Box::new(statement)))
            }
            QuoteCategory::Declaration => {
                let statement = self.parse_statement()?;
                if !self.quote_member_placeholders.contains(&statement.span) {
                    if !is_declaration_statement(&statement.kind) {
                        return Err(Diagnostic::error(
                            statement.span,
                            "expected a declaration in the quoted syntax",
                        ));
                    }
                    self.expect_quoted_node_name(
                        expected_type_name,
                        statement_matches_name(&statement.kind, expected_type_name),
                    )?;
                }
                Ok(QuoteNode::Statement(Box::new(statement)))
            }
            QuoteCategory::ClassMember => {
                let member = self.parse_class_member()?;
                let is_placeholder = self.quote_member_placeholders.contains(&member.span);
                if !is_placeholder {
                    self.expect_quoted_node_name(
                        expected_type_name,
                        class_member_matches_name(&member.kind, expected_type_name),
                    )?;
                }
                let span = member.span;
                Ok(QuoteNode::Expression(Box::new(Expression {
                    span,
                    kind: ExpressionKind::Class(Box::new(ClassExpression {
                        span,
                        name: None,
                        is_abstract: false,
                        type_parameters: Vec::new(),
                        extends: None,
                        implements: Vec::new(),
                        members: vec![member],
                    })),
                })))
            }
            QuoteCategory::InterfaceMember => {
                let member = self.parse_single_interface_member()?;
                let is_placeholder = self.quote_member_placeholders.contains(&member.span);
                if !is_placeholder {
                    self.expect_quoted_node_name(
                        expected_type_name,
                        interface_member_matches_name(&member.kind, expected_type_name),
                    )?;
                }
                let span = member.span;
                Ok(QuoteNode::Statement(Box::new(Statement {
                    span,
                    kind: StatementKind::Interface(InterfaceDeclaration {
                        span,
                        annotations: Vec::new(),
                        name: Identifier::new(span, "__quote_interface_member"),
                        type_parameters: Vec::new(),
                        extends: Vec::new(),
                        members: vec![member],
                    }),
                })))
            }
            QuoteCategory::Parameter => {
                let parameter = self.parse_parameter(ParameterContext::Ordinary)?;
                self.expect_quoted_node_name(
                    expected_type_name,
                    expected_type_name.is_none_or(|expected| expected == "Parameter"),
                )?;
                let span = parameter.span;
                Ok(QuoteNode::Statement(Box::new(Statement {
                    span,
                    kind: StatementKind::Function(FunctionDeclaration {
                        span,
                        annotations: Vec::new(),
                        name: Identifier::new(span, "__quote_parameter"),
                        type_parameters: Vec::new(),
                        parameters: vec![parameter],
                        return_type: None,
                        body: BlockStatement {
                            span: Span::empty(span.end),
                            statements: Vec::new(),
                        },
                        is_async: false,
                        is_generator: false,
                    }),
                })))
            }
            QuoteCategory::Pattern => {
                let pattern = self.parse_pattern()?;
                self.expect_quoted_node_name(
                    expected_type_name,
                    pattern_matches_name(&pattern.kind, expected_type_name),
                )?;
                Ok(QuoteNode::Pattern(pattern))
            }
            QuoteCategory::Identifier => self.expect_identifier().map(QuoteNode::Identifier),
            QuoteCategory::Annotation => self.parse_annotation().map(QuoteNode::Annotation),
            QuoteCategory::Generic => {
                let saved_index = self.index;
                if let Ok(type_node) = self.parse_type_node() {
                    if self.at_eof() {
                        return Ok(QuoteNode::Type(type_node));
                    }
                }
                self.index = saved_index;
                if let Ok(expression) = self.parse_expression() {
                    if self.at_eof() {
                        return Ok(QuoteNode::Expression(Box::new(expression)));
                    }
                }
                self.index = saved_index;
                if let Ok(statement) = self.parse_statement() {
                    if self.at_eof() {
                        return Ok(QuoteNode::Statement(Box::new(statement)));
                    }
                }
                self.index = saved_index;
                if let Ok(member) = self.parse_class_member() {
                    if self.at_eof() {
                        let span = member.span;
                        let expression = Expression {
                            span,
                            kind: ExpressionKind::Class(Box::new(ClassExpression {
                                span,
                                name: None,
                                is_abstract: false,
                                type_parameters: Vec::new(),
                                extends: None,
                                implements: Vec::new(),
                                members: vec![member],
                            })),
                        };
                        return Ok(QuoteNode::Expression(Box::new(expression)));
                    }
                }
                self.index = saved_index;
                if let Ok(member) = self.parse_single_interface_member() {
                    if self.at_eof() {
                        let span = member.span;
                        return Ok(QuoteNode::Statement(Box::new(Statement {
                            span,
                            kind: StatementKind::Interface(InterfaceDeclaration {
                                span,
                                annotations: Vec::new(),
                                name: Identifier::new(span, "__quote_interface_member"),
                                type_parameters: Vec::new(),
                                extends: Vec::new(),
                                members: vec![member],
                            }),
                        })));
                    }
                }
                self.index = saved_index;
                if let Ok(parameter) = self.parse_parameter(ParameterContext::Ordinary) {
                    if self.at_eof() {
                        let span = parameter.span;
                        return Ok(QuoteNode::Statement(Box::new(Statement {
                            span,
                            kind: StatementKind::Function(FunctionDeclaration {
                                span,
                                annotations: Vec::new(),
                                name: Identifier::new(span, "__quote_parameter"),
                                type_parameters: Vec::new(),
                                parameters: vec![parameter],
                                return_type: None,
                                body: BlockStatement {
                                    span: Span::empty(span.end),
                                    statements: Vec::new(),
                                },
                                is_async: false,
                                is_generator: false,
                            }),
                        })));
                    }
                }
                self.index = saved_index;
                if let Ok(annotation) = self.parse_annotation() {
                    if self.at_eof() {
                        return Ok(QuoteNode::Annotation(annotation));
                    }
                }
                self.index = saved_index;
                let mut statements = Vec::new();
                while let Ok(statement) = self.parse_statement() {
                    statements.push(statement);
                }
                if !statements.is_empty() && self.at_eof() {
                    let start = statements[0].span.start;
                    let end = statements
                        .last()
                        .map_or(start, |statement| statement.span.end);
                    return Ok(QuoteNode::SourceFile(Box::new(SourceFile::new(
                        Span::new(start, end),
                        statements,
                        SourceFileKind::Source,
                        Vec::new(),
                    ))));
                }
                self.index = saved_index;
                self.parse_class_statement(false)
                    .map(|statement| QuoteNode::Statement(Box::new(statement)))
            }
        }
    }

    pub(super) fn parse_quoted_declaration(
        &mut self,
        matches_expected_kind: impl FnOnce(&StatementKind) -> bool,
    ) -> ParseResult<Statement> {
        let statement = self.parse_statement()?;
        if !matches_expected_kind(&statement.kind) {
            return Err(Diagnostic::error(
                statement.span,
                "expected the declared quoted AST category",
            ));
        }
        Ok(statement)
    }

    pub(super) fn expect_quoted_node_name(
        &self,
        expected_type_name: Option<&str>,
        matches_expected: bool,
    ) -> ParseResult<()> {
        if expected_type_name.is_some() && !matches_expected {
            return Err(Diagnostic::error(
                self.current().span,
                format!(
                    "quoted syntax does not match the expected `{}` AST category",
                    expected_type_name.unwrap_or_default()
                ),
            ));
        }
        Ok(())
    }
}
