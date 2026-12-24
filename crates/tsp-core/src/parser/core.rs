//! Parser implementation: parser construction, entry points, annotations and top-level statement dispatch.

use super::*;

impl Parser {
    pub(super) fn new(
        lexed: lexer::LexedTokens,
        source: String,
        source_length: usize,
        quote_types: QuoteTypeEnvironment,
        defer_quote_validation: bool,
        kind: SourceFileKind,
    ) -> Self {
        let macro_type_parameters = scan_local_macro_signatures(&lexed.tokens);
        Self {
            tokens: lexed.tokens,
            lexical_error: lexed.error,
            observed_truncated_eof: Cell::new(false),
            source,
            index: 0,
            source_length,
            suppress_trailing_closure: false,
            stop_postfix_at_line_break: false,
            type_position: TypePosition::Ordinary,
            macro_type_parameters,
            quote_types,
            defer_quote_validation,
            quote_member_placeholders: HashSet::new(),
            quote_spread_positions: HashMap::new(),
            quote_interpolation_depth: 0,
            recover_quotes: false,
            return_context: ReturnContext::Callable(None),
            in_ambient_declaration: kind.is_declaration(),
            kind,
            ambient_spans: Vec::new(),
        }
    }

    // Lookahead can choose a different grammar at EOF (e.g. a parenthesized
    // expression versus arrow parameters). A diagnostic is conclusive only
    // if parsing the prefix failed without consulting the artificial EOF.
    pub(super) fn finish<T>(self, result: ParseResult<T>) -> ParseResult<T> {
        if result.is_ok() || self.observed_truncated_eof.get() {
            if let Some(error) = self.lexical_error {
                return Err(error);
            }
        }
        result
    }

    pub(super) fn parse_delimited<T>(
        mut self,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
        allow_trailing_semicolon: bool,
        trailing_error: impl FnOnce() -> String,
    ) -> ParseResult<T> {
        let result = parse(&mut self).and_then(|value| {
            if allow_trailing_semicolon {
                self.eat_punct(Punctuation::Semicolon);
            }
            if self.at_eof() {
                Ok(value)
            } else {
                Err(self.error_current(trailing_error()))
            }
        });
        self.finish(result)
    }

    pub(super) fn parse_source_file(&mut self) -> ParseResult<SourceFile> {
        let mut statements = Vec::new();
        while !self.at_eof() {
            statements.push(self.parse_statement()?);
        }

        Ok(SourceFile::new(
            Span::new(0, self.source_length),
            statements,
            self.kind,
            std::mem::take(&mut self.ambient_spans),
        ))
    }

    pub(super) fn parse_statement(&mut self) -> ParseResult<Statement> {
        if self.in_ambient_declaration && !self.starts_declaration_statement() {
            return Err(Diagnostic::error_with_code(
                self.current().span,
                "declaration-context-statement",
                "declaration contexts only allow imports, exports, and declarations",
            ));
        }
        let ambient = self.in_ambient_declaration;
        let statement = self.parse_statement_inner()?;
        if ambient {
            if !Self::is_ambient_statement(&statement) {
                return Err(Diagnostic::error_with_code(
                    statement.span,
                    "declaration-context-statement",
                    "declaration contexts only allow imports, exports, and declarations",
                ));
            }
            self.ambient_spans.push(statement.span);
        }
        Ok(statement)
    }

    pub(super) fn parse_statement_inner(&mut self) -> ParseResult<Statement> {
        let token = self.current().clone();

        match token.kind {
            TokenKind::Punctuation(Punctuation::At) => self.parse_annotated_statement(),
            TokenKind::Keyword(Keyword::Import)
                if self.peek(1).kind == TokenKind::Punctuation(Punctuation::LeftParen) =>
            {
                self.parse_expression_statement()
            }
            TokenKind::Keyword(Keyword::Import) => self.parse_import_statement(),
            TokenKind::Keyword(Keyword::Export) => self.parse_export_statement(),
            TokenKind::Keyword(Keyword::Declare) => self.parse_declare_statement(),
            TokenKind::Keyword(Keyword::Function) => self.parse_function_statement(false),
            TokenKind::Keyword(Keyword::Async)
                if self.peek(1).kind == TokenKind::Keyword(Keyword::Function)
                    && !self.peek(1).line_break_before =>
            {
                self.parse_function_statement(false)
            }
            TokenKind::Keyword(Keyword::Async)
                if self.peek(1).kind == TokenKind::Keyword(Keyword::Macro)
                    && !self.peek(1).line_break_before =>
            {
                self.parse_macro_statement(true)
            }
            TokenKind::Keyword(Keyword::Class) => self.parse_class_statement(false),
            TokenKind::Keyword(Keyword::Enum) => self.parse_enum_statement(),
            TokenKind::Keyword(Keyword::Abstract) => self.parse_class_statement(false),
            TokenKind::Keyword(Keyword::Interface) => {
                self.with_type_position(TypePosition::Interface, Self::parse_interface_statement)
            }
            TokenKind::Keyword(Keyword::Namespace) => self.parse_namespace_statement(),
            TokenKind::Keyword(Keyword::Annotation) => self.parse_annotation_statement(),
            TokenKind::Keyword(Keyword::Macro) => self.parse_macro_statement(false),
            TokenKind::Keyword(Keyword::Let | Keyword::Const) => self.parse_variable_statement(),
            TokenKind::Keyword(Keyword::Using) => self.parse_using_statement(false),
            TokenKind::Keyword(Keyword::Await)
                if self.peek(1).kind == TokenKind::Keyword(Keyword::Using) =>
            {
                self.parse_using_statement(true)
            }
            TokenKind::Keyword(Keyword::Return) => self.parse_return_statement(),
            TokenKind::Keyword(Keyword::If) => self.parse_if_statement(),
            TokenKind::Keyword(Keyword::While) => self.parse_while_statement(),
            TokenKind::Keyword(Keyword::Do) => self.parse_do_while_statement(),
            TokenKind::Keyword(Keyword::For) => self.parse_for_statement(),
            TokenKind::Keyword(Keyword::Break) => self.parse_break_statement(),
            TokenKind::Keyword(Keyword::Continue) => self.parse_continue_statement(),
            TokenKind::Keyword(Keyword::Try) => self.parse_try_statement(),
            TokenKind::Punctuation(Punctuation::LeftBrace) => self.parse_block_statement(),
            TokenKind::Punctuation(Punctuation::Semicolon) => {
                self.bump();
                Ok(Statement {
                    span: token.span,
                    kind: StatementKind::Empty,
                })
            }
            TokenKind::Keyword(Keyword::Type) if self.looks_like_type_alias_declaration() => {
                self.parse_type_alias_statement()
            }
            TokenKind::Keyword(Keyword::Async) => self.parse_expression_statement(),
            TokenKind::Eof => Err(Diagnostic::error(
                token.span,
                "expected a statement, found end of file",
            )),
            _ => self.parse_expression_statement(),
        }
    }

    pub(super) fn starts_declaration_statement(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Punctuation(Punctuation::At)
                | TokenKind::Keyword(
                    Keyword::Import
                        | Keyword::Export
                        | Keyword::Declare
                        | Keyword::Function
                        | Keyword::Async
                        | Keyword::Class
                        | Keyword::Abstract
                        | Keyword::Enum
                        | Keyword::Interface
                        | Keyword::Namespace
                        | Keyword::Annotation
                        | Keyword::Macro
                        | Keyword::Let
                        | Keyword::Const
                        | Keyword::Type
                )
        )
    }

    pub(super) fn is_ambient_statement(statement: &Statement) -> bool {
        match &statement.kind {
            StatementKind::Import(_)
            | StatementKind::Function(_)
            | StatementKind::Class(_)
            | StatementKind::Enum(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Namespace(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Variable(_) => true,
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(_) | ExportKind::DefaultDeclaration(_) => true,
                ExportKind::Named { .. } | ExportKind::All { .. } => true,
                ExportKind::DefaultExpression(expression) => {
                    matches!(expression.kind, ExpressionKind::Identifier(_))
                }
            },
            StatementKind::Return(_)
            | StatementKind::If(_)
            | StatementKind::While(_)
            | StatementKind::DoWhile(_)
            | StatementKind::For(_)
            | StatementKind::ForIn(_)
            | StatementKind::ForOf(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Try(_)
            | StatementKind::Using(_)
            | StatementKind::Block(_)
            | StatementKind::Expression(_)
            | StatementKind::Empty => false,
        }
    }

    pub(super) fn parse_annotated_statement(&mut self) -> ParseResult<Statement> {
        let annotations = self.parse_annotations()?;
        let mut statement = self.parse_statement()?;
        self.attach_annotations(&mut statement, annotations)?;
        Ok(statement)
    }

    pub(super) fn attach_annotations(
        &mut self,
        statement: &mut Statement,
        annotations: Vec<Annotation>,
    ) -> ParseResult<()> {
        if annotations.is_empty() {
            return Ok(());
        }

        match &mut statement.kind {
            StatementKind::Import(import) => import.annotations = annotations,
            StatementKind::Function(function) => function.annotations = annotations,
            StatementKind::Class(class) => class.annotations = annotations,
            StatementKind::Enum(declaration) => declaration.annotations = annotations,
            StatementKind::Interface(interface) => interface.annotations = annotations,
            StatementKind::TypeAlias(type_alias) => type_alias.annotations = annotations,
            StatementKind::Namespace(namespace) => namespace.annotations = annotations,
            StatementKind::Annotation(annotation) => annotation.annotations = annotations,
            StatementKind::Macro(macro_declaration) => macro_declaration.annotations = annotations,
            StatementKind::Export(export) => match &mut export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.attach_annotations(inner, annotations)?
                }
                _ => {
                    return Err(Diagnostic::error(
                        statement.span,
                        "annotations are not allowed on this export",
                    ))
                }
            },
            _ => {
                return Err(Diagnostic::error(
                    statement.span,
                    "annotations are not allowed on this statement",
                ))
            }
        }

        Ok(())
    }

    pub(super) fn parse_annotations(&mut self) -> ParseResult<Vec<Annotation>> {
        let mut annotations = Vec::new();

        while self.check_punct(Punctuation::At) {
            annotations.push(self.parse_annotation()?);
        }

        Ok(annotations)
    }

    pub(super) fn parse_annotation(&mut self) -> ParseResult<Annotation> {
        let start = self
            .expect_punct(Punctuation::At, "expected `@`")?
            .span
            .start;
        let name = self.parse_entity_name()?;
        let simple_name = (name.segments.len() == 1).then(|| name.segments[0].name.as_str());
        let mut arguments = Vec::new();
        let mut argument_index = 0usize;

        if self.eat_punct(Punctuation::LeftParen) {
            while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
                if self.check_punct(Punctuation::Ellipsis) {
                    arguments.push(AnnotationArgument::Spread(self.parse_spread_element()?));
                } else if simple_name
                    .is_some_and(|name| self.macro_parameter_uses_type_syntax(name, argument_index))
                {
                    arguments.push(AnnotationArgument::Type(self.parse_type_node()?));
                } else {
                    let argument_start = self.index;
                    match self.parse_expression() {
                        Ok(expression) if self.at_annotation_argument_end() => {
                            arguments.push(AnnotationArgument::Expression(expression));
                        }
                        Ok(_) => {
                            self.index = argument_start;
                            let type_node = self.parse_type_node()?;
                            if !self.at_annotation_argument_end() {
                                return Err(self.error_current(
                                    "expected `,` or `)` after the annotation argument",
                                ));
                            }
                            arguments.push(AnnotationArgument::Type(type_node));
                        }
                        Err(expression_diagnostic) => {
                            self.index = argument_start;
                            if let Ok(type_node) = self.parse_type_node() {
                                if self.at_annotation_argument_end() {
                                    arguments.push(AnnotationArgument::Type(type_node));
                                } else {
                                    return Err(expression_diagnostic);
                                }
                            } else {
                                return Err(expression_diagnostic);
                            }
                        }
                    }
                }
                argument_index += 1;
                if !self.eat_punct(Punctuation::Comma) {
                    break;
                }
            }
            self.expect_punct(
                Punctuation::RightParen,
                "expected `)` after annotation arguments",
            )?;
        }

        let span = Span::new(start, self.previous().span.end);
        Ok(Annotation {
            span,
            name,
            arguments,
        })
    }

    pub(super) fn at_annotation_argument_end(&self) -> bool {
        self.check_punct(Punctuation::Comma)
            || self.check_punct(Punctuation::RightParen)
            || self.at_eof()
    }

    pub(super) fn macro_parameter_uses_type_syntax(
        &self,
        name: &str,
        argument_index: usize,
    ) -> bool {
        let Some(parameters) = self.macro_type_parameters.get(name) else {
            return false;
        };

        parameters.get(argument_index + 1).copied().unwrap_or(false)
    }
}
