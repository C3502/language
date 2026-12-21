use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{self, Keyword, Punctuation, Token, TokenKind};
use crate::span::Span;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub type ParseResult<T> = Result<T, Diagnostic>;

pub fn parse_syntax(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_kind(source, SourceFileKind::Source)
}

pub fn parse_syntax_for_path(
    source: &str,
    path: impl AsRef<Path>,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_kind(source, SourceFileKind::detect(path))
}

pub fn parse_syntax_with_kind(
    source: &str,
    kind: SourceFileKind,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_options(source, kind, false)
}

pub fn parse_syntax_recovering_with_kind(
    source: &str,
    kind: SourceFileKind,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_with_options(source, kind, true)
}

pub fn parse_syntax_recovering_for_path(
    source: &str,
    path: impl AsRef<Path>,
) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_syntax_recovering_with_kind(source, SourceFileKind::detect(path))
}

fn parse_syntax_with_options(
    source: &str,
    kind: SourceFileKind,
    recover_quotes: bool,
) -> Result<SourceFile, Vec<Diagnostic>> {
    let tokens = lexer::tokenize_for_parser(source, 0);
    let quote_types = if tokens
        .tokens
        .iter()
        .any(|token| token.kind == TokenKind::Keyword(Keyword::Quote))
    {
        let mut probe = Parser::new(
            tokens.clone(),
            source.to_owned(),
            source.len(),
            QuoteTypeEnvironment::default(),
            true,
            kind,
        );
        probe.recover_quotes = recover_quotes;
        match probe.parse_source_file() {
            Ok(file) => QuoteTypeEnvironment::from_source_file(&file),
            Err(error) => return probe.finish(Err(error)).map_err(|error| vec![error]),
        }
    } else {
        QuoteTypeEnvironment::default()
    };

    let mut parser = Parser::new(
        tokens,
        source.to_owned(),
        source.len(),
        quote_types,
        false,
        kind,
    );
    parser.recover_quotes = recover_quotes;
    let result = parser.parse_source_file();
    parser.finish(result).map_err(|error| vec![error])
}

pub fn validate_source(source_file: &SourceFile) -> Vec<Diagnostic> {
    crate::validation::validate(source_file)
}

pub fn parse(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_with_kind(source, SourceFileKind::Source)
}

pub fn parse_for_path(source: &str, path: impl AsRef<Path>) -> Result<SourceFile, Vec<Diagnostic>> {
    parse_with_kind(source, SourceFileKind::detect(path))
}

pub fn parse_with_kind(source: &str, kind: SourceFileKind) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = parse_syntax_with_kind(source, kind)?;
    let diagnostics = crate::validation::validate(&source_file);
    if diagnostics.is_empty() {
        Ok(source_file)
    } else {
        Err(diagnostics)
    }
}

pub(crate) fn parse_expression_fragment(source: &str) -> Result<Expression, Vec<Diagnostic>> {
    parse_fragment(source, "expression", true, |parser| {
        parser.parse_expression()
    })
}

pub(crate) fn parse_type_fragment(source: &str) -> Result<TypeNode, Vec<Diagnostic>> {
    parse_fragment(source, "type", true, |parser| parser.parse_type_node())
}

pub(crate) fn parse_pattern_fragment(source: &str) -> Result<Pattern, Vec<Diagnostic>> {
    parse_fragment(source, "pattern", false, |parser| parser.parse_pattern())
}

pub(crate) fn parse_class_member_fragment(source: &str) -> Result<ClassMember, Vec<Diagnostic>> {
    parse_fragment(source, "class member", false, |parser| {
        parser.parse_class_member()
    })
}

pub(crate) fn parse_interface_member_fragment(
    source: &str,
) -> Result<InterfaceMember, Vec<Diagnostic>> {
    parse_fragment(source, "interface member", false, |parser| {
        parser.parse_single_interface_member()
    })
}

pub(crate) fn parse_parameter_fragment(source: &str) -> Result<Parameter, Vec<Diagnostic>> {
    parse_fragment(source, "parameter", false, |parser| {
        parser.parse_parameter(ParameterContext::Ordinary)
    })
}

pub(crate) fn parse_annotation_fragment(source: &str) -> Result<Annotation, Vec<Diagnostic>> {
    parse_fragment(source, "annotation", false, |parser| {
        parser.parse_annotation()
    })
}

fn parse_fragment<T>(
    source: &str,
    description: &str,
    allow_trailing_semicolon: bool,
    parse: impl FnOnce(&mut Parser) -> ParseResult<T>,
) -> Result<T, Vec<Diagnostic>> {
    let parser = Parser::new(
        lexer::tokenize_for_parser(source, 0),
        source.to_owned(),
        source.len(),
        QuoteTypeEnvironment::default(),
        false,
        SourceFileKind::Source,
    );
    parser
        .parse_delimited(parse, allow_trailing_semicolon, || {
            format!("unexpected token after the parsed {description}")
        })
        .map_err(|error| vec![error])
}

#[derive(Clone, Default)]
struct QuoteTypeEnvironment {
    aliases: HashMap<String, TypeNode>,
    imported_types: HashMap<String, String>,
    namespace_imports: HashSet<String>,
}

impl QuoteTypeEnvironment {
    fn from_source_file(source_file: &SourceFile) -> Self {
        let mut environment = Self::default();
        environment.collect_statements(&source_file.statements, "");
        environment
    }

    fn collect_statements(&mut self, statements: &[Statement], prefix: &str) {
        for statement in statements {
            self.collect_statement(statement, prefix);
        }
    }

    fn collect_statement(&mut self, statement: &Statement, prefix: &str) {
        match &statement.kind {
            StatementKind::Import(import) if import.source.value == "std/ast" => {
                if let Some(namespace) = &import.namespace_import {
                    self.namespace_imports.insert(namespace.name.clone());
                }
                for specifier in &import.named_imports {
                    let Some(imported) = specifier.imported.as_identifier() else {
                        continue;
                    };
                    let local = specifier
                        .local
                        .as_ref()
                        .map_or_else(|| imported.name.clone(), |local| local.name.clone());
                    self.imported_types
                        .entry(local)
                        .or_insert_with(|| imported.name.clone());
                }
            }
            StatementKind::TypeAlias(type_alias) => {
                if let Some(type_node) = type_alias.alias_type() {
                    self.aliases
                        .entry(qualify_type_name(prefix, &type_alias.name.name))
                        .or_insert_with(|| type_node.clone());
                }
            }
            StatementKind::Namespace(namespace) => {
                let namespace_name = entity_name_path(&namespace.name);
                let namespace_prefix = qualify_type_name(prefix, &namespace_name);
                self.collect_statements(&namespace.body, &namespace_prefix);
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    self.collect_statement(declaration, prefix);
                }
                _ => {}
            },
            StatementKind::DeclareGlobal(global) => {
                self.collect_statements(&global.body, prefix);
            }
            StatementKind::Function(function) => {
                self.collect_statements(&function.body.statements, prefix);
            }
            StatementKind::Macro(macro_declaration) => {
                self.collect_statements(&macro_declaration.body.statements, prefix);
            }
            StatementKind::Block(block) => {
                self.collect_statements(&block.statements, prefix);
            }
            StatementKind::If(if_statement) => {
                self.collect_statement(&if_statement.then_branch, prefix);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.collect_statement(else_branch, prefix);
                }
            }
            StatementKind::While(while_statement) => {
                self.collect_statement(&while_statement.body, prefix);
            }
            StatementKind::DoWhile(do_while) => {
                self.collect_statement(&do_while.body, prefix);
            }
            StatementKind::For(for_statement) => {
                self.collect_statement(&for_statement.body, prefix);
            }
            StatementKind::ForIn(for_in) => {
                self.collect_statement(&for_in.body, prefix);
            }
            StatementKind::ForOf(for_of) => {
                self.collect_statement(&for_of.body, prefix);
            }
            StatementKind::Try(try_statement) => {
                self.collect_statements(&try_statement.body.statements, prefix);
                for catch_clause in &try_statement.catch_clauses {
                    self.collect_statements(&catch_clause.body.statements, prefix);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.collect_statements(&finally_body.statements, prefix);
                }
            }
            _ => {}
        }
    }

    fn resolve(&self, type_node: &TypeNode) -> ResolvedQuoteType {
        self.resolve_inner(type_node, &mut HashSet::new())
    }

    fn macro_target_category(
        &self,
        parameters: &[Parameter],
        type_parameters: &[TypeParameter],
    ) -> QuoteCategory {
        let Some(mut target) = parameters
            .first()
            .and_then(|param| param.type_node.as_ref())
        else {
            return QuoteCategory::Declaration;
        };
        for _ in type_parameters {
            let TypeNodeKind::Named { name, .. } = &target.kind else {
                break;
            };
            let Some(bound) = type_parameters
                .iter()
                .find(|parameter| parameter.name.name == name.name)
                .and_then(|parameter| parameter.constraint.as_ref())
            else {
                break;
            };
            target = bound;
        }
        match self.resolve(target).category {
            category @ (QuoteCategory::ClassMember
            | QuoteCategory::InterfaceMember
            | QuoteCategory::Parameter
            | QuoteCategory::Expression
            | QuoteCategory::TypeNode
            | QuoteCategory::Pattern
            | QuoteCategory::Identifier) => category,
            _ => QuoteCategory::Declaration,
        }
    }

    fn resolve_inner(
        &self,
        type_node: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> ResolvedQuoteType {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if name.name == "Promise" && !arguments.is_empty() {
                    return self.resolve_inner(&arguments[0], visiting);
                }
                self.resolve_name(&name.name, visiting)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let qualified = entity_name_path(name);
                if let Some(alias) = self.aliases.get(&qualified) {
                    return self.resolve_alias(&qualified, alias, visiting);
                }

                let Some(last) = name.segments.last() else {
                    return ResolvedQuoteType::generic();
                };
                if last.name == "Promise" && !arguments.is_empty() {
                    return self.resolve_inner(&arguments[0], visiting);
                }
                let Some(first) = name.segments.first() else {
                    return ResolvedQuoteType::generic();
                };
                if self.namespace_imports.contains(&first.name) {
                    return ResolvedQuoteType::from_name(last.name.clone());
                }
                ResolvedQuoteType::from_name(last.name.clone())
            }
            TypeNodeKind::Parenthesized(inner) => self.resolve_inner(inner, visiting),
            _ => ResolvedQuoteType::generic(),
        }
    }

    fn resolve_name(&self, name: &str, visiting: &mut HashSet<String>) -> ResolvedQuoteType {
        if let Some(alias) = self.aliases.get(name) {
            return self.resolve_alias(name, alias, visiting);
        }

        let resolved = self
            .imported_types
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned());
        ResolvedQuoteType::from_name(resolved)
    }

    fn resolve_alias(
        &self,
        name: &str,
        alias: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> ResolvedQuoteType {
        if !visiting.insert(name.to_owned()) {
            return ResolvedQuoteType::from_name(name.to_owned());
        }
        let resolved = self.resolve_inner(alias, visiting);
        visiting.remove(name);
        resolved
    }
}

#[derive(Clone, Debug)]
struct ResolvedQuoteType {
    category: QuoteCategory,
    expected_name: Option<String>,
}

impl ResolvedQuoteType {
    fn from_name(name: String) -> Self {
        Self {
            category: quote_category_for_name(&name),
            expected_name: Some(name),
        }
    }

    fn generic() -> Self {
        Self {
            category: QuoteCategory::Generic,
            expected_name: None,
        }
    }
}

fn qualify_type_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn entity_name_path(name: &EntityName) -> String {
    let mut result = String::new();
    for (index, segment) in name.segments.iter().enumerate() {
        if index > 0 {
            result.push('.');
        }
        result.push_str(&segment.name);
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TypePosition {
    Ordinary,
    Interface,
    MatchPattern,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParameterContext {
    Ordinary,
    ClassConstructor,
    AnnotationConstructor,
}

enum ReturnContext {
    Callable(Option<TypeNode>),
    InferredMacro(QuoteCategory),
}

struct Parser {
    tokens: Vec<Token>,
    lexical_error: Option<Diagnostic>,
    observed_truncated_eof: Cell<bool>,
    source: String,
    index: usize,
    source_length: usize,
    suppress_trailing_closure: bool,
    stop_postfix_at_line_break: bool,
    type_position: TypePosition,
    macro_type_parameters: HashMap<String, Vec<bool>>,
    quote_types: QuoteTypeEnvironment,
    defer_quote_validation: bool,
    quote_member_placeholders: HashSet<Span>,
    quote_spread_positions: HashMap<Span, bool>,
    quote_interpolation_depth: usize,
    recover_quotes: bool,
    return_context: ReturnContext,
    in_ambient_declaration: bool,
    kind: SourceFileKind,
    ambient_spans: Vec<Span>,
}

impl Parser {
    fn new(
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
    fn finish<T>(self, result: ParseResult<T>) -> ParseResult<T> {
        if result.is_ok() || self.observed_truncated_eof.get() {
            if let Some(error) = self.lexical_error {
                return Err(error);
            }
        }
        result
    }

    fn parse_delimited<T>(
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

    fn parse_source_file(&mut self) -> ParseResult<SourceFile> {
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

    fn parse_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_statement_inner(&mut self) -> ParseResult<Statement> {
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

    fn starts_declaration_statement(&self) -> bool {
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

    fn is_ambient_statement(statement: &Statement) -> bool {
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

    fn parse_annotated_statement(&mut self) -> ParseResult<Statement> {
        let annotations = self.parse_annotations()?;
        let mut statement = self.parse_statement()?;
        self.attach_annotations(&mut statement, annotations)?;
        Ok(statement)
    }

    fn attach_annotations(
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

    fn parse_annotations(&mut self) -> ParseResult<Vec<Annotation>> {
        let mut annotations = Vec::new();

        while self.check_punct(Punctuation::At) {
            annotations.push(self.parse_annotation()?);
        }

        Ok(annotations)
    }

    fn parse_annotation(&mut self) -> ParseResult<Annotation> {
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

    fn at_annotation_argument_end(&self) -> bool {
        self.check_punct(Punctuation::Comma)
            || self.check_punct(Punctuation::RightParen)
            || self.at_eof()
    }

    fn macro_parameter_uses_type_syntax(&self, name: &str, argument_index: usize) -> bool {
        let Some(parameters) = self.macro_type_parameters.get(name) else {
            return false;
        };

        parameters.get(argument_index + 1).copied().unwrap_or(false)
    }

    fn parse_declare_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_namespace_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_namespace_body(&mut self) -> ParseResult<Vec<Statement>> {
        self.expect_punct(Punctuation::LeftBrace, "expected `{` before namespace body")?;
        let mut statements = Vec::new();
        while !self.check_punct(Punctuation::RightBrace) && !self.at_eof() {
            statements.push(self.parse_statement()?);
        }
        self.expect_punct(Punctuation::RightBrace, "expected `}` after namespace body")?;
        Ok(statements)
    }

    fn parse_annotation_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_macro_statement(&mut self, is_async: bool) -> ParseResult<Statement> {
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

    fn parse_import_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_import_specifiers(&mut self) -> ParseResult<Vec<ImportSpecifier>> {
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

    fn parse_export_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_export_specifiers(&mut self) -> ParseResult<Vec<ExportSpecifier>> {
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

    fn parse_function_statement(&mut self, allow_anonymous: bool) -> ParseResult<Statement> {
        let declaration = self.parse_function_declaration(allow_anonymous)?;
        let span = declaration.span;
        Ok(Statement {
            span,
            kind: StatementKind::Function(declaration),
        })
    }

    fn parse_function_declaration(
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

    fn parse_class_statement(&mut self, allow_anonymous: bool) -> ParseResult<Statement> {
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

    fn parse_class_heritage(&mut self) -> ParseResult<ClassHeritage> {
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

    fn parse_class_body(&mut self) -> ParseResult<(Vec<ClassMember>, usize)> {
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

    fn with_type_position<T>(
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

    fn parse_interface_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_type_alias_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_single_interface_member(&mut self) -> ParseResult<InterfaceMember> {
        self.with_type_position(TypePosition::Interface, |parser| {
            parser.parse_interface_member(false)
        })
    }

    fn parse_interface_member(&mut self, allow_spread: bool) -> ParseResult<InterfaceMember> {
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
        let is_async = if self.looks_like_async_member_modifier() {
            self.bump();
            true
        } else {
            false
        };
        let is_generator = self.eat_punct(Punctuation::Star);

        if self.check_punct(Punctuation::LeftParen) || self.check_punct(Punctuation::Less) {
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
                    is_async,
                    is_generator,
                }),
            });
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

    fn finish_member(&mut self) -> ParseResult<()> {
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

    fn is_quote_member_placeholder(&self, allow_spread: bool) -> bool {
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

    fn parse_type_alias_declaration(&mut self, start: usize) -> ParseResult<TypeAliasDeclaration> {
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

    fn reject_object_type_alias(&self, span: Span, kind: &TypeNodeKind) -> ParseResult<()> {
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

    fn parse_type_computation_if_statement(&mut self) -> ParseResult<TypeComputationIfStatement> {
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

    fn parse_type_computation_block(&mut self) -> ParseResult<TypeComputationBlock> {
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

    fn parse_type_computation_statement(&mut self) -> ParseResult<TypeComputationStatement> {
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

    fn parse_enum_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_enum_member(&mut self) -> ParseResult<EnumMember> {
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

    fn parse_class_member(&mut self) -> ParseResult<ClassMember> {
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

    fn parse_member_modifiers(&mut self) -> ParseResult<MemberModifiers> {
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

    fn looks_like_override_modifier(&self) -> bool {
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

    fn looks_like_index_signature(&self) -> bool {
        self.check_punct(Punctuation::LeftBracket)
            && matches!(
                self.peek(1).kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
            && self.peek(2).kind == TokenKind::Punctuation(Punctuation::Colon)
    }

    fn parse_index_signature(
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

    fn parse_parameter_list(&mut self) -> ParseResult<Vec<Parameter>> {
        self.parse_parameters(ParameterContext::Ordinary)
    }

    fn require_ambient_parameter_types(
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

    fn require_ambient_return_type(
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

    fn parse_parameters(&mut self, context: ParameterContext) -> ParseResult<Vec<Parameter>> {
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

    fn parse_parameter(&mut self, context: ParameterContext) -> ParseResult<Parameter> {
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

    fn parse_parameter_modifiers(&mut self) -> ParseResult<Vec<ParameterModifier>> {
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

    fn parse_member_name(&mut self) -> ParseResult<MemberName> {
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

    fn parse_binding_default(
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

    fn parse_binding_pattern(&mut self) -> ParseResult<BindingPattern> {
        if self.check_punct(Punctuation::LeftBracket) {
            return self
                .parse_array_binding_pattern()
                .map(BindingPattern::Array);
        }
        Ok(BindingPattern::Identifier(
            self.expect_binding_identifier()?,
        ))
    }

    fn parse_array_binding_pattern(&mut self) -> ParseResult<ArrayBindingPattern> {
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

    fn parse_type_parameters(&mut self) -> ParseResult<Vec<TypeParameter>> {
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

    fn parse_variable_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_variable_declarations(&mut self) -> ParseResult<Vec<VariableDeclarator>> {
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

    fn parse_return_statement(&mut self) -> ParseResult<Statement> {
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
    fn promote_returned_expression_quotes(&self, expression: &mut Expression) {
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

    fn parse_if_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_while_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_do_while_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_for_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_classic_for_rest(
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

    fn parse_for_binding(&mut self) -> ParseResult<ForEachBinding> {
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

    fn parse_break_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_continue_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_try_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_using_statement(&mut self, is_await: bool) -> ParseResult<Statement> {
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

    fn parse_block_statement(&mut self) -> ParseResult<Statement> {
        let block = self.parse_block()?;
        let span = block.span;
        Ok(Statement {
            span,
            kind: StatementKind::Block(block),
        })
    }

    fn parse_embedded_statement(&mut self) -> ParseResult<Box<Statement>> {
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

    fn parse_block(&mut self) -> ParseResult<BlockStatement> {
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

    fn parse_block_with_return_type(
        &mut self,
        return_type: Option<&TypeNode>,
    ) -> ParseResult<BlockStatement> {
        self.with_return_context(
            ReturnContext::Callable(return_type.cloned()),
            Self::parse_block,
        )
    }

    fn with_return_context<T>(
        &mut self,
        context: ReturnContext,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        let previous = std::mem::replace(&mut self.return_context, context);
        let result = parse(self);
        self.return_context = previous;
        result
    }

    fn parse_expression_statement(&mut self) -> ParseResult<Statement> {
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

    fn parse_expression(&mut self) -> ParseResult<Expression> {
        self.parse_assignment_expression()
    }

    fn parse_assignment_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_yield_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_conditional_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_binary_expression(&mut self, minimum_precedence: u8) -> ParseResult<Expression> {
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

    fn at_adjacent_pair(&self, punctuation: Punctuation) -> bool {
        let first = self.current();
        if first.kind != TokenKind::Punctuation(punctuation) {
            return false;
        }
        let next = self.peek(1);
        next.kind == first.kind && first.span.end == next.span.start
    }

    fn shift_operator(&self) -> Option<(BinaryOperator, u8, usize)> {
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

    fn assignment_operator(&self) -> Option<(AssignmentOperator, usize)> {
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

    fn parse_unary_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_postfix_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_trailing_closure(&mut self) -> ParseResult<ArrowFunctionExpression> {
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

    fn parse_primary_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_function_expression(&mut self, is_async: bool) -> ParseResult<Expression> {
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

    fn parse_class_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_import_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_match_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_pattern(&mut self) -> ParseResult<Pattern> {
        let start = self.current().span.start;

        if self.check_punct(Punctuation::Ellipsis) {
            return Err(Diagnostic::error(
                self.current().span,
                "rest patterns are only allowed inside array patterns",
            ));
        }

        if self.eat_punct(Punctuation::LeftParen) {
            let paren_start = self.previous().span.start;
            if matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            ) && self.peek(1).kind == TokenKind::Punctuation(Punctuation::Colon)
            {
                let binding = self.expect_identifier()?;
                self.expect_punct(Punctuation::Colon, "expected `:` in the type pattern")?;
                let type_node =
                    self.with_type_position(TypePosition::MatchPattern, Self::parse_type_node)?;
                let end = self
                    .expect_punct(
                        Punctuation::RightParen,
                        "expected `)` after the type pattern",
                    )?
                    .span
                    .end;
                return Ok(Pattern {
                    span: Span::new(paren_start, end),
                    kind: PatternKind::Type {
                        binding: Some(binding),
                        type_node,
                    },
                });
            }

            let first = self.parse_pattern()?;
            if self.eat_punct(Punctuation::PipePipe) {
                let mut alternatives = vec![first];
                loop {
                    alternatives.push(self.parse_pattern()?);
                    if !self.eat_punct(Punctuation::PipePipe) {
                        break;
                    }
                }
                let end = self
                    .expect_punct(Punctuation::RightParen, "expected `)` after the pattern")?
                    .span
                    .end;
                return Ok(Pattern {
                    span: Span::new(paren_start, end),
                    kind: PatternKind::Or(alternatives),
                });
            }
            let end = self
                .expect_punct(Punctuation::RightParen, "expected `)` after the pattern")?
                .span
                .end;
            return Ok(Pattern {
                span: Span::new(paren_start, end),
                kind: first.kind,
            });
        }

        if self.check_punct(Punctuation::LeftBracket) {
            return self.parse_array_pattern();
        }

        match self.current().kind {
            TokenKind::Int => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Int(token.text)),
                });
            }
            TokenKind::Float => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Float(token.text)),
                });
            }
            TokenKind::String => {
                let value = self.parse_string_literal()?;
                return Ok(Pattern {
                    span: value.span,
                    kind: PatternKind::Literal(PatternLiteral::String(value)),
                });
            }
            TokenKind::Keyword(Keyword::True | Keyword::False) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Boolean(
                        token.kind == TokenKind::Keyword(Keyword::True),
                    )),
                });
            }
            TokenKind::Keyword(Keyword::Null) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Null),
                });
            }
            TokenKind::Keyword(Keyword::Undefined) => {
                let token = self.bump();
                return Ok(Pattern {
                    span: token.span,
                    kind: PatternKind::Literal(PatternLiteral::Undefined),
                });
            }
            TokenKind::Punctuation(Punctuation::Minus) => {
                let minus = self.bump();
                if self.check(TokenKind::Int) {
                    let number = self.bump();
                    let span = minus.span.cover(number.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::Literal(PatternLiteral::Int(format!(
                            "-{}",
                            number.text
                        ))),
                    });
                }
                if self.check(TokenKind::Float) {
                    let number = self.bump();
                    let span = minus.span.cover(number.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::Literal(PatternLiteral::Float(format!(
                            "-{}",
                            number.text
                        ))),
                    });
                }
                if self.check_word("Infinity") {
                    let name = self.expect_word_identifier()?;
                    let span = minus.span.cover(name.span);
                    return Ok(Pattern {
                        span,
                        kind: PatternKind::FloatConstant(Identifier::new(span, "-Infinity")),
                    });
                }
                return Err(Diagnostic::error(
                    minus.span,
                    "only `-Infinity` is allowed as a negative pattern literal",
                ));
            }
            _ => {}
        }

        if matches!(
            self.current().kind,
            TokenKind::Identifier | TokenKind::Keyword(_)
        ) {
            if self.check_word("_") {
                let span = self.bump().span;
                return Ok(Pattern {
                    span,
                    kind: PatternKind::Wildcard,
                });
            }
            if self.check_word("NaN") || self.check_word("Infinity") {
                let identifier = self.expect_word_identifier()?;
                return Ok(Pattern {
                    span: identifier.span,
                    kind: PatternKind::FloatConstant(identifier),
                });
            }

            let first = self.expect_identifier()?;
            let first_span = first.span;
            let mut segments = vec![first.clone()];
            while self.eat_punct(Punctuation::Dot) {
                segments.push(self.expect_word_identifier()?);
            }

            let payload = if self.eat_punct(Punctuation::LeftParen) {
                let mut patterns = Vec::new();
                while !self.check_punct(Punctuation::RightParen) && !self.at_eof() {
                    patterns.push(self.parse_pattern()?);
                    if !self.eat_punct(Punctuation::Comma) {
                        break;
                    }
                }
                self.expect_punct(
                    Punctuation::RightParen,
                    "expected `)` after the enum pattern payload",
                )?;
                Some(patterns)
            } else {
                None
            };

            if segments.len() > 1 || payload.is_some() {
                let member = segments.last().unwrap().clone();
                let name_segments = if segments.len() > 1 {
                    segments[..segments.len() - 1].to_vec()
                } else {
                    vec![member.clone()]
                };
                let name_span = Span::new(
                    name_segments.first().unwrap().span.start,
                    name_segments.last().unwrap().span.end,
                );
                let name = EntityName {
                    span: name_span,
                    segments: name_segments,
                };
                let end = payload
                    .as_ref()
                    .map(|_| self.previous().span.end)
                    .unwrap_or(member.span.end);
                return Ok(Pattern {
                    span: Span::new(start, end),
                    kind: PatternKind::Enum {
                        name,
                        member,
                        payload,
                    },
                });
            }

            return Ok(Pattern {
                span: first_span,
                kind: PatternKind::Binding(first),
            });
        }

        Err(self.error_current("expected a pattern"))
    }

    fn parse_array_pattern(&mut self) -> ParseResult<Pattern> {
        let start = self
            .expect_punct(Punctuation::LeftBracket, "expected `[`")?
            .span
            .start;
        let mut elements = Vec::new();

        while !self.check_punct(Punctuation::RightBracket) && !self.at_eof() {
            if self.eat_punct(Punctuation::Comma) {
                elements.push(Pattern {
                    span: self.previous().span,
                    kind: PatternKind::Hole,
                });
                continue;
            }
            if self.check_punct(Punctuation::Ellipsis) {
                let rest_start = self.bump().span.start;
                let inner = self.parse_pattern()?;
                let span = Span::new(rest_start, inner.span.end);
                elements.push(Pattern {
                    span,
                    kind: PatternKind::Rest(Box::new(inner)),
                });
                if self.eat_punct(Punctuation::Comma) {
                    return Err(self.error_current("an array rest pattern must be last"));
                }
                break;
            }
            elements.push(self.parse_pattern()?);
            if !self.eat_punct(Punctuation::Comma) {
                break;
            }
        }

        let end = self
            .expect_punct(
                Punctuation::RightBracket,
                "expected `]` after the array pattern",
            )?
            .span
            .end;
        let span = Span::new(start, end);
        Ok(Pattern {
            span,
            kind: PatternKind::Array(ArrayPattern { span, elements }),
        })
    }

    fn parse_quote_expression(&mut self) -> ParseResult<Expression> {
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

    fn finish_quote_expression(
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

    fn validate_quote_body(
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

    fn normalize_quote_body(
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

    fn parse_quote_body_normalized(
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

    fn recover_quote_body(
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

    fn parse_normalized_quote(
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

    fn apply_quote_category(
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

    fn apply_quote_category_to_expression(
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

    fn parse_quote_category(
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

    fn parse_quoted_declaration(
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

    fn expect_quoted_node_name(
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

    fn parse_template_literal(&self, token: Token) -> ParseResult<Expression> {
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

    fn parse_embedded_expression(&self, source: &str, offset: usize) -> ParseResult<Expression> {
        self.embedded_parser(source, offset).parse_delimited(
            Parser::parse_expression,
            false,
            || "unexpected token in the template interpolation".into(),
        )
    }

    fn embedded_parser(&self, source: &str, offset: usize) -> Self {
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

    fn parse_async_arrow_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_single_parameter_arrow(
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

    fn parse_parenthesized_arrow(
        &mut self,
        start: usize,
        is_async: bool,
    ) -> ParseResult<Expression> {
        let parameters = self.parse_parameter_list()?;
        self.finish_arrow_expression(start, Vec::new(), parameters, is_async)
    }

    fn parse_generic_arrow(&mut self, start: usize, is_async: bool) -> ParseResult<Expression> {
        let type_parameters = self.parse_type_parameters()?;
        if !self.check_punct(Punctuation::LeftParen) {
            return Err(self.error_current("expected a parameter list after arrow type parameters"));
        }
        let parameters = self.parse_parameter_list()?;
        self.finish_arrow_expression(start, type_parameters, parameters, is_async)
    }

    fn finish_arrow_expression(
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

    fn parse_arrow_body(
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

    fn parse_parenthesized_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_array_literal(&mut self) -> ParseResult<Expression> {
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

    fn parse_arguments(&mut self) -> ParseResult<Vec<CallArgument>> {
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

    fn parse_spread_element(&mut self) -> ParseResult<SpreadElement> {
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

    fn parse_new_expression(&mut self) -> ParseResult<Expression> {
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

    fn parse_type_node(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_member_type(&mut self) -> ParseResult<TypeNode> {
        let previous = self.stop_postfix_at_line_break;
        self.stop_postfix_at_line_break = true;
        let result = self.parse_type_node();
        self.stop_postfix_at_line_break = previous;
        result
    }

    fn parse_type_comparison(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_type_union(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_type_intersection(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_postfix_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_primary_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_parenthesized_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_type_function(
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

    fn parse_type_function_parameters(&mut self) -> ParseResult<Vec<TypeFunctionParameter>> {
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

    fn parse_object_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_type_member(&mut self) -> ParseResult<TypeMember> {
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

    fn parse_type_member_call_signature(&mut self) -> ParseResult<TypeFunction> {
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

    fn parse_type_member_name(&mut self) -> ParseResult<TypeMemberName> {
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

    fn parse_template_literal_type(&self, token: Token) -> ParseResult<TypeNode> {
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

    fn parse_embedded_type(&self, source: &str, offset: usize) -> ParseResult<TypeNode> {
        self.embedded_parser(source, offset)
            .parse_delimited(Parser::parse_type_node, false, || {
                "unexpected token in the template literal type".into()
            })
    }

    fn parse_mapped_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_mapped_readonly_modifier(&mut self) -> ParseResult<TypeMappedModifier> {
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

    fn parse_mapped_optional_modifier(&mut self) -> ParseResult<TypeMappedModifier> {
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

    fn looks_like_mapped_type(&self) -> bool {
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

    fn parse_type_match(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_type_match_block(&mut self) -> ParseResult<TypeMatchBlock> {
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

    fn parse_type_query(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_entity_name(&mut self) -> ParseResult<EntityName> {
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

    fn parse_type_arguments(&mut self) -> ParseResult<Vec<TypeNode>> {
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

    fn parse_primary_type_arguments(&mut self) -> ParseResult<Vec<TypeNode>> {
        if self.stop_postfix_at_line_break
            && self.check_punct(Punctuation::Less)
            && self.current().line_break_before
            && self.looks_like_interface_member_signature_at(self.index)
        {
            return Ok(Vec::new());
        }

        self.parse_type_arguments()
    }

    fn parse_tuple_type(&mut self) -> ParseResult<TypeNode> {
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

    fn parse_string_literal(&mut self) -> ParseResult<StringLiteral> {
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

    fn parse_module_export_name(&mut self, allow_string: bool) -> ParseResult<ModuleExportName> {
        if self.check(TokenKind::String) {
            if !allow_string {
                return Err(
                    self.error_current("a string is not allowed as a module namespace export name")
                );
            }
            return Ok(ModuleExportName::String(self.parse_string_literal()?));
        }

        Ok(ModuleExportName::Identifier(self.expect_word_identifier()?))
    }

    fn finish_statement(&mut self) -> ParseResult<()> {
        if self.eat_punct(Punctuation::Semicolon) {
            return Ok(());
        }

        if self.at_eof()
            || self.check_punct(Punctuation::RightBrace)
            || self.current().line_break_before
        {
            return Ok(());
        }

        Err(self.error_current(format!(
            "expected `;` or a line break, found `{}`",
            self.current().text
        )))
    }

    fn is_type_only_specifier(&mut self) -> bool {
        if !self.check_keyword(Keyword::Type) {
            return false;
        }

        let starts_name = match self.peek(1).kind {
            TokenKind::Identifier | TokenKind::String => true,
            TokenKind::Keyword(Keyword::As) => {
                matches!(
                    self.peek(2).kind,
                    TokenKind::Punctuation(Punctuation::RightBrace | Punctuation::Comma)
                ) || (self.peek(2).kind == TokenKind::Keyword(Keyword::As)
                    && (matches!(
                        self.peek(3).kind,
                        TokenKind::Identifier | TokenKind::String | TokenKind::Keyword(_)
                    )))
            }
            TokenKind::Keyword(_) => true,
            _ => false,
        };
        if !starts_name {
            return false;
        }

        self.bump();
        true
    }

    fn looks_like_type_alias_declaration(&self) -> bool {
        self.check_keyword(Keyword::Type)
            && matches!(
                self.peek(1).kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
            && matches!(
                self.peek(2).kind,
                TokenKind::Punctuation(
                    Punctuation::Assign
                        | Punctuation::Less
                        | Punctuation::Colon
                        | Punctuation::LeftBrace
                )
            )
    }

    fn looks_like_arrow_parameters(&self) -> bool {
        self.looks_like_arrow_parameters_at(self.index)
    }

    fn looks_like_interface_accessor(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Get | Keyword::Set)
        ) && self.starts_member_name_at(1)
    }

    fn looks_like_async_member_modifier(&self) -> bool {
        if !self.check_keyword(Keyword::Async) || self.peek(1).line_break_before {
            return false;
        }

        match self.peek(1).kind {
            TokenKind::Punctuation(Punctuation::Star) => true,
            TokenKind::Identifier | TokenKind::String | TokenKind::Int | TokenKind::Float => true,
            TokenKind::Keyword(_) => !matches!(
                self.peek(1).kind,
                TokenKind::Keyword(
                    Keyword::Get
                        | Keyword::Set
                        | Keyword::Static
                        | Keyword::Public
                        | Keyword::Private
                        | Keyword::Protected
                        | Keyword::Readonly
                        | Keyword::Abstract
                )
            ),
            TokenKind::Punctuation(Punctuation::LeftBracket) => true,
            _ => false,
        }
    }

    fn looks_like_type_computation_if(&self) -> bool {
        if !self.check_keyword(Keyword::If)
            || self.peek(1).kind != TokenKind::Punctuation(Punctuation::LeftParen)
        {
            return false;
        }

        let mut index = self.index + 1;
        let mut paren_depth = 0usize;
        let mut brace_depth = 0usize;
        let mut bracket_depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => {
                    paren_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    paren_depth = paren_depth.saturating_sub(1);
                    if paren_depth == 0 {
                        break;
                    }
                }
                TokenKind::Punctuation(Punctuation::LeftBrace) => {
                    brace_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightBrace) => {
                    brace_depth = brace_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::LeftBracket) => {
                    bracket_depth += 1;
                }
                TokenKind::Punctuation(Punctuation::RightBracket) => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::Colon | Punctuation::Assign)
                    if paren_depth == 1 && brace_depth == 0 && bracket_depth == 0 =>
                {
                    return false;
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }

        self.token_at(index + 1).kind == TokenKind::Punctuation(Punctuation::LeftBrace)
    }

    fn looks_like_interface_member_signature_at(&self, start: usize) -> bool {
        let mut index = start;
        if self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Less) {
            let mut depth = 0usize;
            loop {
                match self.token_at(index).kind {
                    TokenKind::Punctuation(Punctuation::Less) => depth += 1,
                    TokenKind::Punctuation(Punctuation::Greater) => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            index += 1;
                            break;
                        }
                    }
                    TokenKind::Eof => return false,
                    _ => {}
                }
                index += 1;
            }
        }

        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::LeftParen) {
            return false;
        }

        let mut depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let next = self.token_at(index + 1);
                        return matches!(
                            next.kind,
                            TokenKind::Punctuation(Punctuation::Colon | Punctuation::LeftBrace)
                        );
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
    }

    fn looks_like_class_accessor(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Get | Keyword::Set)
        ) && self.starts_member_name_at(1)
    }

    fn starts_member_name_at(&self, offset: usize) -> bool {
        matches!(
            self.peek(offset).kind,
            TokenKind::Identifier
                | TokenKind::String
                | TokenKind::Int
                | TokenKind::Float
                | TokenKind::Punctuation(Punctuation::LeftBracket)
                | TokenKind::Keyword(_)
        )
    }

    fn looks_like_arrow_parameters_at(&self, start_index: usize) -> bool {
        if self.token_at(start_index).kind != TokenKind::Punctuation(Punctuation::LeftParen) {
            return false;
        }

        let mut depth = 0usize;
        let mut index = start_index;
        loop {
            let token = self.token_at(index);
            match token.kind {
                TokenKind::Punctuation(Punctuation::LeftParen) => depth += 1,
                TokenKind::Punctuation(Punctuation::RightParen) => {
                    depth -= 1;
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }

        if self.token_at(index).kind == TokenKind::Punctuation(Punctuation::Arrow) {
            return true;
        }

        if self.token_at(index).kind != TokenKind::Punctuation(Punctuation::Colon) {
            return false;
        }

        index += 1;
        let mut angle_depth = 0usize;
        let mut bracket_depth = 0usize;
        loop {
            match self.token_at(index).kind {
                TokenKind::Punctuation(Punctuation::Arrow)
                    if angle_depth == 0 && bracket_depth == 0 =>
                {
                    return true;
                }
                TokenKind::Punctuation(Punctuation::Less) => angle_depth += 1,
                TokenKind::Punctuation(Punctuation::Greater) => {
                    angle_depth = angle_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::LeftBracket) => bracket_depth += 1,
                TokenKind::Punctuation(Punctuation::RightBracket) => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                }
                TokenKind::Punctuation(Punctuation::Comma)
                    if angle_depth == 0 && bracket_depth == 0 =>
                {
                    return false;
                }
                TokenKind::Punctuation(
                    Punctuation::LeftParen
                    | Punctuation::LeftBrace
                    | Punctuation::RightParen
                    | Punctuation::RightBrace
                    | Punctuation::Semicolon,
                )
                | TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
    }

    fn try_type_arguments(&mut self, accepts_suffix: fn(&Token) -> bool) -> Option<Vec<TypeNode>> {
        if !self.check_punct(Punctuation::Less) {
            return None;
        }
        let start = self.index;
        let observed_eof = self.observed_truncated_eof.get();
        if let Ok(arguments) = self.parse_type_arguments() {
            if accepts_suffix(self.current()) {
                return Some(arguments);
            }
        }
        self.index = start;
        self.observed_truncated_eof.set(observed_eof);
        None
    }

    fn try_call_type_arguments(&mut self) -> Option<Vec<TypeNode>> {
        self.try_type_arguments(|next| {
            matches!(
                next.kind,
                TokenKind::Punctuation(Punctuation::LeftParen | Punctuation::LeftBrace)
            )
        })
    }

    fn is_new_suffix(next: &Token) -> bool {
        next.line_break_before
            || matches!(
                next.kind,
                TokenKind::Eof
                    | TokenKind::Punctuation(
                        Punctuation::LeftParen
                            | Punctuation::LeftBrace
                            | Punctuation::Semicolon
                            | Punctuation::RightBrace
                            | Punctuation::RightParen
                            | Punctuation::RightBracket
                            | Punctuation::Comma
                            | Punctuation::Dot
                            | Punctuation::LeftBracket
                            | Punctuation::QuestionDot
                    )
            )
    }

    fn current(&self) -> &Token {
        self.token_at(self.index)
    }

    fn token_at(&self, index: usize) -> &Token {
        let last = self.tokens.len() - 1;
        if index >= last {
            if self.lexical_error.is_some() {
                self.observed_truncated_eof.set(true);
            }
            return &self.tokens[last];
        }
        &self.tokens[index]
    }

    fn peek(&self, offset: usize) -> &Token {
        self.token_at(self.index + offset)
    }

    fn previous(&self) -> &Token {
        self.token_at(self.index.saturating_sub(1))
    }

    fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
        token
    }

    fn at_eof(&self) -> bool {
        matches!(self.current().kind, TokenKind::Eof)
    }

    fn check(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }

    fn check_keyword(&self, keyword: Keyword) -> bool {
        self.current().kind == TokenKind::Keyword(keyword)
    }

    fn check_word(&self, word: &str) -> bool {
        self.current().text == word
            && matches!(
                self.current().kind,
                TokenKind::Identifier | TokenKind::Keyword(_)
            )
    }

    fn check_punct(&self, punctuation: Punctuation) -> bool {
        self.current().kind == TokenKind::Punctuation(punctuation)
    }

    fn eat_keyword(&mut self, keyword: Keyword) -> bool {
        if self.check_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_punct(&mut self, punctuation: Punctuation) -> bool {
        if self.check_punct(punctuation) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect_keyword(&mut self, keyword: Keyword, message: &str) -> ParseResult<Token> {
        if self.check_keyword(keyword) {
            Ok(self.bump())
        } else {
            Err(Diagnostic::error(
                self.current().span,
                format!("{message}, found `{}`", self.current().text),
            ))
        }
    }

    fn expect_punct(&mut self, punctuation: Punctuation, message: &str) -> ParseResult<Token> {
        if self.check_punct(punctuation) {
            Ok(self.bump())
        } else {
            Err(Diagnostic::error(
                self.current().span,
                format!("{message}, found `{}`", self.current().text),
            ))
        }
    }

    fn expect_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        let is_identifier = match token.kind {
            TokenKind::Identifier => !is_forbidden_binding_name(&token.text),
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        };
        if !is_identifier {
            let message =
                if token.kind == TokenKind::Identifier && is_forbidden_binding_name(&token.text) {
                    format!(
                        "`{}` is a reserved word and cannot be used as an identifier",
                        token.text
                    )
                } else {
                    format!("expected an identifier, found `{}`", token.text)
                };
            return Err(Diagnostic::error(token.span, message));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    fn expect_binding_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        let is_identifier = match token.kind {
            TokenKind::Identifier => !is_forbidden_binding_name(&token.text),
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        };
        if !is_identifier {
            let message =
                if token.kind == TokenKind::Identifier && is_forbidden_binding_name(&token.text) {
                    format!(
                        "`{}` is a reserved word and cannot be used as a binding identifier",
                        token.text
                    )
                } else {
                    format!("expected a binding identifier, found `{}`", token.text)
                };
            return Err(Diagnostic::error(token.span, message));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    fn starts_identifier(&self) -> bool {
        self.starts_identifier_at(0)
    }

    fn starts_identifier_at(&self, offset: usize) -> bool {
        match self.peek(offset).kind {
            TokenKind::Identifier => true,
            TokenKind::Keyword(keyword) => !is_forbidden_binding_keyword(keyword),
            _ => false,
        }
    }

    fn anonymous_identifier(&self) -> Identifier {
        Identifier::new(Span::empty(self.current().span.start), "")
    }

    fn expect_word_identifier(&mut self) -> ParseResult<Identifier> {
        let token = self.current().clone();
        if !matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_)) {
            return Err(Diagnostic::error(
                token.span,
                format!("expected a name, found `{}`", token.text),
            ));
        }
        self.bump();
        Ok(Identifier::new(token.span, token.text))
    }

    fn error_current(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error(self.current().span, message)
    }
}

fn scan_local_macro_signatures(tokens: &[Token]) -> HashMap<String, Vec<bool>> {
    let mut macro_type_parameters = HashMap::new();
    let mut index = 0usize;

    while index + 1 < tokens.len() {
        if let TokenKind::Keyword(Keyword::Macro) = tokens[index].kind {
            let name_token = &tokens[index + 1];
            if is_word_token(name_token) {
                if let Some(flags) = scan_macro_parameter_type_flags(tokens, index + 2) {
                    macro_type_parameters.insert(name_token.text.clone(), flags);
                }
            }
        }
        index += 1;
    }

    macro_type_parameters
}

fn is_word_token(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Identifier | TokenKind::Keyword(_))
}

fn scan_macro_parameter_type_flags(tokens: &[Token], mut index: usize) -> Option<Vec<bool>> {
    if token_is_punctuation(tokens.get(index), Punctuation::Less) {
        let mut depth = 0usize;
        loop {
            let token = tokens.get(index)?;
            match token.kind {
                TokenKind::Punctuation(Punctuation::Less) => depth += 1,
                TokenKind::Punctuation(Punctuation::Greater) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                TokenKind::Eof => return None,
                _ => {}
            }
            index += 1;
        }
    }

    if !token_is_punctuation(tokens.get(index), Punctuation::LeftParen) {
        return None;
    }
    index += 1;

    let mut flags = Vec::new();
    let mut segment_start = index;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;

    loop {
        let token = tokens.get(index)?;
        match token.kind {
            TokenKind::Punctuation(Punctuation::LeftParen) => paren_depth += 1,
            TokenKind::Punctuation(Punctuation::RightParen) => {
                if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 && angle_depth == 0 {
                    if index > segment_start || !flags.is_empty() {
                        flags.push(parameter_uses_type_node(&tokens[segment_start..index]));
                    }
                    return Some(flags);
                }
                paren_depth = paren_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBracket) => bracket_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBracket) => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::LeftBrace) => brace_depth += 1,
            TokenKind::Punctuation(Punctuation::RightBrace) => {
                brace_depth = brace_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::Less) => angle_depth += 1,
            TokenKind::Punctuation(Punctuation::Greater) => {
                angle_depth = angle_depth.saturating_sub(1);
            }
            TokenKind::Punctuation(Punctuation::Comma)
                if paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth == 0 =>
            {
                flags.push(parameter_uses_type_node(&tokens[segment_start..index]));
                segment_start = index + 1;
            }
            TokenKind::Eof => return None,
            _ => {}
        }
        index += 1;
    }
}

fn parameter_uses_type_node(tokens: &[Token]) -> bool {
    let Some(colon) = tokens
        .iter()
        .position(|token| token.kind == TokenKind::Punctuation(Punctuation::Colon))
    else {
        return false;
    };

    let Some(first) = tokens.get(colon + 1) else {
        return false;
    };
    if first.text == "TypeNode" {
        return true;
    }
    tokens
        .get(colon + 2)
        .is_some_and(|token| token.kind == TokenKind::Punctuation(Punctuation::Dot))
        && tokens
            .get(colon + 3)
            .is_some_and(|token| token.text == "TypeNode")
}

fn token_is_punctuation(token: Option<&Token>, punctuation: Punctuation) -> bool {
    token.is_some_and(|token| token.kind == TokenKind::Punctuation(punctuation))
}

fn quote_spread_is_in_list_position(tokens: &[Token], index: usize) -> bool {
    let previous = index
        .checked_sub(1)
        .and_then(|previous| tokens.get(previous));
    let next = tokens.get(index + 1);

    let next_is_list_delimiter = next.is_some_and(|token| {
        matches!(
            token.kind,
            TokenKind::Punctuation(
                Punctuation::RightBrace
                    | Punctuation::RightParen
                    | Punctuation::RightBracket
                    | Punctuation::Comma
                    | Punctuation::Semicolon
                    | Punctuation::Greater
            )
        )
    });
    let previous_is_list_delimiter = previous.is_some_and(|token| {
        matches!(
            token.kind,
            TokenKind::Punctuation(
                Punctuation::LeftBrace
                    | Punctuation::LeftParen
                    | Punctuation::LeftBracket
                    | Punctuation::Comma
                    | Punctuation::Semicolon
            )
        ) || (token.kind == TokenKind::Punctuation(Punctuation::Less) && next_is_list_delimiter)
    });

    let token = tokens.get(index);
    let next_line_break = next.is_some_and(|token| token.line_break_before);
    let has_line_boundary = token.is_some_and(|token| token.line_break_before) || next_line_break;
    let starts_line = token.is_some_and(|token| token.line_break_before);
    let previous_expects_expression =
        previous.is_some_and(quote_spread_previous_expects_expression);

    (previous_is_list_delimiter && (next_is_list_delimiter || has_line_boundary))
        || (starts_line
            && (next_is_list_delimiter || next_line_break)
            && !previous_expects_expression)
}

fn quote_spread_previous_expects_expression(token: &Token) -> bool {
    match token.kind {
        TokenKind::Punctuation(punctuation) => matches!(
            punctuation,
            Punctuation::Dot
                | Punctuation::QuestionDot
                | Punctuation::Colon
                | Punctuation::Question
                | Punctuation::At
                | Punctuation::Arrow
                | Punctuation::Ellipsis
                | Punctuation::Assign
                | Punctuation::Plus
                | Punctuation::Minus
                | Punctuation::Star
                | Punctuation::Slash
                | Punctuation::Percent
                | Punctuation::StarStar
                | Punctuation::PlusAssign
                | Punctuation::MinusAssign
                | Punctuation::StarAssign
                | Punctuation::SlashAssign
                | Punctuation::PercentAssign
                | Punctuation::StarStarAssign
                | Punctuation::AmpersandAmpersandAssign
                | Punctuation::PipePipeAssign
                | Punctuation::QuestionQuestionAssign
                | Punctuation::AmpersandAssign
                | Punctuation::PipeAssign
                | Punctuation::CaretAssign
                | Punctuation::Equal
                | Punctuation::StrictEqual
                | Punctuation::NotEqual
                | Punctuation::StrictNotEqual
                | Punctuation::Less
                | Punctuation::LessEqual
                | Punctuation::LessLessAssign
                | Punctuation::Greater
                | Punctuation::GreaterEqual
                | Punctuation::GreaterGreaterAssign
                | Punctuation::GreaterGreaterGreaterAssign
                | Punctuation::AmpersandAmpersand
                | Punctuation::PipePipe
                | Punctuation::QuestionQuestion
                | Punctuation::Ampersand
                | Punctuation::Pipe
                | Punctuation::Caret
                | Punctuation::Tilde
                | Punctuation::Bang
                | Punctuation::PlusPlus
                | Punctuation::MinusMinus
        ),
        TokenKind::Keyword(keyword) => matches!(
            keyword,
            Keyword::Return
                | Keyword::Yield
                | Keyword::Await
                | Keyword::Throw
                | Keyword::Typeof
                | Keyword::Void
                | Keyword::Delete
                | Keyword::New
                | Keyword::As
                | Keyword::In
                | Keyword::InstanceOf
                | Keyword::Of
                | Keyword::Extends
                | Keyword::Else
                | Keyword::Case
        ),
        _ => false,
    }
}

fn quote_placeholder(_index: usize, length: usize) -> String {
    "_".repeat(length)
}

fn quote_recovery_score(node: &QuoteNode) -> usize {
    match node {
        QuoteNode::SourceFile(file) => file.statements.len().max(1),
        _ => 1,
    }
}

fn quote_recovery_line_ranges(source: &str, offset: usize) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (index, character) in source.char_indices() {
        if character == '\n' {
            ranges.push((start, index));
            start = index + 1;
        }
    }
    ranges.push((start, source.len()));
    let offset = offset.min(source.len());
    let containing = ranges
        .iter()
        .position(|(line_start, line_end)| *line_start <= offset && offset <= *line_end)
        .unwrap_or(ranges.len().saturating_sub(1));
    let mut candidates = Vec::new();
    let mut order = vec![containing];
    order.extend((0..containing).rev());
    order.extend((containing + 1)..ranges.len());
    for index in order {
        let (line_start, line_end) = ranges[index];
        if line_end > line_start
            && !source[line_start..line_end]
                .chars()
                .all(char::is_whitespace)
        {
            candidates.push((line_start, line_end));
            if candidates.len() >= 6 {
                break;
            }
        }
    }
    candidates
}

fn mask_quote_range(source: &mut String, line_start: usize, line_end: usize) {
    let replacement = source[line_start..line_end]
        .chars()
        .map(|character| " ".repeat(character.len_utf8()))
        .collect::<String>();
    source.replace_range(line_start..line_end, &replacement);
}

fn quote_spread_placeholder(index: usize, length: usize) -> String {
    let mut placeholder = format!("__qs{index}");
    placeholder.truncate(length);
    placeholder.push_str(&"_".repeat(length.saturating_sub(placeholder.len())));
    placeholder
}

pub(crate) fn quote_category_for_name(name: &str) -> QuoteCategory {
    match name {
        "SourceFile" => QuoteCategory::SourceFile,
        "SourceFileNode" => QuoteCategory::SourceFileNode,
        "TypeNode"
        | "TypeReference"
        | "NamedType"
        | "ArrayType"
        | "ArrayTypeNode"
        | "TupleType"
        | "TupleTypeNode"
        | "LiteralType"
        | "TypeQuery"
        | "TypeofType"
        | "ConditionalType"
        | "MappedType"
        | "TemplateLiteralType"
        | "TypeMatchExpression"
        | "FunctionType"
        | "ArrowFunctionType"
        | "ObjectType"
        | "IndexedAccessType" => QuoteCategory::TypeNode,
        "ClassDeclaration" => QuoteCategory::ClassDeclaration,
        "FunctionDeclaration" => QuoteCategory::FunctionDeclaration,
        "InterfaceDeclaration" => QuoteCategory::InterfaceDeclaration,
        "EnumDeclaration" => QuoteCategory::EnumDeclaration,
        "TypeAliasDeclaration" | "TypeDeclaration" => QuoteCategory::TypeAliasDeclaration,
        "NamespaceDeclaration" => QuoteCategory::NamespaceDeclaration,
        "AnnotationDeclaration" => QuoteCategory::AnnotationDeclaration,
        "MacroDeclaration" => QuoteCategory::MacroDeclaration,
        "ImportDeclaration" => QuoteCategory::ImportDeclaration,
        "ExportDeclaration" => QuoteCategory::ExportDeclaration,
        "Statement" | "StatementNode" => QuoteCategory::Statement,
        "Declaration" | "DeclarationNode" => QuoteCategory::Declaration,
        "ClassMember"
        | "MethodDeclaration"
        | "ClassMethodDeclaration"
        | "ClassFieldDeclaration"
        | "ClassGetterDeclaration"
        | "ClassSetterDeclaration"
        | "ClassConstructorDeclaration"
        | "IndexSignatureDeclaration"
        | "StaticBlockDeclaration" => QuoteCategory::ClassMember,
        "InterfaceMember"
        | "InterfaceFieldDeclaration"
        | "InterfaceMethodDeclaration"
        | "InterfaceGetterDeclaration"
        | "InterfaceSetterDeclaration"
        | "InterfaceCallSignature"
        | "InterfaceConstructSignature" => QuoteCategory::InterfaceMember,
        "Parameter" => QuoteCategory::Parameter,
        "Pattern" | "PatternNode" => QuoteCategory::Pattern,
        "Identifier" => QuoteCategory::Identifier,
        "Annotation" => QuoteCategory::Annotation,
        "Literal" => QuoteCategory::Expression,
        "IntLiteral" | "FloatLiteral" | "StringLiteral" | "BooleanLiteral" | "NullLiteral"
        | "UndefinedLiteral" | "TemplateLiteral" => QuoteCategory::Expression,
        value if value.ends_with("Expression") => QuoteCategory::Expression,
        value if value.ends_with("Statement") => QuoteCategory::Statement,
        value if value.ends_with("Declaration") => QuoteCategory::Declaration,
        value if value.ends_with("Pattern") => QuoteCategory::Pattern,
        _ => QuoteCategory::Generic,
    }
}

fn type_node_matches_name(type_node: &TypeNode, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "TypeNode" | "Type" => true,
        "TypeReference" | "NamedType" => matches!(
            type_node.kind,
            TypeNodeKind::Named { .. } | TypeNodeKind::Qualified { .. }
        ),
        "ArrayType" | "ArrayTypeNode" => matches!(type_node.kind, TypeNodeKind::Array(_)),
        "IndexedAccessType" => matches!(type_node.kind, TypeNodeKind::IndexedAccess { .. }),
        "TupleType" | "TupleTypeNode" => matches!(type_node.kind, TypeNodeKind::Tuple(_)),
        "UnionType" | "UnionTypeNode" => matches!(type_node.kind, TypeNodeKind::Union(_)),
        "IntersectionType" | "IntersectionTypeNode" => {
            matches!(type_node.kind, TypeNodeKind::Intersection(_))
        }
        "LiteralType" => matches!(type_node.kind, TypeNodeKind::Literal(_)),
        "TypeQuery" | "TypeofType" => matches!(type_node.kind, TypeNodeKind::TypeQuery(_)),
        "ConditionalType" => matches!(type_node.kind, TypeNodeKind::Conditional { .. }),
        "MappedType" => matches!(type_node.kind, TypeNodeKind::Mapped(_)),
        "TemplateLiteralType" => {
            matches!(type_node.kind, TypeNodeKind::TemplateLiteral(_))
        }
        "TypeMatchExpression" => matches!(type_node.kind, TypeNodeKind::Match(_)),
        "FunctionType" | "ArrowFunctionType" => {
            matches!(type_node.kind, TypeNodeKind::Function(_))
        }
        "ObjectType" => matches!(type_node.kind, TypeNodeKind::Object(_)),
        _ => true,
    }
}

fn expression_matches_name(kind: &ExpressionKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Expression" | "ExpressionNode" => true,
        "Identifier" | "IdentifierExpression" => matches!(kind, ExpressionKind::Identifier(_)),
        "IntLiteral" => matches!(kind, ExpressionKind::IntLiteral(_)),
        "FloatLiteral" => matches!(kind, ExpressionKind::FloatLiteral(_)),
        "StringLiteral" => matches!(kind, ExpressionKind::StringLiteral(_)),
        "BooleanLiteral" => matches!(kind, ExpressionKind::BooleanLiteral(_)),
        "NullLiteral" => matches!(kind, ExpressionKind::NullLiteral),
        "UndefinedLiteral" => matches!(kind, ExpressionKind::UndefinedLiteral),
        "ThisExpression" => matches!(kind, ExpressionKind::This),
        "SuperExpression" => matches!(kind, ExpressionKind::Super),
        "ArrayLiteral" | "ArrayLiteralExpression" | "ArrayExpression" => {
            matches!(kind, ExpressionKind::ArrayLiteral(_))
        }
        "ParenthesizedExpression" => matches!(kind, ExpressionKind::Parenthesized(_)),
        "UnaryExpression" => matches!(kind, ExpressionKind::Unary { .. }),
        "UpdateExpression" => matches!(kind, ExpressionKind::Update { .. }),
        "BinaryExpression" | "ComparisonExpression" => {
            matches!(
                kind,
                ExpressionKind::Binary { .. } | ExpressionKind::InstanceOf { .. }
            )
        }
        "InstanceOfExpression" => matches!(kind, ExpressionKind::InstanceOf { .. }),
        "ConditionalExpression" | "TernaryExpression" => {
            matches!(kind, ExpressionKind::Conditional { .. })
        }
        "AssignmentExpression" => matches!(kind, ExpressionKind::Assignment { .. }),
        "CallExpression" => matches!(kind, ExpressionKind::Call { .. }),
        "MemberExpression" | "PropertyAccessExpression" => {
            matches!(kind, ExpressionKind::Member { .. })
        }
        "IndexExpression" | "ElementAccessExpression" => {
            matches!(kind, ExpressionKind::Index { .. })
        }
        "NewExpression" => matches!(kind, ExpressionKind::New { .. }),
        "AwaitExpression" => matches!(kind, ExpressionKind::Await(_)),
        "YieldExpression" => matches!(kind, ExpressionKind::Yield(_)),
        "ArrowFunctionExpression" | "ArrowExpression" => {
            matches!(kind, ExpressionKind::Arrow(_))
        }
        "FunctionExpression" | "GeneratorFunctionExpression" => {
            matches!(kind, ExpressionKind::Function(_))
        }
        "ClassExpression" => matches!(kind, ExpressionKind::Class(_)),
        "ImportExpression" | "DynamicImportExpression" => {
            matches!(kind, ExpressionKind::Import(_))
        }
        "AsExpression" | "CastExpression" => matches!(kind, ExpressionKind::As { .. }),
        "MatchExpression" => matches!(kind, ExpressionKind::Match(_)),
        "TemplateLiteral" | "TemplateExpression" => {
            matches!(kind, ExpressionKind::Template(_))
        }
        "QuoteExpression" => matches!(kind, ExpressionKind::Quote(_)),
        "AnnotationExpression" => matches!(kind, ExpressionKind::Annotation(_)),
        name if name.ends_with("Expression") => false,
        _ => true,
    }
}

fn statement_matches_name(kind: &StatementKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Statement" | "StatementNode" | "Declaration" | "DeclarationNode" => true,
        "ImportDeclaration" => matches!(kind, StatementKind::Import(_)),
        "ExportDeclaration" => matches!(kind, StatementKind::Export(_)),
        "FunctionDeclaration" => matches!(kind, StatementKind::Function(_)),
        "ClassDeclaration" => matches!(kind, StatementKind::Class(_)),
        "EnumDeclaration" => matches!(kind, StatementKind::Enum(_)),
        "TypeAliasDeclaration" => matches!(kind, StatementKind::TypeAlias(_)),
        "InterfaceDeclaration" => matches!(kind, StatementKind::Interface(_)),
        "NamespaceDeclaration" => matches!(kind, StatementKind::Namespace(_)),
        "AnnotationDeclaration" => matches!(kind, StatementKind::Annotation(_)),
        "MacroDeclaration" => matches!(kind, StatementKind::Macro(_)),
        "VariableStatement" | "VariableDeclaration" => {
            matches!(kind, StatementKind::Variable(_))
        }
        "ReturnStatement" => matches!(kind, StatementKind::Return(_)),
        "IfStatement" => matches!(kind, StatementKind::If(_)),
        "WhileStatement" => matches!(kind, StatementKind::While(_)),
        "DoWhileStatement" => matches!(kind, StatementKind::DoWhile(_)),
        "ForStatement" => matches!(kind, StatementKind::For(_)),
        "ForInStatement" => matches!(kind, StatementKind::ForIn(_)),
        "ForOfStatement" => matches!(kind, StatementKind::ForOf(_)),
        "BreakStatement" => matches!(kind, StatementKind::Break(_)),
        "ContinueStatement" => matches!(kind, StatementKind::Continue(_)),
        "TryStatement" => matches!(kind, StatementKind::Try(_)),
        "UsingStatement" => matches!(kind, StatementKind::Using(_)),
        "BlockStatement" => matches!(kind, StatementKind::Block(_)),
        "ExpressionStatement" => matches!(kind, StatementKind::Expression(_)),
        "EmptyStatement" => matches!(kind, StatementKind::Empty),
        "DeclareGlobalDeclaration" => matches!(kind, StatementKind::DeclareGlobal(_)),
        _ => false,
    }
}

fn pattern_matches_name(kind: &PatternKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };

    if expected == "SourceFile" || expected == "SourceFileNode" {
        return false;
    }

    match expected {
        "Pattern" | "PatternNode" => true,
        "BindingPattern" => matches!(kind, PatternKind::Binding(_)),
        "TypePattern" => matches!(kind, PatternKind::Type { .. }),
        "OrPattern" | "UnionPattern" => matches!(kind, PatternKind::Or(_)),
        "ArrayPattern" => matches!(kind, PatternKind::Array(_)),
        "EnumPattern" | "EnumMemberPattern" => matches!(kind, PatternKind::Enum { .. }),
        "WildcardPattern" => matches!(kind, PatternKind::Wildcard),
        "HolePattern" => matches!(kind, PatternKind::Hole),
        "RestPattern" => matches!(kind, PatternKind::Rest(_)),
        "LiteralPattern" => matches!(kind, PatternKind::Literal(_)),
        "FloatConstantPattern" => matches!(kind, PatternKind::FloatConstant(_)),
        name if name.ends_with("Pattern") => false,
        _ => true,
    }
}

fn class_member_matches_name(kind: &ClassMemberKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    expected == "ClassMember" || crate::macros::class_member_kind_name(kind) == expected
}

fn interface_member_matches_name(kind: &InterfaceMemberKind, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    expected == "InterfaceMember" || crate::macros::interface_member_kind_name(kind) == expected
}

fn is_declaration_statement(kind: &StatementKind) -> bool {
    !matches!(
        kind,
        StatementKind::Variable(_)
            | StatementKind::Return(_)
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
            | StatementKind::Empty
    )
}

fn arrow_body_end(body: &ArrowFunctionBody) -> usize {
    match body {
        ArrowFunctionBody::Block(block) => block.span.end,
        ArrowFunctionBody::Expression(expression) => expression.span.end,
    }
}

fn is_catch_pattern(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Binding(_) => true,
        PatternKind::Type {
            binding: Some(_), ..
        } => true,
        PatternKind::Or(alternatives) => {
            !alternatives.is_empty() && alternatives.iter().all(is_catch_pattern)
        }
        _ => false,
    }
}

fn is_contextual_identifier_keyword(keyword: Keyword) -> bool {
    matches!(
        keyword,
        Keyword::Type
            | Keyword::From
            | Keyword::As
            | Keyword::Constructor
            | Keyword::Get
            | Keyword::Set
            | Keyword::Readonly
            | Keyword::Static
            | Keyword::Of
            | Keyword::Namespace
            | Keyword::Abstract
            | Keyword::Unknown
            | Keyword::Never
            | Keyword::Infer
    )
}

fn is_forbidden_binding_keyword(keyword: Keyword) -> bool {
    keyword.is_reserved_word()
}

fn is_forbidden_binding_name(name: &str) -> bool {
    lexer::is_reserved_word(name)
}

fn variable_kind(kind: &TokenKind) -> VariableKind {
    match kind {
        TokenKind::Keyword(Keyword::Let) => VariableKind::Let,
        TokenKind::Keyword(Keyword::Const) => VariableKind::Const,
        _ => unreachable!("caller checked the variable keyword"),
    }
}

fn binary_operator(kind: &TokenKind) -> Option<(BinaryOperator, u8, bool)> {
    let result = match kind {
        TokenKind::Punctuation(Punctuation::PipePipe) => (BinaryOperator::LogicalOr, 1, false),
        TokenKind::Punctuation(Punctuation::QuestionQuestion) => {
            (BinaryOperator::NullishCoalescing, 1, false)
        }
        TokenKind::Punctuation(Punctuation::AmpersandAmpersand) => {
            (BinaryOperator::LogicalAnd, 2, false)
        }
        TokenKind::Punctuation(Punctuation::Pipe) => (BinaryOperator::BitwiseOr, 3, false),
        TokenKind::Punctuation(Punctuation::Caret) => (BinaryOperator::BitwiseXor, 4, false),
        TokenKind::Punctuation(Punctuation::Ampersand) => (BinaryOperator::BitwiseAnd, 5, false),
        TokenKind::Punctuation(Punctuation::Equal) => (BinaryOperator::Equal, 6, false),
        TokenKind::Punctuation(Punctuation::StrictEqual) => (BinaryOperator::StrictEqual, 6, false),
        TokenKind::Punctuation(Punctuation::NotEqual) => (BinaryOperator::NotEqual, 6, false),
        TokenKind::Punctuation(Punctuation::StrictNotEqual) => {
            (BinaryOperator::StrictNotEqual, 6, false)
        }
        TokenKind::Punctuation(Punctuation::Less) => (BinaryOperator::Less, 7, false),
        TokenKind::Punctuation(Punctuation::LessEqual) => (BinaryOperator::LessEqual, 7, false),
        TokenKind::Punctuation(Punctuation::Greater) => (BinaryOperator::Greater, 7, false),
        TokenKind::Punctuation(Punctuation::GreaterEqual) => {
            (BinaryOperator::GreaterEqual, 7, false)
        }
        TokenKind::Punctuation(Punctuation::Plus) => (BinaryOperator::Add, 9, false),
        TokenKind::Punctuation(Punctuation::Minus) => (BinaryOperator::Subtract, 9, false),
        TokenKind::Punctuation(Punctuation::Star) => (BinaryOperator::Multiply, 10, false),
        TokenKind::Punctuation(Punctuation::Slash) => (BinaryOperator::Divide, 10, false),
        TokenKind::Punctuation(Punctuation::Percent) => (BinaryOperator::Remainder, 10, false),
        TokenKind::Punctuation(Punctuation::StarStar) => (BinaryOperator::Exponent, 11, true),
        _ => return None,
    };

    Some(result)
}

fn logical_nullish_conflict(
    left: &Expression,
    operator: BinaryOperator,
    right: &Expression,
) -> bool {
    let is_nullish = |expression: &Expression| {
        matches!(
            expression.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::NullishCoalescing,
                ..
            }
        )
    };
    let is_logical = |expression: &Expression| {
        matches!(
            expression.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr,
                ..
            }
        )
    };

    match operator {
        BinaryOperator::NullishCoalescing => is_logical(left) || is_logical(right),
        BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr => {
            is_nullish(left) || is_nullish(right)
        }
        _ => false,
    }
}

fn is_escaped(source: &str, index: usize) -> bool {
    let bytes = source.as_bytes();
    let mut cursor = index;
    let mut count = 0usize;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        count += 1;
        cursor -= 1;
    }
    count % 2 == 1
}

fn find_template_expression_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start;
    let mut depth = 0usize;

    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'\'' | b'"' => {
                index = skip_template_quoted(source, index, bytes[index])?;
            }
            b'`' => {
                index = skip_template_quoted(source, index, b'`')?;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while index < bytes.len() {
                    if bytes[index] == b'\n'
                        || bytes[index] == b'\r'
                        || bytes[index..].starts_with(&[0xE2, 0x80, 0xA8])
                        || bytes[index..].starts_with(&[0xE2, 0x80, 0xA9])
                    {
                        break;
                    }
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                loop {
                    if index + 1 >= bytes.len() {
                        return None;
                    }
                    if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                        index += 2;
                        break;
                    }
                    index += 1;
                }
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' if depth == 0 => return Some(index),
            b'}' => {
                depth -= 1;
                index += 1;
            }
            _ => index += 1,
        }
    }

    None
}

fn skip_template_quoted(source: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

#[cfg(test)]
mod lexical_prefix_tests {
    use super::*;

    fn assert_error(source: &str, errors: Vec<Diagnostic>, message: &str, token: &str) {
        let start = source.rfind(token).unwrap();
        assert_eq!(
            errors,
            [Diagnostic::error(
                Span::new(start, start + token.len()),
                message
            )]
        );
    }

    #[test]
    fn reports_the_first_established_syntax_error() {
        for source in [
            r#"const x = { name: "unterminated"#,
            "const x = { bad: 1e! }",
        ] {
            assert_error(
                source,
                parse(source).unwrap_err(),
                "expected an expression, found `{`",
                "{",
            );
        }
        let source = "const x = ; /* unfinished";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `;`",
            ";",
        );
        let source = "const x = ;1e!";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `;`",
            ";",
        );
    }

    #[test]
    fn preserves_lexical_errors_when_the_prefix_is_valid_or_ambiguous() {
        for source in [
            r#"const x = "unterminated"#,
            "const x = 1e!",
            "const x = 1; /* unfinished",
            "const x = (a: Number = 1e!) => a",
            "const x = 1 + 0b2",
            "type T = -1e!",
            "/* unfinished",
        ] {
            assert_eq!(
                parse(source).unwrap_err(),
                lexer::tokenize(source).unwrap_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn fragments_share_prefix_and_trailing_token_diagnostics() {
        let source = "{ x: 1e! }";
        assert_error(
            source,
            parse_expression_fragment(source).unwrap_err(),
            "expected an expression, found `{`",
            "{",
        );
        let source = "x ; ; 1e!";
        assert_error(
            source,
            parse_expression_fragment(source).unwrap_err(),
            "unexpected token after the parsed expression",
            ";",
        );
        let source = "Array<1e!>";
        assert_eq!(
            parse_type_fragment(source).unwrap_err(),
            lexer::tokenize(source).unwrap_err()
        );
    }

    #[test]
    fn quote_prepass_leaves_full_parse_errors_visible() {
        let prefix = r#"import type { ClassDeclaration as Decl } from "std/ast"
const item: Decl = quote { Array<String> };"#;
        let expected = parse_syntax(prefix).unwrap_err();
        assert!(expected[0].message.contains("invalid quoted syntax"));
        assert_eq!(
            parse_syntax(&format!("{prefix} /* unfinished")).unwrap_err(),
            expected
        );
    }

    #[test]
    fn template_interpolations_report_absolute_byte_spans() {
        for source in [
            "const x = `雪${1e!}`",
            "type T = `雪${1e!}`",
            "const x = `雪${`é${1e!}`}`",
        ] {
            let start = source.find("1e").unwrap() + 1;
            assert_eq!(
                parse_syntax(source).unwrap_err(),
                [Diagnostic::error(
                    Span::new(start, start + 1),
                    "a numeric exponent must contain at least one decimal digit"
                )]
            );
        }
        let source = "const x = `雪${{ bad: 1e! }}`";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected an expression, found `{`",
            "{",
        );
        let source = "type T = `雪${; 1e!}`";
        assert_error(
            source,
            parse_syntax(source).unwrap_err(),
            "expected a type, found `;`",
            ";",
        );
    }
}
