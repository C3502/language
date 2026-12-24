//! Parser implementation: declaration, class-member, parameter and binding-pattern parsing.

use super::*;

impl Parser {
    pub(super) fn parse_declare_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Declare, "expected `declare`")?
            .span
            .start;

        if self.check_word("global") {
            self.bump();
            let body = self.parse_namespace_body()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::DeclareGlobal(DeclareGlobalDeclaration { span, body }),
            });
        }

        let starts_declaration = matches!(
            self.current().kind,
            TokenKind::Keyword(
                Keyword::Function
                    | Keyword::Class
                    | Keyword::Enum
                    | Keyword::Interface
                    | Keyword::Namespace
                    | Keyword::Annotation
                    | Keyword::Macro
                    | Keyword::Abstract
                    | Keyword::Let
                    | Keyword::Const
            )
        ) || (self.check_keyword(Keyword::Async)
            && matches!(
                self.peek(1).kind,
                TokenKind::Keyword(Keyword::Function | Keyword::Macro)
            )
            && !self.peek(1).line_break_before);
        if starts_declaration {
            let previous_ambient = self.in_ambient_declaration;
            self.in_ambient_declaration = true;
            let parsed = self.parse_statement();
            self.in_ambient_declaration = previous_ambient;
            let mut statement = parsed?;
            statement.span.start = start;
            match &mut statement.kind {
                StatementKind::Function(function) => function.span.start = start,
                StatementKind::Class(class) => class.span.start = start,
                StatementKind::Enum(declaration) => declaration.span.start = start,
                StatementKind::Interface(declaration) => declaration.span.start = start,
                StatementKind::Namespace(declaration) => declaration.span.start = start,
                StatementKind::Annotation(declaration) => declaration.span.start = start,
                StatementKind::Macro(declaration) => declaration.span.start = start,
                StatementKind::Variable(declaration) => declaration.span.start = start,
                _ => unreachable!("declare dispatch only accepts declaration statements"),
            }
            self.ambient_spans.push(statement.span);
            return Ok(statement);
        }

        Err(self.error_current("expected a declaration after `declare`"))
    }

    pub(super) fn parse_namespace_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Namespace, "expected `namespace`")?
            .span
            .start;
        let name = self.parse_entity_name()?;
        let body = self.parse_namespace_body()?;
        let span = Span::new(start, self.previous().span.end);

        Ok(Statement {
            span,
            kind: StatementKind::Namespace(NamespaceDeclaration {
                span,
                annotations: Vec::new(),
                name,
                body,
            }),
        })
    }

    pub(super) fn parse_namespace_body(&mut self) -> ParseResult<Vec<Statement>> {
        self.expect_punct(Punctuation::LeftBrace, "expected `{` before namespace body")?;
        let mut statements = Vec::new();
        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            statements.push(self.parse_statement()?);
        }
        self.expect_punct(Punctuation::RightBrace, "expected `}` after namespace body")?;
        Ok(statements)
    }

    pub(super) fn parse_annotation_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Annotation, "expected `annotation`")?
            .span
            .start;
        let name = self.expect_identifier()?;
        self.expect_punct(
            Punctuation::LeftBrace,
            "expected `{` before annotation body",
        )?;
        let mut constructor = None;

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            if self.eat_keyword(Keyword::Constructor) {
                let constructor_start = self.previous().span.start;
                if constructor.is_some() {
                    return Err(Diagnostic::error(
                        Span::new(constructor_start, self.previous().span.end),
                        "annotation declarations may contain at most one constructor",
                    ));
                }
                let parameters = self.parse_parameters(ParameterContext::AnnotationConstructor)?;
                self.require_ambient_parameter_types(&parameters, "constructor")?;
                let body = if self.in_ambient_declaration {
                    if self.check_punct(Punctuation::LeftBrace) {
                        return Err(Diagnostic::error_with_code(
                            self.current().span,
                            "declaration-context-implementation",
                            "declaration contexts cannot contain implementation bodies",
                        ));
                    }
                    self.finish_member()?;
                    BlockStatement {
                        span: Span::empty(self.previous().span.end),
                        statements: Vec::new(),
                    }
                } else {
                    self.parse_block()?
                };
                if !body.statements.is_empty() {
                    return Err(Diagnostic::error(
                        body.span,
                        "annotation constructors must have an empty body",
                    ));
                }
                let constructor_span = Span::new(constructor_start, body.span.end);
                constructor = Some(AnnotationConstructorDeclaration {
                    span: constructor_span,
                    parameters,
                    body,
                });
            } else {
                return Err(
                    self.error_current("annotation declarations may only contain a constructor")
                );
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBrace,
                "expected `}` after annotation body",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Statement {
            span,
            kind: StatementKind::Annotation(AnnotationDeclaration {
                span,
                annotations: Vec::new(),
                name,
                constructor,
            }),
        })
    }

    pub(super) fn parse_macro_statement(&mut self, is_async: bool) -> ParseResult<Statement> {
        let start = if is_async {
            self.expect_keyword(Keyword::Async, "expected `async`")?
                .span
                .start
        } else {
            self.current().span.start
        };
        self.expect_keyword(Keyword::Macro, "expected `macro`")?;
        let name = self.expect_identifier()?;
        let type_parameters = self.parse_type_parameters()?;
        let parameters = self.parse_parameter_list()?;
        let parameter_list_end = self.previous().span.end;
        let return_type = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_type_node()?)
        } else {
            None
        };
        let body = if self.check_punct(Punctuation::LeftBrace) {
            if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    self.current().span,
                    "declaration-context-implementation",
                    "declaration contexts cannot contain implementation bodies",
                ));
            }
            if return_type.is_some() {
                self.parse_block_with_return_type(return_type.as_ref())?
            } else {
                let category = self
                    .quote_types
                    .macro_target_category(&parameters, &type_parameters);
                self.with_return_context(ReturnContext::InferredMacro(category), Self::parse_block)?
            }
        } else if self.in_ambient_declaration {
            let empty = BlockStatement {
                span: Span::empty(self.current().span.start),
                statements: Vec::new(),
            };
            self.finish_statement()?;
            empty
        } else {
            self.parse_block()?
        };
        let span = Span::new(start, self.previous().span.end);

        Ok(Statement {
            span,
            kind: StatementKind::Macro(MacroDeclaration {
                span,
                annotations: Vec::new(),
                name,
                is_async,
                type_parameters,
                parameters,
                parameter_list_end,
                return_type,
                body,
            }),
        })
    }

    pub(super) fn parse_import_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Import, "expected `import`")?
            .span
            .start;
        let is_type_only = self.check_keyword(Keyword::Type)
            && !matches!(
                self.peek(1).kind,
                TokenKind::Keyword(Keyword::From)
                    | TokenKind::Punctuation(Punctuation::Comma)
                    | TokenKind::String
            );
        if is_type_only {
            self.bump();
        }

        if self.check(TokenKind::String) {
            let source = self.parse_string_literal()?;
            self.finish_statement()?;
            return Ok(Statement {
                span: Span::new(start, self.previous().span.end),
                kind: StatementKind::Import(ImportDeclaration {
                    span: Span::new(start, self.previous().span.end),
                    annotations: Vec::new(),
                    is_type_only,
                    default_import: None,
                    namespace_import: None,
                    named_imports: Vec::new(),
                    source,
                }),
            });
        }

        let mut default_import = None;
        let mut namespace_import = None;
        let mut named_imports = Vec::new();

        if self.starts_identifier() {
            default_import = Some(self.expect_binding_identifier()?);
            if self.eat_punct(Punctuation::Comma) {
                if !self.check_punct(Punctuation::Star) && !self.check_punct(Punctuation::LeftBrace)
                {
                    return Err(self
                        .error_current("expected a namespace import or named imports after `,`"));
                }
            } else if !self.check_keyword(Keyword::From) {
                return Err(self.error_current("expected `from` after the default import"));
            }
        }

        if self.eat_punct(Punctuation::Star) {
            self.expect_keyword(Keyword::As, "expected `as` after `*`")?;
            namespace_import = Some(self.expect_binding_identifier()?);
        } else if self.check_punct(Punctuation::LeftBrace) {
            named_imports = self.parse_import_specifiers()?;
        } else if default_import.is_none() {
            return Err(
                self.error_current("expected a default import, namespace import, or named imports")
            );
        }

        self.expect_keyword(Keyword::From, "expected `from` in import declaration")?;
        let source = self.parse_string_literal()?;
        self.finish_statement()?;

        if is_type_only
            && default_import.is_some()
            && (namespace_import.is_some() || !named_imports.is_empty())
        {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "a type-only import can specify a default import or named bindings, but not both",
            ));
        }

        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::Import(ImportDeclaration {
                span,
                annotations: Vec::new(),
                is_type_only,
                default_import,
                namespace_import,
                named_imports,
                source,
            }),
        })
    }

    pub(super) fn parse_import_specifiers(&mut self) -> ParseResult<Vec<ImportSpecifier>> {
        self.expect_punct(Punctuation::LeftBrace, "expected `{`")?;
        let mut specifiers = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            let start = self.current().span.start;
            let is_type_only = self.is_type_only_specifier();
            let imported = self.parse_module_export_name(true)?;
            let local = if self.eat_keyword(Keyword::As) {
                Some(self.expect_binding_identifier()?)
            } else {
                None
            };
            if local.is_none() {
                if imported.as_identifier().is_none() {
                    return Err(Diagnostic::error(
                        imported.span(),
                        "a string module export name requires an `as` binding",
                    ));
                }
                if imported
                    .as_identifier()
                    .is_some_and(|identifier| is_forbidden_binding_name(&identifier.name))
                {
                    return Err(Diagnostic::error(
                        imported.span(),
                        "an unaliased import must bind a valid identifier",
                    ));
                }
            }
            let end = self.previous().span.end;

            specifiers.push(ImportSpecifier {
                span: Span::new(start, end),
                is_type_only,
                imported,
                local,
            });

            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.expect_punct(
            Punctuation::RightBrace,
            "expected `}` after import specifiers",
        )?;
        Ok(specifiers)
    }

    pub(super) fn parse_export_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Export, "expected `export`")?
            .span
            .start;

        if self.eat_keyword(Keyword::Default) {
            let statement = if self.check_keyword(Keyword::Function)
                || (self.check_keyword(Keyword::Async)
                    && self.peek(1).kind == TokenKind::Keyword(Keyword::Function)
                    && !self.peek(1).line_break_before)
            {
                Some(self.parse_function_statement(true)?)
            } else if self.check_keyword(Keyword::Class) || self.check_keyword(Keyword::Abstract) {
                Some(self.parse_class_statement(true)?)
            } else if self.check_keyword(Keyword::Macro) {
                Some(self.parse_macro_statement(false)?)
            } else if self.check_keyword(Keyword::Async)
                && self.peek(1).kind == TokenKind::Keyword(Keyword::Macro)
                && !self.peek(1).line_break_before
            {
                Some(self.parse_macro_statement(true)?)
            } else {
                None
            };

            if let Some(statement) = statement {
                let span = Span::new(start, statement.span.end);
                return Ok(Statement {
                    span,
                    kind: StatementKind::Export(ExportDeclaration {
                        span,
                        kind: ExportKind::DefaultDeclaration(Box::new(statement)),
                    }),
                });
            }

            let expression = self.parse_expression()?;
            self.finish_statement()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::Export(ExportDeclaration {
                    span,
                    kind: ExportKind::DefaultExpression(expression),
                }),
            });
        }

        let is_type_only = if self.check_keyword(Keyword::Type)
            && (self.peek(1).kind == TokenKind::Punctuation(Punctuation::LeftBrace)
                || self.peek(1).kind == TokenKind::Punctuation(Punctuation::Star))
        {
            self.bump();
            true
        } else {
            false
        };

        if self.check_keyword(Keyword::Declare) {
            let statement = self.parse_statement()?;
            let span = Span::new(start, statement.span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::Export(ExportDeclaration {
                    span,
                    kind: ExportKind::Declaration(Box::new(statement)),
                }),
            });
        }

        if self.eat_punct(Punctuation::Star) {
            let namespace = if self.eat_keyword(Keyword::As) {
                Some(self.parse_module_export_name(true)?)
            } else {
                None
            };
            self.expect_keyword(Keyword::From, "expected `from` after `*`")?;
            let source = self.parse_string_literal()?;
            self.finish_statement()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::Export(ExportDeclaration {
                    span,
                    kind: ExportKind::All {
                        is_type_only,
                        namespace,
                        source,
                    },
                }),
            });
        }

        if self.check_punct(Punctuation::LeftBrace) {
            let specifiers = self.parse_export_specifiers()?;
            let source = if self.eat_keyword(Keyword::From) {
                Some(self.parse_string_literal()?)
            } else {
                None
            };
            if source.is_none() {
                if let Some(specifier) = specifiers
                    .iter()
                    .find(|specifier| specifier.local.as_identifier().is_none())
                {
                    return Err(Diagnostic::error(
                        specifier.local.span(),
                        "a string module export name requires a `from` clause",
                    ));
                }
            }
            self.finish_statement()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::Export(ExportDeclaration {
                    span,
                    kind: ExportKind::Named {
                        is_type_only,
                        specifiers,
                        source,
                    },
                }),
            });
        }

        if is_type_only {
            return Err(self.error_current("expected `{` or `*` after `export type`"));
        }

        if (self.check_keyword(Keyword::Type) && self.looks_like_type_alias_declaration())
            || matches!(
                self.current().kind,
                TokenKind::Keyword(
                    Keyword::Function
                        | Keyword::Class
                        | Keyword::Enum
                        | Keyword::Interface
                        | Keyword::Namespace
                        | Keyword::Annotation
                        | Keyword::Macro
                        | Keyword::Abstract
                        | Keyword::Let
                        | Keyword::Const
                )
            )
            || (self.check_keyword(Keyword::Async)
                && matches!(
                    self.peek(1).kind,
                    TokenKind::Keyword(Keyword::Function | Keyword::Macro)
                )
                && !self.peek(1).line_break_before)
        {
            let statement = self.parse_statement()?;
            let span = Span::new(start, statement.span.end);
            return Ok(Statement {
                span,
                kind: StatementKind::Export(ExportDeclaration {
                    span,
                    kind: ExportKind::Declaration(Box::new(statement)),
                }),
            });
        }

        Err(self.error_current("expected a declaration or export list after `export`"))
    }

    pub(super) fn parse_export_specifiers(&mut self) -> ParseResult<Vec<ExportSpecifier>> {
        self.expect_punct(Punctuation::LeftBrace, "expected `{`")?;
        let mut specifiers = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            let start = self.current().span.start;
            let is_type_only = self.is_type_only_specifier();
            let local = self.parse_module_export_name(true)?;
            let exported = if self.eat_keyword(Keyword::As) {
                Some(self.parse_module_export_name(true)?)
            } else {
                None
            };
            let end = self.previous().span.end;

            specifiers.push(ExportSpecifier {
                span: Span::new(start, end),
                is_type_only,
                local,
                exported,
            });

            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.expect_punct(
            Punctuation::RightBrace,
            "expected `}` after export specifiers",
        )?;
        Ok(specifiers)
    }

    pub(super) fn parse_function_statement(
        &mut self,
        allow_anonymous: bool,
    ) -> ParseResult<Statement> {
        let declaration = self.parse_function_declaration(allow_anonymous)?;
        let span = declaration.span;
        Ok(Statement {
            span,
            kind: StatementKind::Function(declaration),
        })
    }

    pub(super) fn parse_function_declaration(
        &mut self,
        allow_anonymous: bool,
    ) -> ParseResult<FunctionDeclaration> {
        let start = self.current().span.start;
        let is_async = self.eat_keyword(Keyword::Async);
        self.expect_keyword(Keyword::Function, "expected `function`")?;
        let is_generator = self.eat_punct(Punctuation::Star);
        let name = if self.starts_identifier() {
            self.expect_identifier()?
        } else if allow_anonymous {
            self.anonymous_identifier()
        } else {
            return Err(Diagnostic::error(
                self.current().span,
                "function declarations require a name; only `export default` may be anonymous",
            ));
        };
        let type_parameters = self.parse_type_parameters()?;
        let parameters = self.parse_parameter_list()?;
        self.require_ambient_parameter_types(&parameters, "function")?;
        let return_type = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_type_node()?)
        } else {
            None
        };
        self.require_ambient_return_type(return_type.as_ref(), name.span, "function")?;
        let body = if self.check_punct(Punctuation::LeftBrace) {
            if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    self.current().span,
                    "declaration-context-implementation",
                    "declaration contexts cannot contain implementation bodies",
                ));
            }
            self.parse_block_with_return_type(return_type.as_ref())?
        } else if self.in_ambient_declaration {
            let empty = BlockStatement {
                span: Span::empty(self.current().span.start),
                statements: Vec::new(),
            };
            self.finish_statement()?;
            empty
        } else {
            self.parse_block()?
        };
        let span = Span::new(start, self.previous().span.end);

        Ok(FunctionDeclaration {
            span,
            annotations: Vec::new(),
            name,
            type_parameters,
            parameters,
            return_type,
            body,
            is_async,
            is_generator,
        })
    }

    pub(super) fn parse_class_statement(
        &mut self,
        allow_anonymous: bool,
    ) -> ParseResult<Statement> {
        let start = self.current().span.start;
        let is_abstract = self.eat_keyword(Keyword::Abstract);
        self.expect_keyword(Keyword::Class, "expected `class`")?;
        let name = if self.starts_identifier() {
            self.expect_identifier()?
        } else if allow_anonymous {
            self.anonymous_identifier()
        } else {
            return Err(Diagnostic::error(
                self.current().span,
                "class declarations require a name; only `export default` may be anonymous",
            ));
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
        Ok(Statement {
            span,
            kind: StatementKind::Class(ClassDeclaration {
                span,
                annotations: Vec::new(),
                name,
                is_abstract,
                type_parameters,
                extends,
                implements,
                members,
            }),
        })
    }

    pub(super) fn parse_class_heritage(&mut self) -> ParseResult<ClassHeritage> {
        let saved_index = self.index;
        if let Ok(type_node) = self.parse_type_node() {
            if self.check_punct(Punctuation::LeftBrace) || self.check_keyword(Keyword::Implements) {
                return Ok(ClassHeritage::Type(type_node));
            }
        }
        self.index = saved_index;
        let previous_suppression = self.suppress_trailing_closure;
        self.suppress_trailing_closure = true;
        let expression = self.parse_expression();
        self.suppress_trailing_closure = previous_suppression;
        Ok(ClassHeritage::Expression(expression?))
    }

    pub(super) fn parse_class_body(&mut self) -> ParseResult<(Vec<ClassMember>, usize)> {
        self.expect_punct(Punctuation::LeftBrace, "expected `{` before class body")?;
        let mut members = Vec::new();
        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            if self.eat_punct(Punctuation::Semicolon) {
                continue;
            }
            members.push(self.parse_class_member()?);
        }
        let end = self
            .expect_punct(Punctuation::RightBrace, "expected `}` after class body")?
            .span
            .end;
        Ok((members, end))
    }

    pub(super) fn with_type_position<T>(
        &mut self,
        position: TypePosition,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        let previous = self.type_position;
        self.type_position = position;
        let result = parse(self);
        self.type_position = previous;
        result
    }

    pub(super) fn parse_interface_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Interface, "expected `interface`")?
            .span
            .start;
        let name = self.expect_identifier()?;
        let type_parameters = self.parse_type_parameters()?;
        let mut extends = Vec::new();

        if self.eat_keyword(Keyword::Extends) {
            loop {
                extends.push(self.parse_type_node()?);
                if !self.eat_punct(Punctuation::Comma) {
                    break;
                }
            }
        }

        self.expect_punct(Punctuation::LeftBrace, "expected `{` before interface body")?;
        let mut members = Vec::new();
        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            if self.eat_punct(Punctuation::Semicolon) {
                continue;
            }
            members.push(self.parse_interface_member(true)?);
        }
        let end = self
            .expect_punct(Punctuation::RightBrace, "expected `}` after interface body")?
            .span
            .end;
        let span = Span::new(start, end);

        Ok(Statement {
            span,
            kind: StatementKind::Interface(InterfaceDeclaration {
                span,
                annotations: Vec::new(),
                name,
                type_parameters,
                extends,
                members,
            }),
        })
    }

    pub(super) fn parse_type_alias_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Type, "expected `type`")?
            .span
            .start;
        let name = self.expect_identifier()?;
        let type_parameters = self.parse_type_parameters()?;
        let (return_type, body, needs_terminator) = if self.eat_punct(Punctuation::Assign) {
            let type_node = self.parse_type_node()?;
            self.reject_object_type_alias(type_node.span, &type_node.kind)?;
            (None, TypeAliasBody::Alias(type_node), true)
        } else if self.eat_punct(Punctuation::Colon) {
            let return_type = self.parse_type_node()?;
            if self.check_punct(Punctuation::Assign) {
                return Err(Diagnostic::error(
                    self.current().span,
                    "a plain type alias cannot declare a return type constraint; use a type computation block",
                ));
            }
            (
                Some(return_type),
                TypeAliasBody::Computation(self.parse_type_computation_block()?),
                false,
            )
        } else if self.check_punct(Punctuation::LeftBrace) {
            (
                None,
                TypeAliasBody::Computation(self.parse_type_computation_block()?),
                false,
            )
        } else {
            return Err(self.error_current("expected `=`, `:`, or `{` in the type declaration"));
        };
        if needs_terminator {
            self.finish_statement()?;
        }
        let span = Span::new(start, self.previous().span.end);
        Ok(Statement {
            span,
            kind: StatementKind::TypeAlias(TypeAliasDeclaration {
                span,
                annotations: Vec::new(),
                name,
                type_parameters,
                return_type,
                body,
            }),
        })
    }

    pub(super) fn parse_single_interface_member(&mut self) -> ParseResult<InterfaceMember> {
        self.with_type_position(TypePosition::Interface, |parser| {
            parser.parse_interface_member(false)
        })
    }

    pub(super) fn parse_interface_member(
        &mut self,
        allow_spread: bool,
    ) -> ParseResult<InterfaceMember> {
        let start = self.current().span.start;
        let annotations = self.parse_annotations()?;
        if self.is_quote_member_placeholder(allow_spread) {
            let token = self.bump();
            self.finish_member()?;
            let span = token.span;
            if let Some(is_list_position) = self.quote_spread_positions.get_mut(&span) {
                *is_list_position = true;
            }
            return Ok(InterfaceMember {
                span,
                annotations,
                kind: InterfaceMemberKind::Field(InterfaceFieldDeclaration {
                    span,
                    modifiers: MemberModifiers::default(),
                    name: MemberName::Identifier(Identifier::new(span, token.text)),
                    optional: false,
                    type_node: TypeNode {
                        span,
                        kind: TypeNodeKind::Named {
                            name: Identifier::new(span, "unknown"),
                            arguments: Vec::new(),
                        },
                    },
                }),
            });
        }
        let is_default = if self.looks_like_default_interface_modifier() {
            let token = self.bump();
            if !self.kind.is_declaration() {
                return Err(Diagnostic::error(
                    token.span,
                    "interface `default` modifier is only valid in declaration files",
                ));
            }
            true
        } else {
            false
        };
        let is_async = if self.looks_like_async_member_modifier() {
            self.bump();
            true
        } else {
            false
        };
        let is_generator = self.eat_punct(Punctuation::Star);

        if self.check_punct(Punctuation::LeftParen) || self.check_punct(Punctuation::Less) {
            if is_default {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "the `default` modifier is only valid on interface methods and accessors",
                ));
            }
            if is_async || is_generator {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "async and generator markers require an interface method body",
                ));
            }
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_parameter_list()?;
            self.require_ambient_parameter_types(&parameters, "call signature")?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                self.parse_member_type()?
            } else if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    self.current().span,
                    "declaration-context-type-required",
                    "a call signature requires an explicit return type",
                ));
            } else {
                return Err(self.error_current("expected a return type for the call signature"));
            };
            self.finish_member()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(InterfaceMember {
                span,
                annotations,
                kind: InterfaceMemberKind::CallSignature(InterfaceCallSignature {
                    span,
                    type_parameters,
                    parameters,
                    return_type,
                }),
            });
        }

        if self.check_keyword(Keyword::New)
            && matches!(
                self.peek(1).kind,
                TokenKind::Punctuation(Punctuation::Less | Punctuation::LeftParen)
            )
        {
            if is_default {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "the `default` modifier is only valid on interface methods and accessors",
                ));
            }
            if is_async || is_generator {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "async and generator markers require an interface method body",
                ));
            }
            let construct_start = self.bump().span.start;
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_parameter_list()?;
            self.require_ambient_parameter_types(&parameters, "construct signature")?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                self.parse_member_type()?
            } else if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    self.current().span,
                    "declaration-context-type-required",
                    "a construct signature requires an explicit return type",
                ));
            } else {
                return Err(
                    self.error_current("expected a return type for the construct signature")
                );
            };
            self.finish_member()?;
            let span = Span::new(construct_start, self.previous().span.end);
            return Ok(InterfaceMember {
                span,
                annotations,
                kind: InterfaceMemberKind::ConstructSignature(InterfaceCallSignature {
                    span,
                    type_parameters,
                    parameters,
                    return_type,
                }),
            });
        }

        let modifiers = self.parse_member_modifiers()?;
        if modifiers.access.is_some() || modifiers.is_static || modifiers.is_abstract {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "interface members cannot use access, static, or abstract modifiers",
            ));
        }
        if modifiers.is_override {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "interface members cannot use the `override` modifier",
            ));
        }

        if self.looks_like_index_signature() {
            if is_default {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "the `default` modifier is only valid on interface methods and accessors",
                ));
            }
            let mut signature = self.parse_index_signature(start, modifiers.is_readonly)?;
            self.finish_member()?;
            signature.span = Span::new(start, self.previous().span.end);
            return Ok(InterfaceMember {
                span: signature.span,
                annotations,
                kind: InterfaceMemberKind::IndexSignature(signature),
            });
        }

        if self.looks_like_interface_accessor() {
            if is_generator {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "interface accessors cannot be generators",
                ));
            }
            if modifiers.is_readonly {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "`readonly` is only valid on interface fields",
                ));
            }
            let accessor_keyword = self.bump();
            let name = self.parse_member_name()?;
            let parameters = self.parse_parameter_list()?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_member_type()?)
            } else {
                None
            };
            self.require_ambient_parameter_types(&parameters, "accessor")?;
            if accessor_keyword.kind == TokenKind::Keyword(Keyword::Get) {
                self.require_ambient_return_type(return_type.as_ref(), name.span(), "getter")?;
            }
            let body = if self.check_punct(Punctuation::LeftBrace) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.current().span,
                        "declaration-context-implementation",
                        "declaration contexts cannot contain interface default implementations",
                    ));
                }
                Some(self.parse_block_with_return_type(return_type.as_ref())?)
            } else {
                self.finish_member()?;
                None
            };
            if let Some(body) = &body {
                return Err(Diagnostic::error(
                    body.span,
                    "interface accessors cannot have a default implementation",
                ));
            }
            let end = body
                .as_ref()
                .map(|block| block.span.end)
                .unwrap_or(self.previous().span.end);
            let span = Span::new(start, end);
            let method = InterfaceMethodDeclaration {
                span,
                name,
                optional: false,
                type_parameters: Vec::new(),
                parameters,
                return_type,
                body,
                is_default,
                is_async,
                is_generator: false,
            };
            let kind = if accessor_keyword.kind == TokenKind::Keyword(Keyword::Get) {
                InterfaceMemberKind::Getter(method)
            } else {
                InterfaceMemberKind::Setter(method)
            };
            return Ok(InterfaceMember {
                span,
                annotations,
                kind,
            });
        }

        let name = self.parse_member_name()?;
        let optional = self.eat_punct(Punctuation::Question);
        let is_callable =
            self.check_punct(Punctuation::Less) || self.check_punct(Punctuation::LeftParen);

        if is_callable {
            if modifiers.is_readonly {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "`readonly` is only valid on interface fields",
                ));
            }
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_parameter_list()?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_member_type()?)
            } else {
                None
            };
            self.require_ambient_parameter_types(&parameters, "method")?;
            self.require_ambient_return_type(return_type.as_ref(), name.span(), "method")?;
            let body = if self.check_punct(Punctuation::LeftBrace) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.current().span,
                        "declaration-context-implementation",
                        "declaration contexts cannot contain interface default implementations",
                    ));
                }
                Some(self.parse_block_with_return_type(return_type.as_ref())?)
            } else {
                self.finish_member()?;
                None
            };
            if (is_async || is_generator) && body.is_none() && !self.in_ambient_declaration {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "async and generator markers require an interface method body",
                ));
            }
            let end = body
                .as_ref()
                .map(|block| block.span.end)
                .unwrap_or(self.previous().span.end);
            let span = Span::new(start, end);
            return Ok(InterfaceMember {
                span,
                annotations,
                kind: InterfaceMemberKind::Method(InterfaceMethodDeclaration {
                    span,
                    name,
                    optional,
                    type_parameters,
                    parameters,
                    return_type,
                    body,
                    is_default,
                    is_async,
                    is_generator,
                }),
            });
        }

        if is_default {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "the `default` modifier is only valid on interface methods and accessors",
            ));
        }
        if is_async || is_generator {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "async and generator markers require an interface method body",
            ));
        }

        self.expect_punct(
            Punctuation::Colon,
            "expected `:` after the interface field name",
        )?;
        let type_node = self.parse_member_type()?;
        self.finish_member()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(InterfaceMember {
            span,
            annotations,
            kind: InterfaceMemberKind::Field(InterfaceFieldDeclaration {
                span,
                modifiers,
                name,
                optional,
                type_node,
            }),
        })
    }

    pub(super) fn finish_member(&mut self) -> ParseResult<()> {
        if self.eat_punct(Punctuation::Semicolon) || self.eat_punct(Punctuation::Comma) {
            return Ok(());
        }
        if self.at_eof()
            || self.check_punct(Punctuation::RightBrace)
            || self.current().line_break_before
        {
            return Ok(());
        }
        Err(self.error_current("expected `;` or a line break after the member"))
    }

    pub(super) fn is_quote_member_placeholder(&self, allow_spread: bool) -> bool {
        let span = self.current().span;
        let is_placeholder = self.quote_member_placeholders.contains(&span)
            || (allow_spread && self.quote_spread_positions.contains_key(&span));
        if !is_placeholder {
            return false;
        }
        let next = self.peek(1);
        next.line_break_before
            || matches!(
                next.kind,
                TokenKind::Punctuation(
                    Punctuation::RightBrace | Punctuation::Semicolon | Punctuation::Comma
                ) | TokenKind::Eof
            )
    }

    pub(super) fn parse_type_alias_declaration(
        &mut self,
        start: usize,
    ) -> ParseResult<TypeAliasDeclaration> {
        self.expect_keyword(Keyword::Type, "expected `type`")?;
        let name = self.expect_identifier()?;
        let type_parameters = self.parse_type_parameters()?;
        if self.check_punct(Punctuation::Colon) || self.check_punct(Punctuation::LeftBrace) {
            return Err(Diagnostic::error(
                self.current().span,
                "nested type computation blocks are not allowed inside a type computation block",
            ));
        }
        self.expect_punct(Punctuation::Assign, "expected `=` in the type alias")?;
        let type_node = self.parse_type_node()?;
        self.reject_object_type_alias(type_node.span, &type_node.kind)?;
        self.finish_member()?;
        let span = Span::new(start, self.previous().span.end);
        Ok(TypeAliasDeclaration {
            span,
            annotations: Vec::new(),
            name,
            type_parameters,
            return_type: None,
            body: TypeAliasBody::Alias(type_node),
        })
    }

    pub(super) fn reject_object_type_alias(
        &self,
        span: Span,
        kind: &TypeNodeKind,
    ) -> ParseResult<()> {
        let mut kind = kind;
        loop {
            match kind {
                TypeNodeKind::Object(_) => {
                    return Err(Diagnostic::error(
                        span,
                        "object type literals cannot be used as type aliases; use an interface declaration",
                    ));
                }
                TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
                    kind = &inner.kind;
                }
                _ => return Ok(()),
            }
        }
    }

    pub(super) fn parse_type_computation_if_statement(
        &mut self,
    ) -> ParseResult<TypeComputationIfStatement> {
        let start = self
            .expect_keyword(Keyword::If, "expected `if`")?
            .span
            .start;
        self.expect_punct(
            Punctuation::LeftParen,
            "expected `(` after `if` in the type computation block",
        )?;
        let condition = self.parse_type_node()?;
        self.expect_punct(
            Punctuation::RightParen,
            "expected `)` after the type-level condition",
        )?;
        let then_branch = self.parse_type_computation_block()?;
        let else_branch = if self.eat_keyword(Keyword::Else) {
            if self.check_punct(Punctuation::LeftBrace) {
                Some(Box::new(TypeComputationStatement::Block(
                    self.parse_type_computation_block()?,
                )))
            } else if self.looks_like_type_computation_if() {
                Some(Box::new(TypeComputationStatement::If(
                    self.parse_type_computation_if_statement()?,
                )))
            } else {
                return Err(self.error_current(
                    "expected `{` or `if` after `else` in the type computation block",
                ));
            }
        } else {
            None
        };
        let end = else_branch
            .as_ref()
            .map_or(then_branch.span.end, |branch| branch.span().end);
        Ok(TypeComputationIfStatement {
            span: Span::new(start, end),
            condition,
            then_branch,
            else_branch,
        })
    }

    pub(super) fn parse_type_computation_block(&mut self) -> ParseResult<TypeComputationBlock> {
        let start = self
            .expect_punct(
                Punctuation::LeftBrace,
                "expected `{` in the type computation block",
            )?
            .span
            .start;
        let mut statements = Vec::new();

        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            if self.eat_punct(Punctuation::Semicolon) {
                continue;
            }
            statements.push(self.parse_type_computation_statement()?);
        }

        let end = self
            .expect_punct(
                Punctuation::RightBrace,
                "expected `}` after the type computation block",
            )?
            .span
            .end;
        Ok(TypeComputationBlock {
            span: Span::new(start, end),
            statements,
        })
    }

    pub(super) fn parse_type_computation_statement(
        &mut self,
    ) -> ParseResult<TypeComputationStatement> {
        if self.looks_like_type_computation_if() {
            return Ok(TypeComputationStatement::If(
                self.parse_type_computation_if_statement()?,
            ));
        }
        if self.check_punct(Punctuation::LeftBrace) {
            return Ok(TypeComputationStatement::Block(
                self.parse_type_computation_block()?,
            ));
        }
        if self.check_keyword(Keyword::Return) {
            let start = self.bump().span.start;
            let type_node = self.parse_member_type()?;
            self.finish_member()?;
            let span = Span::new(start, self.previous().span.end);
            return Ok(TypeComputationStatement::Return(TypeReturnDeclaration {
                span,
                type_node,
            }));
        }
        if self.looks_like_type_alias_declaration() {
            let start = self.current().span.start;
            return Ok(TypeComputationStatement::TypeAlias(
                self.parse_type_alias_declaration(start)?,
            ));
        }

        Err(self.error_current(
            "expected `type`, `return`, `if`, or a block in the type computation block",
        ))
    }

    pub(super) fn parse_enum_statement(&mut self) -> ParseResult<Statement> {
        let start = self
            .expect_keyword(Keyword::Enum, "expected `enum`")?
            .span
            .start;
        let name = self.expect_identifier()?;
        let type_parameters = self.parse_type_parameters()?;
        self.expect_punct(Punctuation::LeftBrace, "expected `{` before enum body")?;
        let mut members = Vec::new();
        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            members.push(self.parse_enum_member()?);
            if self.eat_punct(Punctuation::Comma) {
                continue;
            }
            if self.check_punct(Punctuation::RightBrace) || self.current().line_break_before {
                continue;
            }
            return Err(self.error_current("expected `,` or a line break after the enum member"));
        }

        let end = self
            .expect_punct(Punctuation::RightBrace, "expected `}` after enum body")?
            .span
            .end;
        let span = Span::new(start, end);
        if members.iter().any(|member| member.fields.is_some())
            && members.iter().any(|member| member.fields.is_none())
        {
            return Err(Diagnostic::error(
                span,
                "tagged enum members cannot be mixed with constant enum members in one declaration",
            ));
        }
        Ok(Statement {
            span,
            kind: StatementKind::Enum(EnumDeclaration {
                span,
                annotations: Vec::new(),
                name,
                type_parameters,
                members,
            }),
        })
    }

    pub(super) fn parse_enum_member(&mut self) -> ParseResult<EnumMember> {
        let start = self.current().span.start;
        let name = self.expect_word_identifier()?;
        let mut fields = None;
        let mut initializer = None;
        if self.eat_punct(Punctuation::Assign) {
            initializer = Some(self.parse_expression()?);
        } else if !self.current().line_break_before && self.eat_punct(Punctuation::LeftParen) {
            let mut payload = Vec::new();
            while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
                let name = self.expect_word_identifier()?;
                self.expect_punct(
                    Punctuation::Colon,
                    "expected `:` after the enum member field name",
                )?;
                let type_node = self.parse_type_node()?;
                payload.push(EnumMemberField {
                    span: name.span.cover(type_node.span),
                    name,
                    type_node,
                });
                if !self.eat_punct(Punctuation::Comma) {
                    break;
                }
            }
            self.expect_punct(
                Punctuation::RightParen,
                "expected `)` after the enum member fields",
            )?;
            if self.check_punct(Punctuation::Assign) {
                return Err(self.error_current("a tagged enum member cannot have an initializer"));
            }
            fields = Some(payload);
        }
        Ok(EnumMember {
            span: Span::new(start, self.previous().span.end),
            name,
            fields,
            initializer,
        })
    }

    pub(super) fn parse_class_member(&mut self) -> ParseResult<ClassMember> {
        let start = self.current().span.start;
        let annotations = self.parse_annotations()?;
        if self.is_quote_member_placeholder(false) {
            let token = self.bump();
            self.finish_statement()?;
            let span = token.span;
            return Ok(ClassMember {
                span,
                annotations,
                kind: ClassMemberKind::Field(ClassFieldDeclaration {
                    span,
                    modifiers: MemberModifiers::default(),
                    name: MemberName::Identifier(Identifier::new(span, token.text)),
                    optional: false,
                    type_node: None,
                    initializer: None,
                }),
            });
        }
        let modifiers = self.parse_member_modifiers()?;

        if modifiers.is_static && self.check_punct(Punctuation::LeftBrace) {
            if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    Span::new(start, self.current().span.end),
                    "declaration-context-implementation",
                    "declaration contexts cannot contain static implementation blocks",
                ));
            }
            if modifiers.access.is_some()
                || modifiers.is_readonly
                || modifiers.is_abstract
                || modifiers.is_override
            {
                return Err(Diagnostic::error(
                    Span::new(start, self.current().span.end),
                    "a static block cannot have access, readonly, abstract, or override modifiers",
                ));
            }
            let body = self.parse_block()?;
            let span = Span::new(start, body.span.end);
            return Ok(ClassMember {
                span,
                annotations,
                kind: ClassMemberKind::StaticBlock(ClassStaticBlockDeclaration { span, body }),
            });
        }

        let is_async = if self.looks_like_async_member_modifier() {
            self.bump();
            true
        } else {
            false
        };
        let is_generator = self.eat_punct(Punctuation::Star);

        if self.looks_like_index_signature() {
            if is_async || is_generator {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "an index signature cannot be async or a generator",
                ));
            }
            if modifiers.access.is_some()
                || modifiers.is_static
                || modifiers.is_abstract
                || modifiers.is_override
            {
                return Err(Diagnostic::error(
                    Span::new(start, self.current().span.end),
                    "a class index signature cannot use access, static, abstract, or override modifiers",
                ));
            }
            let mut signature = self.parse_index_signature(start, modifiers.is_readonly)?;
            self.finish_statement()?;
            signature.span = Span::new(start, self.previous().span.end);
            return Ok(ClassMember {
                span: signature.span,
                annotations,
                kind: ClassMemberKind::IndexSignature(signature),
            });
        }

        if self.check_keyword(Keyword::Constructor) {
            let constructor_token = self.bump();
            if is_async || is_generator {
                return Err(Diagnostic::error(
                    constructor_token.span,
                    "constructors cannot be async or generators",
                ));
            }
            if modifiers.is_static || modifiers.is_abstract || modifiers.is_readonly {
                return Err(Diagnostic::error(
                    Span::new(start, constructor_token.span.end),
                    "constructors cannot be static, abstract, or readonly",
                ));
            }
            if modifiers.is_override {
                return Err(Diagnostic::error(
                    Span::new(start, constructor_token.span.end),
                    "constructors cannot use the `override` modifier",
                ));
            }
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_parameters(ParameterContext::ClassConstructor)?;
            self.require_ambient_parameter_types(&parameters, "constructor")?;
            let body = if self.check_punct(Punctuation::LeftBrace) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.current().span,
                        "declaration-context-implementation",
                        "declaration contexts cannot contain implementation bodies",
                    ));
                }
                self.parse_block()?
            } else if self.in_ambient_declaration {
                let empty = BlockStatement {
                    span: Span::empty(self.current().span.start),
                    statements: Vec::new(),
                };
                self.finish_statement()?;
                empty
            } else {
                self.parse_block()?
            };
            let span = Span::new(start, self.previous().span.end);
            return Ok(ClassMember {
                span,
                annotations,
                kind: ClassMemberKind::Constructor(ClassConstructorDeclaration {
                    span,
                    modifiers,
                    type_parameters,
                    parameters,
                    body,
                }),
            });
        }

        if self.looks_like_class_accessor() {
            let accessor_keyword = self.bump();
            if is_generator {
                return Err(Diagnostic::error(
                    Span::new(start, accessor_keyword.span.end),
                    "class accessors cannot be generators",
                ));
            }
            let name = self.parse_member_name()?;
            let parameters = self.parse_parameter_list()?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_member_type()?)
            } else {
                None
            };
            self.require_ambient_parameter_types(&parameters, "accessor")?;
            if accessor_keyword.kind == TokenKind::Keyword(Keyword::Get) {
                self.require_ambient_return_type(return_type.as_ref(), name.span(), "getter")?;
            }
            let body = if self.check_punct(Punctuation::LeftBrace) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.current().span,
                        "declaration-context-implementation",
                        "declaration contexts cannot contain implementation bodies",
                    ));
                }
                Some(self.parse_block_with_return_type(return_type.as_ref())?)
            } else if self.in_ambient_declaration || modifiers.is_abstract {
                self.finish_statement()?;
                None
            } else {
                return Err(self.error_current("expected an accessor body"));
            };
            let end = body
                .as_ref()
                .map(|block| block.span.end)
                .unwrap_or(self.previous().span.end);
            let span = Span::new(start, end);
            let accessor = ClassAccessorDeclaration {
                span,
                modifiers,
                name,
                parameters,
                return_type,
                body,
                is_async,
            };
            let kind = if accessor_keyword.kind == TokenKind::Keyword(Keyword::Get) {
                ClassMemberKind::Getter(accessor)
            } else {
                ClassMemberKind::Setter(accessor)
            };
            return Ok(ClassMember {
                span,
                annotations,
                kind,
            });
        }

        let name = self.parse_member_name()?;
        let optional = self.eat_punct(Punctuation::Question);

        if self.check_punct(Punctuation::Less) || self.check_punct(Punctuation::LeftParen) {
            if optional {
                return Err(Diagnostic::error(
                    Span::new(name.span().start, self.previous().span.end),
                    "class methods cannot be optional",
                ));
            }
            let type_parameters = self.parse_type_parameters()?;
            let parameters = self.parse_parameter_list()?;
            let return_type = if self.eat_punct(Punctuation::Colon) {
                Some(self.parse_member_type()?)
            } else {
                None
            };
            self.require_ambient_parameter_types(&parameters, "method")?;
            self.require_ambient_return_type(return_type.as_ref(), name.span(), "method")?;
            let body = if self.check_punct(Punctuation::LeftBrace) {
                if self.in_ambient_declaration {
                    return Err(Diagnostic::error_with_code(
                        self.current().span,
                        "declaration-context-implementation",
                        "declaration contexts cannot contain implementation bodies",
                    ));
                }
                self.parse_block_with_return_type(return_type.as_ref())?
            } else if self.in_ambient_declaration || modifiers.is_abstract {
                let empty = BlockStatement {
                    span: Span::empty(self.current().span.start),
                    statements: Vec::new(),
                };
                self.finish_statement()?;
                empty
            } else {
                return Err(self.error_current("expected a method body"));
            };
            let span = Span::new(start, self.previous().span.end);
            return Ok(ClassMember {
                span,
                annotations,
                kind: ClassMemberKind::Method(ClassMethodDeclaration {
                    span,
                    modifiers,
                    name,
                    type_parameters,
                    parameters,
                    return_type,
                    body,
                    is_async,
                    is_generator,
                }),
            });
        }

        if is_async || is_generator {
            return Err(Diagnostic::error(
                Span::new(start, name.span().end),
                "async and generator markers require a method body",
            ));
        }

        let type_node = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_member_type()?)
        } else {
            None
        };
        if self.in_ambient_declaration
            && type_node.is_none()
            && !self.check_punct(Punctuation::Assign)
        {
            return Err(Diagnostic::error_with_code(
                name.span(),
                "declaration-context-type-required",
                "a field declaration requires an explicit type",
            ));
        }
        let mut initializer = if self.eat_punct(Punctuation::Assign) {
            if self.in_ambient_declaration {
                return Err(Diagnostic::error_with_code(
                    self.previous().span,
                    "declaration-context-initializer",
                    "declaration contexts cannot contain field initializers",
                ));
            }
            Some(self.parse_expression()?)
        } else {
            None
        };
        if !self.defer_quote_validation {
            if let (Some(initializer), Some(type_node)) = (initializer.as_mut(), &type_node) {
                self.apply_quote_category(initializer, type_node)?;
            }
        }
        self.finish_statement()?;
        let span = Span::new(start, self.previous().span.end);

        Ok(ClassMember {
            span,
            annotations,
            kind: ClassMemberKind::Field(ClassFieldDeclaration {
                span,
                modifiers,
                name,
                optional,
                type_node,
                initializer,
            }),
        })
    }

    pub(super) fn parse_member_modifiers(&mut self) -> ParseResult<MemberModifiers> {
        let mut modifiers = MemberModifiers::default();

        loop {
            let access = match self.current().kind {
                TokenKind::Keyword(Keyword::Public) => Some(AccessModifier::Public),
                TokenKind::Keyword(Keyword::Private) => Some(AccessModifier::Private),
                TokenKind::Keyword(Keyword::Protected) => Some(AccessModifier::Protected),
                _ => None,
            };

            if let Some(access) = access {
                let token = self.bump();
                if modifiers.access.replace(access).is_some() {
                    return Err(Diagnostic::error(token.span, "duplicate access modifier"));
                }
            } else if self.check_keyword(Keyword::Static) {
                let token = self.bump();
                if modifiers.is_static {
                    return Err(Diagnostic::error(token.span, "duplicate `static` modifier"));
                }
                modifiers.is_static = true;
            } else if self.check_keyword(Keyword::Readonly) {
                let token = self.bump();
                if modifiers.is_readonly {
                    return Err(Diagnostic::error(
                        token.span,
                        "duplicate `readonly` modifier",
                    ));
                }
                modifiers.is_readonly = true;
            } else if self.check_keyword(Keyword::Abstract) {
                let token = self.bump();
                if modifiers.is_abstract {
                    return Err(Diagnostic::error(
                        token.span,
                        "duplicate `abstract` modifier",
                    ));
                }
                modifiers.is_abstract = true;
            } else if self.looks_like_override_modifier() {
                let token = self.bump();
                if modifiers.is_override {
                    return Err(Diagnostic::error(
                        token.span,
                        "duplicate `override` modifier",
                    ));
                }
                modifiers.is_override = true;
            } else {
                break;
            }
        }

        Ok(modifiers)
    }

    pub(super) fn looks_like_override_modifier(&self) -> bool {
        if !self.check_word("override") {
            return false;
        }

        !matches!(
            self.peek(1).kind,
            TokenKind::Punctuation(
                Punctuation::LeftParen
                    | Punctuation::Less
                    | Punctuation::Colon
                    | Punctuation::Question
                    | Punctuation::Assign
                    | Punctuation::Semicolon
                    | Punctuation::Comma
                    | Punctuation::RightBrace
            )
        )
    }

    pub(super) fn looks_like_index_signature(&self) -> bool {
        self.check_punct(Punctuation::LeftBracket)
            && matches!(
                self.peek(1).kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
            && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Colon)
    }

    pub(super) fn parse_index_signature(
        &mut self,
        start: usize,
        readonly: bool,
    ) -> ParseResult<IndexSignatureDeclaration> {
        self.expect_punct(
            Punctuation::LeftBracket,
            "expected `[` before the index signature",
        )?;
        let parameter_name = self.expect_word_identifier()?;
        self.expect_punct(
            Punctuation::Colon,
            "expected `:` after the index signature parameter",
        )?;
        let parameter_type = self.parse_type_node()?;
        self.expect_punct(
            Punctuation::RightBracket,
            "expected `]` after the index signature parameter",
        )?;
        self.expect_punct(Punctuation::Colon, "expected `:` after the index signature")?;
        let type_node = self.parse_member_type()?;
        let span = Span::new(start, type_node.span.end);
        Ok(IndexSignatureDeclaration {
            span,
            readonly,
            parameter_name,
            parameter_type,
            type_node,
        })
    }

    pub(super) fn parse_parameter_list(&mut self) -> ParseResult<Vec<Parameter>> {
        self.parse_parameters(ParameterContext::Ordinary)
    }

    pub(super) fn require_ambient_parameter_types(
        &self,
        parameters: &[Parameter],
        signature: &str,
    ) -> ParseResult<()> {
        if !self.in_ambient_declaration {
            return Ok(());
        }
        if let Some(parameter) = parameters
            .iter()
            .find(|parameter| parameter.type_node.is_none())
        {
            return Err(Diagnostic::error_with_code(
                parameter.span,
                "declaration-context-type-required",
                format!("a {signature} parameter requires an explicit type"),
            ));
        }
        Ok(())
    }

    pub(super) fn require_ambient_return_type(
        &self,
        return_type: Option<&TypeNode>,
        span: Span,
        signature: &str,
    ) -> ParseResult<()> {
        if self.in_ambient_declaration && return_type.is_none() {
            return Err(Diagnostic::error_with_code(
                span,
                "declaration-context-type-required",
                format!("a {signature} declaration requires an explicit return type"),
            ));
        }
        Ok(())
    }

    pub(super) fn parse_parameters(
        &mut self,
        context: ParameterContext,
    ) -> ParseResult<Vec<Parameter>> {
        self.expect_punct(Punctuation::LeftParen, "expected `(` before parameters")?;
        let mut parameters = Vec::new();

        while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
            parameters.push(self.parse_parameter(context)?);
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        self.expect_punct(Punctuation::RightParen, "expected `)` after parameters")?;
        Ok(parameters)
    }

    pub(super) fn parse_parameter(&mut self, context: ParameterContext) -> ParseResult<Parameter> {
        let initial_start = self.current().span.start;
        let annotations = self.parse_annotations()?;
        let start = annotations
            .first()
            .map(|annotation| annotation.span.start)
            .unwrap_or(initial_start);
        let modifiers = self.parse_parameter_modifiers()?;
        if !modifiers.is_empty() && context == ParameterContext::Ordinary {
            return Err(Diagnostic::error(
                self.previous().span,
                "parameter properties are only allowed in class and annotation constructors",
            ));
        }
        let is_rest = self.eat_punct(Punctuation::Ellipsis);
        let pattern = self.parse_binding_pattern()?;
        if !modifiers.is_empty() && pattern.as_identifier().is_none() {
            return Err(Diagnostic::error(
                pattern.span(),
                "parameter properties require an identifier",
            ));
        }
        let optional = self.eat_punct(Punctuation::Question);
        let type_node = if self.eat_punct(Punctuation::Colon) {
            Some(self.parse_type_node()?)
        } else {
            None
        };
        let mut default_value =
            self.parse_binding_default(context == ParameterContext::AnnotationConstructor)?;
        if !self.defer_quote_validation {
            if let (Some(default_value), Some(type_node)) = (default_value.as_mut(), &type_node) {
                self.apply_quote_category(default_value, type_node)?;
            }
        }
        if is_rest && (optional || default_value.is_some()) {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "a rest parameter cannot be optional or have a default value",
            ));
        }
        if optional && default_value.is_some() {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "an optional parameter cannot have a default value",
            ));
        }
        if is_rest && !modifiers.is_empty() {
            return Err(Diagnostic::error(
                Span::new(start, self.previous().span.end),
                "parameter properties cannot be rest parameters",
            ));
        }
        let end = self.previous().span.end;

        Ok(Parameter {
            span: Span::new(start, end),
            annotations,
            pattern,
            type_node,
            default_value,
            is_rest,
            optional,
            modifiers,
        })
    }

    pub(super) fn parse_parameter_modifiers(&mut self) -> ParseResult<Vec<ParameterModifier>> {
        let mut modifiers = Vec::new();
        let mut has_access = false;
        let mut has_readonly = false;

        loop {
            let modifier = match self.current().kind {
                TokenKind::Keyword(Keyword::Public) => Some(ParameterModifier::Public),
                TokenKind::Keyword(Keyword::Private) => Some(ParameterModifier::Private),
                TokenKind::Keyword(Keyword::Protected) => Some(ParameterModifier::Protected),
                TokenKind::Keyword(Keyword::Readonly) => Some(ParameterModifier::Readonly),
                _ => None,
            };

            let Some(modifier) = modifier else {
                break;
            };

            let token = self.bump();
            match modifier {
                ParameterModifier::Readonly => {
                    if has_readonly {
                        return Err(Diagnostic::error(
                            token.span,
                            "duplicate `readonly` parameter modifier",
                        ));
                    }
                    has_readonly = true;
                }
                ParameterModifier::Public
                | ParameterModifier::Private
                | ParameterModifier::Protected => {
                    if has_access {
                        return Err(Diagnostic::error(
                            token.span,
                            "duplicate parameter access modifier",
                        ));
                    }
                    has_access = true;
                }
            }
            modifiers.push(modifier);
        }

        Ok(modifiers)
    }

    pub(super) fn parse_member_name(&mut self) -> ParseResult<MemberName> {
        match self.current().kind {
            TokenKind::String => Ok(MemberName::String(self.parse_string_literal()?)),
            TokenKind::Int | TokenKind::Float => {
                let token = self.bump();
                Ok(MemberName::Number {
                    span: token.span,
                    text: token.text,
                })
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => {
                let start = self.bump().span.start;
                let expression = self.parse_expression()?;
                let end = self
                    .expect_punct(
                        Punctuation::RightBracket,
                        "expected `]` after the computed member name",
                    )?
                    .span
                    .end;
                Ok(MemberName::Computed(Box::new(Expression {
                    span: Span::new(start, end),
                    kind: expression.kind,
                })))
            }
            _ => Ok(MemberName::Identifier(self.expect_word_identifier()?)),
        }
    }

    pub(super) fn parse_binding_default(
        &mut self,
        annotation_parameter: bool,
    ) -> ParseResult<Option<Expression>> {
        if !self.eat_punct(Punctuation::Assign) {
            return Ok(None);
        }
        if self.in_ambient_declaration && !annotation_parameter {
            return Err(Diagnostic::error_with_code(
                self.previous().span,
                "declaration-context-initializer",
                "declaration signatures cannot contain runtime binding initializers",
            ));
        }
        self.parse_expression().map(Some)
    }

    pub(super) fn parse_binding_pattern(&mut self) -> ParseResult<BindingPattern> {
        if self.check_punct(Punctuation::LeftBracket) {
            return self
                .parse_array_binding_pattern()
                .map(BindingPattern::Array);
        }
        Ok(BindingPattern::Identifier(
            self.expect_binding_identifier()?,
        ))
    }

    pub(super) fn parse_array_binding_pattern(&mut self) -> ParseResult<ArrayBindingPattern> {
        let start = self
            .expect_punct(Punctuation::LeftBracket, "expected `[`")?
            .span
            .start;
        let mut elements = Vec::new();

        while !self.check_punct(Punctuation::RightBracket) && !self.at_eof() {
            if self.eat_punct(Punctuation::Comma) {
                elements.push(ArrayBindingElement::Hole(self.previous().span));
                continue;
            }

            if self.eat_punct(Punctuation::Ellipsis) {
                let rest_start = self.previous().span.start;
                let pattern = self.parse_binding_pattern()?;
                let span = Span::new(rest_start, pattern.span().end);
                elements.push(ArrayBindingElement::Rest(BindingRestElement {
                    span,
                    pattern: Box::new(pattern),
                }));
                if self.check_punct(Punctuation::Comma) {
                    return Err(self.error_current("a rest binding element must be last"));
                }
                break;
            }

            let pattern = self.parse_binding_pattern()?;
            let default_value = self.parse_binding_default(false)?;
            let end = default_value
                .as_ref()
                .map(|expression| expression.span.end)
                .unwrap_or(pattern.span().end);
            elements.push(ArrayBindingElement::Binding {
                span: Span::new(pattern.span().start, end),
                pattern,
                default_value,
            });
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBracket,
                "expected `]` after the binding pattern",
            )?
            .span
            .end;
        Ok(ArrayBindingPattern {
            span: Span::new(start, end),
            elements,
        })
    }

    pub(super) fn parse_type_parameters(&mut self) -> ParseResult<Vec<TypeParameter>> {
        if !self.eat_punct(Punctuation::Less) {
            return Ok(Vec::new());
        }

        if self.check_punct(Punctuation::Greater) {
            return Err(self.error_current("type parameter lists cannot be empty"));
        }

        let mut parameters = Vec::new();
        let mut names = HashSet::new();
        let mut saw_default = false;
        loop {
            let start = self.current().span.start;
            let name = self.expect_identifier()?;
            if !names.insert(name.name.clone()) {
                return Err(Diagnostic::error(
                    name.span,
                    format!("duplicate type parameter `{}`", name.name),
                ));
            }
            let constraint = if self.eat_keyword(Keyword::Extends) {
                Some(self.parse_type_node()?)
            } else {
                None
            };
            let default = if self.eat_punct(Punctuation::Assign) {
                Some(self.parse_type_node()?)
            } else {
                None
            };
            if default.is_some() {
                saw_default = true;
            } else if saw_default {
                return Err(Diagnostic::error(
                    Span::new(start, self.previous().span.end),
                    "a required type parameter cannot follow a defaulted type parameter",
                ));
            }
            let end = self.previous().span.end;
            parameters.push(TypeParameter {
                span: Span::new(start, end),
                name,
                constraint,
                default,
            });

            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
            if self.check_punct(Punctuation::Greater) {
                break;
            }
        }

        self.expect_punct(Punctuation::Greater, "expected `>` after type parameters")?;
        Ok(parameters)
    }
}
