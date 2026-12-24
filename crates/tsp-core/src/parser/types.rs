//! Parser implementation: type-node, type-member and type-operator parsing.

use super::*;

impl Parser {
    pub(super) fn parse_type_node(&mut self) -> ParseResult<TypeNode> {
        let mut type_node = self.parse_type_comparison()?;

        if self.eat_keyword(Keyword::Extends) {
            let check_type = Box::new(type_node);
            let extends_type = Box::new(self.parse_type_node()?);
            self.expect_punct(
                Punctuation::Question,
                "expected `?` in the conditional type",
            )?;
            let true_type = Box::new(self.parse_type_node()?);
            self.expect_punct(Punctuation::Colon, "expected `:` in the conditional type")?;
            let false_type = Box::new(self.parse_type_node()?);
            let span = Span::new(check_type.span.start, false_type.span.end);
            type_node = TypeNode {
                span,
                kind: TypeNodeKind::Conditional {
                    check_type,
                    extends_type,
                    true_type,
                    false_type,
                },
            };
        }

        Ok(type_node)
    }

    pub(super) fn parse_member_type(&mut self) -> ParseResult<TypeNode> {
        let previous = self.stop_postfix_at_line_break;
        self.stop_postfix_at_line_break = true;
        let result = self.parse_type_node();
        self.stop_postfix_at_line_break = previous;
        result
    }

    pub(super) fn parse_type_comparison(&mut self) -> ParseResult<TypeNode> {
        let mut left = self.parse_type_union()?;

        while matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::InstanceOf) | TokenKind::Punctuation(Punctuation::Equal)
        ) {
            let operator = if self.eat_keyword(Keyword::InstanceOf) {
                TypeComparisonOperator::InstanceOf
            } else {
                self.expect_punct(
                    Punctuation::Equal,
                    "expected `instanceof` or `==` between types",
                )?;
                TypeComparisonOperator::Equal
            };
            let right = self.parse_type_union()?;
            let span = left.span.cover(right.span);
            left = TypeNode {
                span,
                kind: TypeNodeKind::Comparison {
                    left: Box::new(left),
                    operator,
                    right: Box::new(right),
                },
            };
        }

        Ok(left)
    }

    pub(super) fn parse_type_union(&mut self) -> ParseResult<TypeNode> {
        let leading_start = self
            .check_punct(Punctuation::Pipe)
            .then(|| self.bump().span.start);
        let first = self.parse_type_intersection()?;
        if !self.check_punct(Punctuation::Pipe) {
            return Ok(match leading_start {
                Some(start) => TypeNode {
                    span: Span::new(start, first.span.end),
                    kind: first.kind,
                },
                None => first,
            });
        }
        let start = leading_start.unwrap_or(first.span.start);
        let mut types = vec![first];
        while self.eat_punct(Punctuation::Pipe) {
            types.push(self.parse_type_intersection()?);
        }
        let end = types.last().expect("union member").span.end;
        Ok(TypeNode {
            span: Span::new(start, end),
            kind: TypeNodeKind::Union(types),
        })
    }

    pub(super) fn parse_type_intersection(&mut self) -> ParseResult<TypeNode> {
        let leading_start = self
            .check_punct(Punctuation::Ampersand)
            .then(|| self.bump().span.start);
        let first = self.parse_postfix_type()?;
        if !self.check_punct(Punctuation::Ampersand) {
            return Ok(match leading_start {
                Some(start) => TypeNode {
                    span: Span::new(start, first.span.end),
                    kind: first.kind,
                },
                None => first,
            });
        }
        let start = leading_start.unwrap_or(first.span.start);
        let mut types = vec![first];
        while self.eat_punct(Punctuation::Ampersand) {
            types.push(self.parse_postfix_type()?);
        }
        let end = types.last().expect("intersection member").span.end;
        Ok(TypeNode {
            span: Span::new(start, end),
            kind: TypeNodeKind::Intersection(types),
        })
    }

    pub(super) fn parse_postfix_type(&mut self) -> ParseResult<TypeNode> {
        let mut type_node = self.parse_primary_type()?;

        while self.check_punct(Punctuation::LeftBracket)
            && !(self.stop_postfix_at_line_break && self.current().line_break_before)
        {
            if self.peek(1).kind == TokenKind::Punctuation(Punctuation::RightBracket) {
                let start = type_node.span.start;
                self.bump();
                let end = self.bump().span.end;
                type_node = TypeNode {
                    span: Span::new(start, end),
                    kind: TypeNodeKind::Array(Box::new(type_node)),
                };
                continue;
            }

            let start = type_node.span.start;
            self.bump();
            let index_type = self.parse_type_node()?;
            let end = self
                .expect_punct(
                    Punctuation::RightBracket,
                    "expected `]` after the indexed access type",
                )?
                .span
                .end;
            type_node = TypeNode {
                span: Span::new(start, end),
                kind: TypeNodeKind::IndexedAccess {
                    object_type: Box::new(type_node),
                    index_type: Box::new(index_type),
                },
            };
        }

        Ok(type_node)
    }

    pub(super) fn parse_primary_type(&mut self) -> ParseResult<TypeNode> {
        if self.eat_keyword(Keyword::Readonly) {
            let start = self.previous().span.start;
            let inner = self.parse_postfix_type()?;
            let span = Span::new(start, inner.span.end);
            return Ok(TypeNode {
                span,
                kind: TypeNodeKind::Readonly(Box::new(inner)),
            });
        }

        if self.check_punct(Punctuation::LeftBracket) {
            return self.parse_tuple_type();
        }

        if self.check_punct(Punctuation::LeftParen) {
            if self.type_position == TypePosition::Ordinary && self.looks_like_arrow_parameters() {
                return self.parse_type_function(Vec::new());
            }
            return self.parse_parenthesized_type();
        }

        if self.type_position == TypePosition::Ordinary && self.check_punct(Punctuation::Less) {
            let saved_index = self.index;
            if let Ok(type_parameters) = self.parse_type_parameters() {
                if self.check_punct(Punctuation::LeftParen) && self.looks_like_arrow_parameters() {
                    return self.parse_type_function(type_parameters);
                }
            }
            self.index = saved_index;
            return Err(self.error_current("expected a generic function type"));
        }

        if self.check_punct(Punctuation::LeftBrace) {
            if self.looks_like_mapped_type() {
                return self.parse_mapped_type();
            }
            return self.parse_object_type();
        }

        if self.check_keyword(Keyword::Match) || self.check_word("match") {
            return self.parse_type_match();
        }

        if self.check_keyword(Keyword::Typeof) {
            return self.parse_type_query();
        }

        if self.check_keyword(Keyword::Infer) {
            let start = self.bump().span.start;
            let name = self.expect_identifier()?;
            let constraint = if self.eat_keyword(Keyword::Extends) {
                Some(Box::new(self.parse_type_node()?))
            } else {
                None
            };
            let span = Span::new(
                start,
                constraint
                    .as_ref()
                    .map_or(name.span.end, |constraint| constraint.span.end),
            );
            return Ok(TypeNode {
                span,
                kind: TypeNodeKind::Infer { name, constraint },
            });
        }

        if self.check_word("_") {
            let span = self.bump().span;
            return Ok(TypeNode {
                span,
                kind: TypeNodeKind::Wildcard,
            });
        }

        if self.check(TokenKind::Template) {
            let token = self.bump();
            return self.parse_template_literal_type(token);
        }

        if self.check_punct(Punctuation::Minus) {
            let minus = self.bump();
            let (kind, end) = match self.current().kind {
                TokenKind::Int => {
                    let number = self.bump();
                    (
                        TypeLiteral::Int(format!("-{}", number.text)),
                        number.span.end,
                    )
                }
                TokenKind::Float => {
                    let float = self.bump();
                    (
                        TypeLiteral::Float(format!("-{}", float.text)),
                        float.span.end,
                    )
                }
                _ => {
                    return Err(Diagnostic::error(
                        minus.span,
                        "a negative literal type must be a numeric literal",
                    ))
                }
            };
            return Ok(TypeNode {
                span: Span::new(minus.span.start, end),
                kind: TypeNodeKind::Literal(kind),
            });
        }

        let literal = match self.current().kind {
            TokenKind::Int => Some(TypeLiteral::Int(self.bump().text)),
            TokenKind::Float => Some(TypeLiteral::Float(self.bump().text)),
            TokenKind::String => Some(TypeLiteral::String(self.parse_string_literal()?)),
            TokenKind::Keyword(Keyword::True) => {
                self.bump();
                Some(TypeLiteral::Boolean(true))
            }
            TokenKind::Keyword(Keyword::False) => {
                self.bump();
                Some(TypeLiteral::Boolean(false))
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.bump();
                Some(TypeLiteral::Null)
            }
            TokenKind::Keyword(Keyword::Undefined) => {
                self.bump();
                Some(TypeLiteral::Undefined)
            }
            _ => None,
        };
        if let Some(literal) = literal {
            let span = match &literal {
                TypeLiteral::String(value) => value.span,
                TypeLiteral::Int(_) | TypeLiteral::Float(_) => self.previous().span,
                TypeLiteral::Boolean(_) | TypeLiteral::Null | TypeLiteral::Undefined => {
                    self.previous().span
                }
            };
            return Ok(TypeNode {
                span,
                kind: TypeNodeKind::Literal(literal),
            });
        }

        let token = self.current();
        let is_type_name = match token.kind {
            TokenKind::Identifier => {
                !is_forbidden_binding_name(&token.text)
                    && !matches!(token.text.as_str(), "any" | "keyof")
            }
            TokenKind::Keyword(keyword) => {
                matches!(keyword, Keyword::This | Keyword::Void)
                    || !is_forbidden_binding_keyword(keyword)
            }
            _ => false,
        };
        if !is_type_name {
            return Err(self.error_current(format!("expected a type, found `{}`", token.text)));
        }
        let first = self.expect_word_identifier()?;
        if self.eat_punct(Punctuation::Dot) {
            let mut segments = vec![first];
            segments.push(self.expect_word_identifier()?);
            while self.eat_punct(Punctuation::Dot) {
                segments.push(self.expect_word_identifier()?);
            }
            let arguments = self.parse_primary_type_arguments()?;
            let name_end = segments.last().unwrap().span.end;
            let end = self.previous().span.end;
            let name = EntityName {
                span: Span::new(segments[0].span.start, name_end),
                segments,
            };
            return Ok(TypeNode {
                span: Span::new(name.span.start, end),
                kind: TypeNodeKind::Qualified { name, arguments },
            });
        }

        let arguments = self.parse_primary_type_arguments()?;
        let end = self.previous().span.end;
        let span = Span::new(first.span.start, end);

        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Named {
                name: first,
                arguments,
            },
        })
    }

    pub(super) fn parse_parenthesized_type(&mut self) -> ParseResult<TypeNode> {
        let start = self
            .expect_punct(Punctuation::LeftParen, "expected `(`")?
            .span
            .start;
        let inner = self.parse_type_node()?;
        let end = self
            .expect_punct(Punctuation::RightParen, "expected `)` after the type")?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Parenthesized(Box::new(inner)),
        })
    }

    pub(super) fn parse_type_function(
        &mut self,
        type_parameters: Vec<TypeParameter>,
    ) -> ParseResult<TypeNode> {
        let start = type_parameters
            .first()
            .map(|parameter| parameter.span.start)
            .unwrap_or(self.current().span.start);
        let parameters = self.parse_type_function_parameters()?;
        self.expect_punct(
            Punctuation::Arrow,
            "expected `=>` after the function type parameters",
        )?;
        let return_type = self.parse_type_node()?;
        let span = Span::new(start, return_type.span.end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Function(TypeFunction {
                type_parameters,
                parameters,
                type_node: Box::new(return_type),
                is_construct: false,
            }),
        })
    }

    pub(super) fn parse_type_function_parameters(
        &mut self,
    ) -> ParseResult<Vec<TypeFunctionParameter>> {
        self.expect_punct(
            Punctuation::LeftParen,
            "expected `(` before function type parameters",
        )?;
        let mut parameters = Vec::new();
        let mut saw_optional = false;
        let mut saw_rest = false;

        while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
            let start = self.current().span.start;
            let is_rest = self.eat_punct(Punctuation::Ellipsis);
            if saw_rest {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "a rest parameter must be the last parameter",
                ));
            }
            let named_parameter = matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            ) && (self.peek(1).kind
                == TokenKind::Punctuation(Punctuation::Colon)
                || (self.peek(1).kind == TokenKind::Punctuation(Punctuation::Question)
                    && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Colon)));
            let name = if named_parameter {
                Some(self.expect_word_identifier()?)
            } else {
                None
            };
            let optional = self.eat_punct(Punctuation::Question);
            if is_rest && optional {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "a rest parameter cannot be optional",
                ));
            }
            if optional {
                saw_optional = true;
            } else if !is_rest && saw_optional {
                return Err(Diagnostic::error(
                    Span::new(start, self.current().span.end),
                    "a required parameter cannot follow an optional parameter",
                ));
            }
            if is_rest {
                saw_rest = true;
            }
            if named_parameter {
                self.expect_punct(
                    Punctuation::Colon,
                    "expected `:` after the function type parameter name",
                )?;
            }
            let type_node = self.parse_type_node()?;
            let end = type_node.span.end;
            parameters.push(TypeFunctionParameter {
                span: Span::new(start, end),
                name,
                type_node,
                optional,
                is_rest,
            });
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.expect_punct(
            Punctuation::RightParen,
            "expected `)` after function type parameters",
        )?;
        Ok(parameters)
    }

    pub(super) fn parse_object_type(&mut self) -> ParseResult<TypeNode> {
        let start = self
            .expect_punct(Punctuation::LeftBrace, "expected `{`")?
            .span
            .start;
        let mut members = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            if self.eat_punct(Punctuation::Comma) || self.eat_punct(Punctuation::Semicolon) {
                continue;
            }

            members.push(self.parse_type_member()?);
            if !self.eat_punct(Punctuation::Comma)
                && !self.eat_punct(Punctuation::Semicolon)
                && !self.check_punct(Punctuation::RightBrace)
                && !self.current().line_break_before
            {
                return Err(self.error_current(
                    "expected `,`, `;`, or a line break after the object type member",
                ));
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBrace,
                "expected `}` after the object type",
            )?
            .span
            .end;
        Ok(TypeNode {
            span: Span::new(start, end),
            kind: TypeNodeKind::Object(TypeObject { members }),
        })
    }

    pub(super) fn parse_type_member(&mut self) -> ParseResult<TypeMember> {
        let start = self.current().span.start;

        if self.type_position != TypePosition::MatchPattern
            && (self.check_punct(Punctuation::LeftParen) || self.check_punct(Punctuation::Less))
        {
            let signature = self.parse_type_member_call_signature()?;
            return Ok(TypeMember {
                span: Span::new(start, signature.type_node.span.end),
                kind: TypeMemberKind::CallSignature(signature),
            });
        }

        let readonly = self.check_keyword(Keyword::Readonly)
            && !matches!(
                self.peek(1).kind,
                TokenKind::Punctuation(
                    Punctuation::Colon
                        | Punctuation::Question
                        | Punctuation::LeftParen
                        | Punctuation::Less
                )
            );
        if readonly {
            self.bump();
        }

        if self.looks_like_index_signature() {
            let signature = self.parse_index_signature(start, readonly)?;
            return Ok(TypeMember {
                span: signature.span,
                kind: TypeMemberKind::IndexSignature(signature),
            });
        }

        let accessor = matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Get | Keyword::Set)
        ) && matches!(
            self.peek(1).kind,
            TokenKind::Identifier | TokenKind::Keyword(_)
        ) && self.peek(2).kind == TokenKind::Punctuation(Punctuation::LeftParen);

        if accessor {
            if readonly {
                return Err(Diagnostic::error(
                    Span::new(start, self.current().span.end),
                    "`readonly` is only valid on object type properties",
                ));
            }
            let is_getter = self.check_keyword(Keyword::Get);
            self.bump();
            let name = self.parse_type_member_name()?;
            let parameters = self.parse_type_function_parameters()?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_member_type()?)
            } else {
                None
            };
            let end = return_type
                .as_ref()
                .map(|type_node| type_node.span.end)
                .unwrap_or(self.previous().span.end);
            let method = TypeMethodSignature {
                span: Span::new(start, end),
                name,
                optional: false,
                type_parameters: Vec::new(),
                parameters,
                return_type,
            };
            return Ok(TypeMember {
                span: method.span,
                kind: if is_getter {
                    TypeMemberKind::Getter(method)
                } else {
                    TypeMemberKind::Setter(method)
                },
            });
        }

        let name_is_new_keyword = self.check_keyword(Keyword::New);
        let name = self.parse_type_member_name()?;
        let optional = self.eat_punct(Punctuation::Question);
        let is_callable = (!name_is_new_keyword || optional)
            && (self.check_punct(Punctuation::Less) || self.check_punct(Punctuation::LeftParen));

        if is_callable {
            if readonly {
                return Err(Diagnostic::error(
                    Span::new(start, name.span().end),
                    "`readonly` is only valid on object type properties",
                ));
            }
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_type_function_parameters()?;
            self.expect_punct(
                Punctuation::Colon,
                "expected a return type for the object type method",
            )?;
            let return_type = self.parse_member_type()?;
            let method = TypeMethodSignature {
                span: Span::new(start, return_type.span.end),
                name,
                optional,
                type_parameters,
                parameters,
                return_type: Some(return_type),
            };
            return Ok(TypeMember {
                span: method.span,
                kind: TypeMemberKind::Method(method),
            });
        }

        self.expect_punct(
            Punctuation::Colon,
            "expected `:` after the object type property name",
        )?;
        let type_node = self.parse_member_type()?;
        let span = Span::new(start, type_node.span.end);
        Ok(TypeMember {
            span,
            kind: TypeMemberKind::Property(TypePropertySignature {
                span,
                readonly,
                name,
                optional,
                type_node,
            }),
        })
    }

    pub(super) fn parse_type_member_call_signature(&mut self) -> ParseResult<TypeFunction> {
        let type_parameters = self.parse_type_parameters()?;
        let parameters = self.parse_type_function_parameters()?;
        self.expect_punct(
            Punctuation::Colon,
            "expected a return type for the object type call signature",
        )?;
        let return_type = self.parse_member_type()?;
        Ok(TypeFunction {
            type_parameters,
            parameters,
            type_node: Box::new(return_type),
            is_construct: false,
        })
    }

    pub(super) fn parse_type_member_name(&mut self) -> ParseResult<TypeMemberName> {
        match self.current().kind {
            TokenKind::String => Ok(TypeMemberName::String(self.parse_string_literal()?)),
            TokenKind::Int | TokenKind::Float => {
                let token = self.bump();
                Ok(TypeMemberName::Number {
                    span: token.span,
                    text: token.text,
                })
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => Err(Diagnostic::error(
                self.current().span,
                "expected an object type member name",
            )),
            _ => Ok(TypeMemberName::Identifier(self.expect_word_identifier()?)),
        }
    }

    pub(super) fn parse_template_literal_type(&self, token: Token) -> ParseResult<TypeNode> {
        let raw = token.text;
        let raw_start = token.span.start + 1;
        let mut quasis = Vec::new();
        let mut types = Vec::new();
        let mut segment_start = 0usize;
        let mut index = 0usize;

        while index < raw.len() {
            if raw.as_bytes()[index] == b'$'
                && index + 1 < raw.len()
                && raw.as_bytes()[index + 1] == b'{'
                && !is_escaped(&raw, index)
            {
                quasis.push(TemplateQuasi {
                    span: Span::new(raw_start + segment_start, raw_start + index),
                    raw: raw[segment_start..index].to_owned(),
                });
                let type_start = index + 2;
                let type_end = find_template_expression_end(&raw, type_start).ok_or_else(|| {
                    Diagnostic::error(token.span, "unterminated template literal type")
                })?;
                types.push(
                    self.parse_embedded_type(&raw[type_start..type_end], raw_start + type_start)?,
                );
                index = type_end + 1;
                segment_start = index;
                continue;
            }
            index += 1;
        }

        quasis.push(TemplateQuasi {
            span: Span::new(raw_start + segment_start, raw_start + raw.len()),
            raw: raw[segment_start..].to_owned(),
        });
        Ok(TypeNode {
            span: token.span,
            kind: TypeNodeKind::TemplateLiteral(TemplateLiteralType { quasis, types }),
        })
    }

    pub(super) fn parse_embedded_type(&self, source: &str, offset: usize) -> ParseResult<TypeNode> {
        self.embedded_parser(source, offset)
            .parse_delimited(Parser::parse_type_node, false, || {
                "unexpected token in the template literal type".into()
            })
    }

    pub(super) fn parse_mapped_type(&mut self) -> ParseResult<TypeNode> {
        let start = self
            .expect_punct(Punctuation::LeftBrace, "expected `{`")?
            .span
            .start;
        let readonly = self.parse_mapped_readonly_modifier()?;
        self.expect_punct(Punctuation::LeftBracket, "expected `[` in the mapped type")?;
        let type_parameter = self.expect_identifier()?;
        self.expect_keyword(Keyword::In, "expected `in` in the mapped type")?;
        let constraint = Box::new(self.parse_type_node()?);
        let name_type = if self.eat_keyword(Keyword::As) {
            Some(Box::new(self.parse_type_node()?))
        } else {
            None
        };
        self.expect_punct(Punctuation::RightBracket, "expected `]` in the mapped type")?;
        let optional = self.parse_mapped_optional_modifier()?;
        self.expect_punct(Punctuation::Colon, "expected `:` in the mapped type")?;
        let value_type = Box::new(self.parse_type_node()?);
        let _ = self.eat_punct(Punctuation::Semicolon) || self.eat_punct(Punctuation::Comma);
        let end = self
            .expect_punct(
                Punctuation::RightBrace,
                "expected `}` after the mapped type",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Mapped(TypeMapped {
                type_parameter,
                constraint,
                name_type,
                value_type,
                optional,
                readonly,
            }),
        })
    }

    pub(super) fn parse_mapped_readonly_modifier(&mut self) -> ParseResult<TypeMappedModifier> {
        if self.eat_keyword(Keyword::Readonly) {
            return Ok(TypeMappedModifier::Add);
        }

        if self.check_punct(Punctuation::Plus) || self.check_punct(Punctuation::Minus) {
            let remove = self.check_punct(Punctuation::Minus);
            self.bump();
            if !self.eat_keyword(Keyword::Readonly) {
                return Err(self.error_current("expected `readonly` after a mapped type modifier"));
            }
            return Ok(if remove {
                TypeMappedModifier::Remove
            } else {
                TypeMappedModifier::Add
            });
        }

        Ok(TypeMappedModifier::Preserve)
    }

    pub(super) fn parse_mapped_optional_modifier(&mut self) -> ParseResult<TypeMappedModifier> {
        if self.eat_punct(Punctuation::Question) {
            return Ok(TypeMappedModifier::Add);
        }

        if self.check_punct(Punctuation::Plus) || self.check_punct(Punctuation::Minus) {
            let remove = self.check_punct(Punctuation::Minus);
            self.bump();
            self.expect_punct(
                Punctuation::Question,
                "expected `?` after a mapped type optionality modifier",
            )?;
            return Ok(if remove {
                TypeMappedModifier::Remove
            } else {
                TypeMappedModifier::Add
            });
        }

        Ok(TypeMappedModifier::Preserve)
    }

    pub(super) fn looks_like_mapped_type(&self) -> bool {
        let mut index = self.index;
        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::LeftBrace) {
            return false;
        }
        index += 1;

        if self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Plus)
            || self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Minus)
        {
            index += 1;
            if self.token_at(index).kind != TokenKind::Keyword(Keyword::Readonly) {
                return false;
            }
            index += 1;
        } else if self.token_at(index).kind == TokenKind::Keyword(Keyword::Readonly) {
            index += 1;
        }

        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::LeftBracket) {
            return false;
        }
        index += 1;
        if !matches!(
            self.token_at(index).kind,
            TokenKind::Identifier | TokenKind::Keyword(_)
        ) {
            return false;
        }
        index += 1;
        self.token_at(index).kind == TokenKind::Keyword(Keyword::In)
    }

    pub(super) fn parse_type_match(&mut self) -> ParseResult<TypeNode> {
        let start = self.bump().span.start;
        self.expect_punct(Punctuation::LeftParen, "expected `(` after `match`")?;
        let subject = Box::new(self.parse_type_node()?);
        self.expect_punct(Punctuation::RightParen, "expected `)` after the match type")?;
        self.expect_punct(Punctuation::LeftBrace, "expected `{` after `match (...)`")?;
        let mut arms = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            let arm_start = self.current().span.start;
            let pattern =
                self.with_type_position(TypePosition::MatchPattern, Self::parse_type_node)?;
            let guard = if self.eat_keyword(Keyword::If) {
                self.expect_punct(Punctuation::LeftParen, "expected `(` after `if`")?;
                let guard = self.parse_type_node()?;
                self.expect_punct(Punctuation::RightParen, "expected `)` after the guard")?;
                Some(guard)
            } else {
                None
            };
            self.expect_punct(Punctuation::Arrow, "expected `=>` in the type match")?;
            let body = if self.check_punct(Punctuation::LeftBrace) {
                TypeMatchArmBody::Block(self.parse_type_match_block()?)
            } else {
                TypeMatchArmBody::Type(self.parse_type_node()?)
            };
            let arm_end = match &body {
                TypeMatchArmBody::Type(type_node) => type_node.span.end,
                TypeMatchArmBody::Block(block) => block.span.end,
            };
            let arm_span = Span::new(arm_start, arm_end);
            arms.push(TypeMatchArm {
                span: arm_span,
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
            return Err(self.error_current("expected `,` or a line break after the type match arm"));
        }

        let end = self
            .expect_punct(Punctuation::RightBrace, "expected `}` after the type match")?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Match(TypeMatchExpression {
                span,
                subject,
                arms,
            }),
        })
    }

    pub(super) fn parse_type_match_block(&mut self) -> ParseResult<TypeMatchBlock> {
        let start = self
            .expect_punct(Punctuation::LeftBrace, "expected `{`")?
            .span
            .start;
        let mut statements = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            let statement_start = self.current().span.start;
            if self.eat_keyword(Keyword::Yield) {
                let type_node = self.parse_type_node()?;
                self.finish_member()?;
                let span = Span::new(statement_start, self.previous().span.end);
                statements.push(TypeMatchBlockStatement::Yield { span, type_node });
            } else if self.eat_keyword(Keyword::Return) {
                let type_node = self.parse_type_node()?;
                self.finish_member()?;
                let span = Span::new(statement_start, self.previous().span.end);
                statements.push(TypeMatchBlockStatement::Return { span, type_node });
            } else {
                let type_node = self.parse_type_node()?;
                let has_semicolon = self.check_punct(Punctuation::Semicolon);
                self.finish_member()?;
                let span = Span::new(statement_start, self.previous().span.end);
                statements.push(TypeMatchBlockStatement::Expression {
                    span,
                    type_node,
                    has_semicolon,
                });
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBrace,
                "expected `}` after the type match block",
            )?
            .span
            .end;
        Ok(TypeMatchBlock {
            span: Span::new(start, end),
            statements,
        })
    }

    pub(super) fn parse_type_query(&mut self) -> ParseResult<TypeNode> {
        let start = self
            .expect_keyword(Keyword::Typeof, "expected `typeof`")?
            .span
            .start;

        let operand = if self.eat_keyword(Keyword::Import) {
            self.expect_punct(Punctuation::LeftParen, "expected `(` after `import`")?;
            let source = self.parse_string_literal()?;
            self.expect_punct(
                Punctuation::RightParen,
                "expected `)` after the module path",
            )?;
            TypeQueryOperand::Import(source)
        } else {
            TypeQueryOperand::EntityName(self.parse_entity_name()?)
        };
        let span = Span::new(start, self.previous().span.end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::TypeQuery(TypeQuery { span, operand }),
        })
    }

    pub(super) fn parse_entity_name(&mut self) -> ParseResult<EntityName> {
        let mut segments = vec![self.expect_identifier()?];
        while self.eat_punct(Punctuation::Dot) {
            segments.push(self.expect_word_identifier()?);
        }
        let span = segments
            .first()
            .map(|segment| Span::new(segment.span.start, segments.last().unwrap().span.end))
            .expect("entity names have at least one segment");
        Ok(EntityName { span, segments })
    }

    pub(super) fn parse_type_arguments(&mut self) -> ParseResult<Vec<TypeNode>> {
        if !self.eat_punct(Punctuation::Less) {
            return Ok(Vec::new());
        }

        if self.check_punct(Punctuation::Greater) {
            return Err(self.error_current("type argument lists cannot be empty"));
        }

        let mut arguments = Vec::new();
        loop {
            arguments.push(self.parse_type_node()?);
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
            if self.check_punct(Punctuation::Greater) {
                break;
            }
        }

        self.expect_punct(Punctuation::Greater, "expected `>` after type arguments")?;
        Ok(arguments)
    }

    pub(super) fn parse_primary_type_arguments(&mut self) -> ParseResult<Vec<TypeNode>> {
        if self.stop_postfix_at_line_break
            && self.check_punct(Punctuation::Less)
            && self.current().line_break_before
            && self.looks_like_interface_member_signature_at(self.index)
        {
            return Ok(Vec::new());
        }

        self.parse_type_arguments()
    }

    pub(super) fn parse_tuple_type(&mut self) -> ParseResult<TypeNode> {
        let start = self
            .expect_punct(Punctuation::LeftBracket, "expected `[`")?
            .span
            .start;
        let mut elements = Vec::new();
        let mut saw_optional = false;
        let mut saw_rest = false;

        while !self.check_punct(Punctuation::RightBracket) && !self.at_eof() {
            let element_start = self.current().span.start;
            let is_rest = self.eat_punct(Punctuation::Ellipsis);
            if is_rest && saw_rest {
                return Err(Diagnostic::error(
                    Span::new(element_start, self.current().span.end),
                    "a tuple type can contain at most one rest element",
                ));
            }
            if is_rest {
                saw_rest = true;
            }
            let named_element = matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            ) && (self.peek(1).kind
                == TokenKind::Punctuation(Punctuation::Colon)
                || (self.peek(1).kind == TokenKind::Punctuation(Punctuation::Question)
                    && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Colon)));
            let (name, optional, type_node) = if named_element {
                let name = self.expect_word_identifier()?;
                let optional = self.eat_punct(Punctuation::Question);
                self.expect_punct(
                    Punctuation::Colon,
                    "expected `:` after the tuple element name",
                )?;
                let type_node = self.parse_type_node()?;
                (Some(name), optional, type_node)
            } else {
                let type_node = self.parse_type_node()?;
                let optional = self.eat_punct(Punctuation::Question);
                (None, optional, type_node)
            };
            let end = self.previous().span.end;
            let span = Span::new(element_start, end);
            if optional {
                saw_optional = true;
            } else if !is_rest && saw_optional {
                return Err(Diagnostic::error(
                    span,
                    "a required tuple element cannot follow an optional tuple element",
                ));
            }
            let mut element = if let Some(name) = name {
                TypeNode {
                    span,
                    kind: TypeNodeKind::NamedTupleElement {
                        name,
                        optional,
                        type_node: Box::new(type_node),
                    },
                }
            } else if optional {
                TypeNode {
                    span,
                    kind: TypeNodeKind::Optional(Box::new(type_node)),
                }
            } else {
                type_node
            };
            if is_rest {
                if optional {
                    return Err(Diagnostic::error(
                        span,
                        "a tuple rest element cannot be optional",
                    ));
                }
                element = TypeNode {
                    span,
                    kind: TypeNodeKind::Rest(Box::new(element)),
                };
            }
            elements.push(element);
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
            if saw_rest && !self.check_punct(Punctuation::RightBracket) {
                return Err(Diagnostic::error(
                    self.current().span,
                    "a tuple rest element must be the final element",
                ));
            }
        }

        let end = self
            .expect_punct(Punctuation::RightBracket, "expected `]` after tuple type")?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(TypeNode {
            span,
            kind: TypeNodeKind::Tuple(elements),
        })
    }

    pub(super) fn parse_string_literal(&mut self) -> ParseResult<StringLiteral> {
        let token = self.current().clone();
        if token.kind != TokenKind::String {
            return Err(Diagnostic::error(
                token.span,
                format!("expected a string literal, found `{}`", token.text),
            ));
        }
        self.bump();
        Ok(StringLiteral {
            span: token.span,
            value: token.text,
        })
    }
}
