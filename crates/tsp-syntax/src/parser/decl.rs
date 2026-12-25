//! Module items and declarations (grammar.ebnf 4.2–4.4).
//!
//! Parses imports, exports, annotations, type parameters, parameter lists,
//! the nine declaration forms, and class/interface members. Enum bodies are
//! parsed into either constant or tagged member lists; mixing the two forms
//! reports an error instead of producing a mixed `EnumBody`.

use tsp_diagnostics::Span;

use super::{is_identifier_kind, Parser};
use crate::ast::{
    AccessModifier, Annotation, AnnotationDeclaration, ClassDeclaration, ClassMember,
    ConstantEnumMember, Declaration, EnumBody, EnumConstantValue, EnumDeclaration,
    ExportDeclaration, ExportDefaultDeclaration, ExportKind, ExportModifier, ExportSpecifier,
    FunctionDeclaration, Ident, ImportClause, ImportDeclaration, ImportSpecifier,
    InterfaceDeclaration, InterfaceMember, MacroDeclaration, ModuleItem, NamespaceDeclaration,
    NamespaceItem, Parameter, Statement, StmtKind, TaggedEnumMember, TypeDeclaration,
    TypeParameter,
};
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    // ------------------------------------------------------------------
    // Module items
    // ------------------------------------------------------------------

    pub(super) fn parse_module_item(&mut self) -> ModuleItem {
        let annotations = self.parse_annotations();
        if self.at_keyword(Keyword::Import) && self.peek_kind(1) != TokenKind::LeftParen {
            return ModuleItem::Import(self.parse_import_declaration(annotations));
        }
        if self.at_keyword(Keyword::Export) {
            return self.parse_export_item(annotations);
        }
        ModuleItem::Statement(self.parse_statement_with_annotations(annotations))
    }

    fn parse_import_declaration(&mut self, annotations: Vec<Annotation>) -> ImportDeclaration {
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        self.bump();
        if self.at(TokenKind::StringLiteral) {
            let source = self.parse_string_literal_raw();
            let end = self.prev_end();
            self.expect_eos();
            return ImportDeclaration {
                annotations,
                is_type_only: false,
                clause: None,
                source,
                span: Span::new(self.source, start, end),
            };
        }
        let is_type_only = self.at_keyword(Keyword::Type) && self.type_is_import_modifier();
        if is_type_only {
            self.bump();
        }
        let clause = self.parse_import_clause();
        self.expect_keyword(Keyword::From, "`from`");
        let source = self.parse_string_literal_raw();
        let end = self.prev_end();
        self.expect_eos();
        ImportDeclaration {
            annotations,
            is_type_only,
            clause: Some(clause),
            source,
            span: Span::new(self.source, start, end),
        }
    }

    fn type_is_import_modifier(&self) -> bool {
        match self.peek_kind(1) {
            TokenKind::LeftBrace | TokenKind::Star => true,
            TokenKind::Keyword(Keyword::From) | TokenKind::Comma => false,
            kind => is_identifier_kind(kind),
        }
    }

    fn parse_import_clause(&mut self) -> ImportClause {
        let start = self.current().span.start;
        let mut default = None;
        let mut namespace = None;
        let mut named = None;
        if self.at_identifier() {
            default = self.parse_identifier();
            if self.eat(TokenKind::Comma) {
                if self.at(TokenKind::Star) {
                    namespace = Some(self.parse_namespace_import());
                } else if self.at(TokenKind::LeftBrace) {
                    named = Some(self.parse_named_imports());
                } else {
                    self.error(
                        self.current().span,
                        "expected `* as` or `{` after `,` in import clause",
                    );
                }
            }
        } else if self.at(TokenKind::Star) {
            namespace = Some(self.parse_namespace_import());
        } else if self.at(TokenKind::LeftBrace) {
            named = Some(self.parse_named_imports());
        } else {
            self.error(self.current().span, "expected import clause");
        }
        let end = self.prev_end().max(start);
        ImportClause {
            default,
            namespace,
            named,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_namespace_import(&mut self) -> Ident {
        self.expect(TokenKind::Star, "`*`");
        self.expect_keyword(Keyword::As, "`as`");
        self.expect_identifier("after `as`")
    }

    fn parse_named_imports(&mut self) -> Vec<ImportSpecifier> {
        self.expect(TokenKind::LeftBrace, "`{`");
        self.parse_delimited_list(TokenKind::RightBrace, "`}`", Parser::parse_import_specifier)
    }

    fn parse_import_specifier(&mut self) -> ImportSpecifier {
        let start = self.current().span.start;
        let is_type_only = self.at_keyword(Keyword::Type) && self.type_is_specifier_modifier();
        if is_type_only {
            self.bump();
        }
        let name = self.expect_identifier("in import/export specifier");
        let alias = if self.eat_keyword(Keyword::As) {
            Some(self.expect_identifier("after `as`"))
        } else {
            None
        };
        let end = self.prev_end();
        ImportSpecifier {
            is_type_only,
            name,
            alias,
            span: Span::new(self.source, start, end),
        }
    }

    fn type_is_specifier_modifier(&self) -> bool {
        match self.peek_kind(1) {
            TokenKind::Comma | TokenKind::RightBrace | TokenKind::Keyword(Keyword::As) => false,
            kind => is_identifier_kind(kind),
        }
    }

    fn parse_export_item(&mut self, annotations: Vec<Annotation>) -> ModuleItem {
        let export_token = self.bump();
        let start = annotations
            .first()
            .map_or(export_token.span.start, |annotation| annotation.span.start);
        if self.eat_keyword(Keyword::Default) {
            if self.at_class_start() {
                let declaration =
                    self.parse_class_declaration(annotations, ExportModifier::ExportDefault, start);
                return ModuleItem::Statement(
                    self.wrap_declaration(Declaration::Class(declaration), start),
                );
            }
            if self.at_function_start() {
                let declaration = self.parse_function_declaration(
                    annotations,
                    ExportModifier::ExportDefault,
                    start,
                );
                return ModuleItem::Statement(
                    self.wrap_declaration(Declaration::Function(declaration), start),
                );
            }
            let expr = self.parse_expression();
            let end = expr.span.end;
            self.expect_eos();
            return ModuleItem::ExportDefault(ExportDefaultDeclaration {
                annotations,
                is_type_only: false,
                expr,
                span: Span::new(self.source, start, end),
            });
        }
        let is_type_only = self.at_keyword(Keyword::Type)
            && matches!(self.peek_kind(1), TokenKind::LeftBrace | TokenKind::Star);
        if is_type_only {
            self.bump();
        }
        if self.at(TokenKind::LeftBrace) || self.at(TokenKind::Star) {
            let declaration = self.parse_export_declaration_body(annotations, is_type_only, start);
            return ModuleItem::Export(declaration);
        }
        ModuleItem::Statement(self.parse_exported_statement(annotations, start))
    }

    fn parse_export_declaration_body(
        &mut self,
        annotations: Vec<Annotation>,
        is_type_only: bool,
        start: u32,
    ) -> ExportDeclaration {
        let kind = if self.eat(TokenKind::Star) {
            let alias = if self.eat_keyword(Keyword::As) {
                Some(self.expect_identifier("after `as`"))
            } else {
                None
            };
            self.expect_keyword(Keyword::From, "`from`");
            let source = self.parse_string_literal_raw();
            ExportKind::All(alias, source)
        } else if self.at(TokenKind::LeftBrace) {
            self.bump();
            let specifiers: Vec<ExportSpecifier> = self.parse_delimited_list(
                TokenKind::RightBrace,
                "`}`",
                Parser::parse_import_specifier,
            );
            let source = if self.eat_keyword(Keyword::From) {
                Some(self.parse_string_literal_raw())
            } else {
                None
            };
            ExportKind::Named(specifiers, source)
        } else {
            self.error(
                self.current().span,
                "expected `{` or `*` in export declaration",
            );
            ExportKind::Named(Vec::new(), None)
        };
        let end = self.prev_end();
        self.expect_eos();
        ExportDeclaration {
            annotations,
            is_type_only,
            kind,
            span: Span::new(self.source, start, end),
        }
    }

    pub(super) fn parse_exported_statement(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        if self.at_keyword(Keyword::Type) {
            return self.parse_type_declaration_or_statement(annotations, true, start);
        }
        if self.at_keyword(Keyword::Declare) {
            self.error(
                self.current().span,
                "`declare` is only allowed before `global` in this grammar",
            );
            self.bump();
            return self.parse_exported_statement(annotations, start);
        }
        if self.at_class_start() {
            let declaration =
                self.parse_class_declaration(annotations, ExportModifier::Export, start);
            return self.wrap_declaration(Declaration::Class(declaration), start);
        }
        if self.at_named_function_start() {
            let declaration =
                self.parse_function_declaration(annotations, ExportModifier::Export, start);
            return self.wrap_declaration(Declaration::Function(declaration), start);
        }
        if self.at_keyword(Keyword::Interface) {
            let declaration = self.parse_interface_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Interface(declaration), start);
        }
        if self.at_keyword(Keyword::Enum) {
            let declaration = self.parse_enum_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Enum(declaration), start);
        }
        if self.at_keyword(Keyword::Namespace) {
            let declaration = self.parse_namespace_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Namespace(declaration), start);
        }
        if self.at_keyword(Keyword::Annotation) {
            let declaration = self.parse_annotation_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Annotation(declaration), start);
        }
        if self.at_macro_start() {
            let declaration = self.parse_macro_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Macro(declaration), start);
        }
        if self.at_keyword(Keyword::Let)
            || self.at_keyword(Keyword::Const)
            || self.at_keyword(Keyword::Using)
        {
            return self.parse_variable_statement(annotations, true, false, start);
        }
        if self.at_keyword(Keyword::Await)
            && self.peek_kind(1) == TokenKind::Keyword(Keyword::Using)
        {
            return self.parse_variable_statement(annotations, true, true, start);
        }
        self.error(self.current().span, "unexpected token after `export`");
        self.recover_to_statement();
        self.error_statement(annotations, start)
    }

    fn at_class_start(&self) -> bool {
        self.at_keyword(Keyword::Class)
            || (self.at_keyword(Keyword::Abstract)
                && self.peek_kind(1) == TokenKind::Keyword(Keyword::Class))
    }

    fn at_function_start(&self) -> bool {
        self.at_keyword(Keyword::Function)
            || (self.at_keyword(Keyword::Async)
                && self.peek_kind(1) == TokenKind::Keyword(Keyword::Function))
    }

    /// Whether a `function` / `async function` at the current position is
    /// followed by a name. Anonymous functions are only declarations after
    /// `export default`; everywhere else a generator without a name is a
    /// `GeneratorFunctionExpression`.
    fn at_named_function_start(&self) -> bool {
        if !self.at_function_start() {
            return false;
        }
        let mut offset = usize::from(self.at_keyword(Keyword::Async));
        offset += 1; // `function`
        if self.peek_kind(offset) == TokenKind::Star {
            offset += 1;
        }
        match self.peek_kind(offset) {
            TokenKind::Ident => true,
            TokenKind::Keyword(keyword) => !keyword.is_reserved(),
            _ => false,
        }
    }

    fn at_macro_start(&self) -> bool {
        self.at_keyword(Keyword::Macro)
            || (self.at_keyword(Keyword::Async)
                && self.peek_kind(1) == TokenKind::Keyword(Keyword::Macro))
    }

    pub(super) fn at_declaration_start(&self) -> bool {
        self.at_class_start()
            || self.at_named_function_start()
            || self.at_keyword(Keyword::Interface)
            || self.at_keyword(Keyword::Enum)
            || self.at_keyword(Keyword::Namespace)
            || self.at_keyword(Keyword::Annotation)
            || self.at_macro_start()
    }

    pub(super) fn parse_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Declaration {
        if self.at_class_start() {
            return Declaration::Class(self.parse_class_declaration(
                annotations,
                ExportModifier::None,
                start,
            ));
        }
        if self.at_named_function_start() {
            return Declaration::Function(self.parse_function_declaration(
                annotations,
                ExportModifier::None,
                start,
            ));
        }
        if self.at_keyword(Keyword::Interface) {
            return Declaration::Interface(self.parse_interface_declaration(
                annotations,
                false,
                start,
            ));
        }
        if self.at_keyword(Keyword::Enum) {
            return Declaration::Enum(self.parse_enum_declaration(annotations, false, start));
        }
        if self.at_keyword(Keyword::Namespace) {
            return Declaration::Namespace(self.parse_namespace_declaration(
                annotations,
                false,
                start,
            ));
        }
        if self.at_keyword(Keyword::Annotation) {
            return Declaration::Annotation(self.parse_annotation_declaration(
                annotations,
                false,
                start,
            ));
        }
        if self.at_macro_start() {
            return Declaration::Macro(self.parse_macro_declaration(annotations, false, start));
        }
        self.error(self.current().span, "expected a declaration");
        Declaration::DeclareGlobal(crate::ast::DeclareGlobalDeclaration {
            statements: Vec::new(),
            span: Span::new(self.source, start, self.prev_end().max(start)),
        })
    }

    // ------------------------------------------------------------------
    // Annotations, type parameters, and parameters
    // ------------------------------------------------------------------

    pub(super) fn parse_annotations(&mut self) -> Vec<Annotation> {
        let mut annotations = Vec::new();
        while self.at(TokenKind::At) {
            annotations.push(self.parse_annotation());
        }
        annotations
    }

    fn parse_annotation(&mut self) -> Annotation {
        let at = self.bump();
        let name = self.parse_qualified_name();
        let arguments = if self.at(TokenKind::LeftParen) {
            Some(self.parse_arguments())
        } else {
            None
        };
        let end = self.prev_end();
        Annotation {
            name,
            arguments,
            span: Span::new(self.source, at.span.start, end),
        }
    }

    pub(super) fn parse_type_parameters(&mut self) -> Vec<TypeParameter> {
        if !self.at(TokenKind::Less) {
            return Vec::new();
        }
        self.bump();
        if self.at_gt() {
            self.error(self.current().span, "type parameter list cannot be empty");
            self.consume_gt();
            return Vec::new();
        }
        let mut params = Vec::new();
        loop {
            if self.at_eof() {
                self.error(self.current().span, "expected `>` to close type parameters");
                break;
            }
            let name = self.expect_identifier("in type parameter list");
            let constraint = if self.eat_keyword(Keyword::Extends) {
                Some(self.parse_type())
            } else {
                None
            };
            let default = if self.eat(TokenKind::Assign) {
                Some(self.parse_type())
            } else {
                None
            };
            let end = self.prev_end();
            params.push(TypeParameter {
                name: name.clone(),
                constraint,
                default,
                span: Span::new(self.source, name.span.start, end),
            });
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
                break;
            }
            self.error(
                self.current().span,
                "expected `,` or `>` in type parameter list",
            );
            let before = self.pos;
            while !self.at_gt()
                && !self.at(TokenKind::Comma)
                && !self.at_eof()
                && !self.at(TokenKind::Semicolon)
                && !self.at(TokenKind::RightBrace)
            {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
            } else if self.pos == before {
                self.bump();
            }
            break;
        }
        params
    }

    pub(super) fn parse_parameter_list(&mut self) -> Vec<Parameter> {
        if !self.expect(TokenKind::LeftParen, "`(` to start parameter list") {
            return Vec::new();
        }
        self.parse_delimited_list(TokenKind::RightParen, "`)`", Parser::parse_parameter)
    }

    fn parse_parameter(&mut self) -> Parameter {
        let start = self.current().span.start;
        let annotations = self.parse_annotations();
        let access = self.parse_access_modifier();
        let is_readonly =
            self.at_modifier_keyword(Keyword::Readonly) && self.eat_keyword(Keyword::Readonly);
        let is_rest = self.eat(TokenKind::Ellipsis);
        let pattern = self.parse_binding_pattern();
        let is_optional = self.eat(TokenKind::Question);
        let ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        };
        let default = if self.eat(TokenKind::Assign) {
            Some(self.parse_assignment_expression())
        } else {
            None
        };
        let end = self.prev_end().max(start);
        let span = Span::new(self.source, start, end);
        if is_rest && (is_optional || default.is_some()) {
            self.error(
                span,
                "rest parameter cannot be optional or have a default value",
            );
        }
        Parameter {
            annotations,
            access,
            is_readonly,
            is_rest,
            pattern,
            is_optional,
            ty,
            default,
            span,
        }
    }

    fn parse_access_modifier(&mut self) -> Option<AccessModifier> {
        let access = if self.at_modifier_keyword(Keyword::Public) {
            Some(AccessModifier::Public)
        } else if self.at_modifier_keyword(Keyword::Protected) {
            Some(AccessModifier::Protected)
        } else if self.at_modifier_keyword(Keyword::Private) {
            Some(AccessModifier::Private)
        } else {
            None
        };
        if access.is_some() {
            self.bump();
        }
        access
    }

    /// Whether a contextual modifier keyword is used as a modifier rather than
    /// as a member name (`abstract: Int` or `readonly = true`).
    fn at_modifier_keyword(&self, keyword: Keyword) -> bool {
        self.at_keyword(keyword)
            && !matches!(
                self.peek_kind(1),
                TokenKind::Colon
                    | TokenKind::Question
                    | TokenKind::Assign
                    | TokenKind::LeftParen
                    | TokenKind::Less
                    | TokenKind::Semicolon
                    | TokenKind::RightBrace
                    | TokenKind::Comma
                    | TokenKind::RightParen
                    | TokenKind::RightBracket
            )
    }

    // ------------------------------------------------------------------
    // Declarations (4.3)
    // ------------------------------------------------------------------

    fn parse_class_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        export: ExportModifier,
        start: u32,
    ) -> ClassDeclaration {
        let is_abstract = self.eat_keyword(Keyword::Abstract);
        self.expect_keyword(Keyword::Class, "`class`");
        let name = self.parse_identifier();
        if name.is_none() && export != ExportModifier::ExportDefault {
            self.error(self.current().span, "class declaration requires a name");
        }
        let type_params = self.parse_type_parameters();
        let extends = if self.eat_keyword(Keyword::Extends) {
            Some(self.parse_type_reference())
        } else {
            None
        };
        let implements = if self.eat_keyword(Keyword::Implements) {
            self.parse_type_list_until_brace()
        } else {
            Vec::new()
        };
        let mut members = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start class body") {
            members = self.parse_class_members();
        }
        let end = self.prev_end();
        ClassDeclaration {
            annotations,
            export,
            is_abstract,
            name,
            type_params,
            extends,
            implements,
            members,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_interface_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> InterfaceDeclaration {
        self.bump();
        let name = self.expect_identifier("after `interface`");
        let type_params = self.parse_type_parameters();
        let extends = if self.eat_keyword(Keyword::Extends) {
            self.parse_type_list_until_brace()
        } else {
            Vec::new()
        };
        let mut members = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start interface body") {
            members = self.parse_interface_members();
        }
        let end = self.prev_end();
        InterfaceDeclaration {
            annotations,
            is_export,
            name,
            type_params,
            extends,
            members,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_type_list_until_brace(&mut self) -> Vec<crate::ast::TypeNode> {
        let mut types = vec![self.parse_type()];
        while self.at(TokenKind::Comma) {
            let comma = self.bump();
            if self.at(TokenKind::LeftBrace) {
                self.report_trailing_comma(comma.span);
                break;
            }
            types.push(self.parse_type());
        }
        types
    }

    fn parse_enum_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> EnumDeclaration {
        self.bump();
        let name = self.expect_identifier("after `enum`");
        let type_params = self.parse_type_parameters();
        let mut body = EnumBody::Constant(Vec::new());
        if self.expect(TokenKind::LeftBrace, "`{` to start enum body") {
            body = self.parse_enum_body();
        }
        let end = self.prev_end();
        EnumDeclaration {
            annotations,
            is_export,
            name,
            type_params,
            body,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_enum_body(&mut self) -> EnumBody {
        let mut mode: Option<bool> = None;
        let mut constant = Vec::new();
        let mut tagged = Vec::new();
        loop {
            if self.at(TokenKind::RightBrace) {
                self.bump();
                break;
            }
            if self.at_eof() {
                self.error(self.current().span, "expected `}` to close enum body");
                break;
            }
            let before = (self.pos, self.pending_gt);
            let name = self.expect_identifier("in enum body");
            let member_is_tagged = self.at(TokenKind::LeftParen);
            if mode.is_none() {
                mode = Some(member_is_tagged);
            }
            if mode == Some(member_is_tagged) {
                if member_is_tagged {
                    let params = self.parse_parameter_list();
                    let end = self.prev_end();
                    let member_span = Span::new(self.source, name.span.start, end);
                    tagged.push(TaggedEnumMember {
                        span: member_span,
                        name,
                        params,
                    });
                } else {
                    let value = self.parse_enum_constant_value();
                    let end = self.prev_end();
                    let member_span = Span::new(self.source, name.span.start, end);
                    constant.push(ConstantEnumMember {
                        name,
                        value,
                        span: member_span,
                    });
                }
            } else {
                self.error(
                    name.span,
                    "cannot mix constant and tagged enum members in one enum",
                );
                if member_is_tagged {
                    self.parse_parameter_list();
                } else {
                    self.parse_enum_constant_value();
                }
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBrace) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                if self.at_eof() {
                    self.error(self.current().span, "expected `}` to close enum body");
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBrace) {
                self.bump();
                break;
            }
            self.error(self.current().span, "expected `,` or `}` in enum body");
            if (self.pos, self.pending_gt) == before {
                self.bump();
            }
            while !self.at(TokenKind::Comma)
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
                && !self.at(TokenKind::Semicolon)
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
        if mode == Some(true) {
            EnumBody::Tagged(tagged)
        } else {
            EnumBody::Constant(constant)
        }
    }

    fn parse_enum_constant_value(&mut self) -> Option<EnumConstantValue> {
        if !self.eat(TokenKind::Assign) {
            return None;
        }
        if self.at(TokenKind::Minus) {
            self.bump();
            if self.at(TokenKind::IntLiteral) {
                let token = self.bump();
                return Some(EnumConstantValue::Int {
                    negative: true,
                    raw: self.token_text(&token).to_string(),
                });
            }
            self.error(self.current().span, "expected integer literal after `-`");
            return None;
        }
        if self.at(TokenKind::IntLiteral) {
            let token = self.bump();
            return Some(EnumConstantValue::Int {
                negative: false,
                raw: self.token_text(&token).to_string(),
            });
        }
        if self.at(TokenKind::StringLiteral) {
            let token = self.bump();
            return Some(EnumConstantValue::String(
                self.token_text(&token).to_string(),
            ));
        }
        self.error(
            self.current().span,
            "expected an integer or string enum constant value",
        );
        None
    }

    pub(super) fn parse_type_declaration_or_statement(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> Statement {
        self.bump();
        let name = self.expect_identifier("after `type`");
        let type_params = self.parse_type_parameters();
        if self.at(TokenKind::Assign) {
            self.bump();
            let ty = self.parse_type();
            let end = ty.span.end;
            self.expect_eos();
            let id = self.alloc_id();
            return Statement {
                id,
                annotations,
                kind: StmtKind::TypeAlias(crate::ast::TypeAliasStmt {
                    is_export,
                    name,
                    type_params,
                    ty,
                    span: Span::new(self.source, start, end),
                }),
                span: Span::new(self.source, start, end),
            };
        }
        let ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        };
        let block = self.parse_type_block();
        let end = block.span.end;
        let declaration = Declaration::TypeBlock(TypeDeclaration {
            annotations,
            is_export,
            name,
            type_params,
            ty,
            block,
            span: Span::new(self.source, start, end),
        });
        self.wrap_declaration(declaration, start)
    }

    fn parse_function_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        export: ExportModifier,
        start: u32,
    ) -> FunctionDeclaration {
        let is_async = self.at_keyword(Keyword::Async)
            && self.peek_kind(1) == TokenKind::Keyword(Keyword::Function);
        if is_async {
            self.bump();
        }
        self.expect_keyword(Keyword::Function, "`function`");
        let is_generator = self.eat(TokenKind::Star);
        let name = self.parse_identifier();
        if name.is_none() && export != ExportModifier::ExportDefault {
            self.error(self.current().span, "function declaration requires a name");
        }
        let type_params = self.parse_type_parameters();
        let params = self.parse_parameter_list();
        let return_type = self.parse_optional_return_type();
        let body = self.parse_optional_block_or_eos();
        let end = self.prev_end();
        FunctionDeclaration {
            annotations,
            export,
            is_async,
            is_generator,
            name,
            type_params,
            params,
            return_type,
            body,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_namespace_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> NamespaceDeclaration {
        self.bump();
        let name = self.parse_qualified_name();
        let mut items = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start namespace body") {
            while !self.at(TokenKind::RightBrace) && !self.at_eof() {
                let before = (self.pos, self.pending_gt);
                items.push(self.parse_namespace_item());
                if (self.pos, self.pending_gt) == before
                    && !self.at(TokenKind::RightBrace)
                    && !self.at_eof()
                {
                    self.recover_to_statement();
                    if (self.pos, self.pending_gt) == before {
                        self.bump();
                    }
                }
            }
            self.expect(TokenKind::RightBrace, "`}` to close namespace body");
        }
        let end = self.prev_end();
        NamespaceDeclaration {
            annotations,
            is_export,
            name,
            items,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_namespace_item(&mut self) -> NamespaceItem {
        let annotations = self.parse_annotations();
        if self.at_keyword(Keyword::Import) && self.peek_kind(1) != TokenKind::LeftParen {
            return NamespaceItem::Import(self.parse_import_declaration(annotations));
        }
        if self.at_keyword(Keyword::Export) {
            return match self.parse_export_item(annotations) {
                ModuleItem::Export(declaration) => NamespaceItem::Export(declaration),
                ModuleItem::Import(declaration) => NamespaceItem::Import(declaration),
                ModuleItem::Statement(statement) => NamespaceItem::Statement(statement),
                ModuleItem::ExportDefault(declaration) => {
                    let span = declaration.span;
                    self.error(span, "`export default` is not allowed inside a namespace");
                    let id = self.alloc_id();
                    NamespaceItem::Statement(Statement {
                        id,
                        annotations: declaration.annotations,
                        kind: StmtKind::Expr {
                            expr: declaration.expr,
                            has_semicolon: false,
                        },
                        span,
                    })
                }
            };
        }
        NamespaceItem::Statement(self.parse_statement_with_annotations(annotations))
    }

    fn parse_annotation_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> AnnotationDeclaration {
        self.bump();
        let name = self.expect_identifier("after `annotation`");
        let mut constructor_params = None;
        if self.expect(TokenKind::LeftBrace, "`{` to start annotation body") {
            while !self.at(TokenKind::RightBrace) && !self.at_eof() {
                if self.at_keyword(Keyword::Constructor) {
                    let constructor_token = self.bump();
                    if constructor_params.is_some() {
                        self.error(
                            constructor_token.span,
                            "annotation declaration may contain at most one constructor",
                        );
                    }
                    let params = self.parse_parameter_list();
                    if self.at(TokenKind::LeftBrace) {
                        let open = self.bump();
                        if !self.at(TokenKind::RightBrace) {
                            self.error(open.span, "annotation constructor body must be empty");
                            self.skip_after_open_brace();
                        } else {
                            self.bump();
                        }
                    } else {
                        self.expect_eos();
                    }
                    if constructor_params.is_none() {
                        constructor_params = Some(params);
                    }
                } else {
                    self.error(
                        self.current().span,
                        "only a single empty constructor is allowed in an annotation declaration",
                    );
                    if self.at(TokenKind::LeftBrace) {
                        self.skip_balanced_braces();
                    } else {
                        self.bump();
                    }
                }
            }
            self.expect(TokenKind::RightBrace, "`}` to close annotation body");
        }
        let end = self.prev_end();
        AnnotationDeclaration {
            annotations,
            is_export,
            name,
            constructor_params,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_macro_declaration(
        &mut self,
        annotations: Vec<Annotation>,
        is_export: bool,
        start: u32,
    ) -> MacroDeclaration {
        let is_async = self.at_keyword(Keyword::Async)
            && self.peek_kind(1) == TokenKind::Keyword(Keyword::Macro);
        if is_async {
            self.bump();
        }
        self.expect_keyword(Keyword::Macro, "`macro`");
        let name = self.expect_identifier("after `macro`");
        let type_params = self.parse_type_parameters();
        let params = self.parse_parameter_list();
        let return_type = self.parse_optional_return_type();
        let body = self.parse_optional_block_or_eos();
        let end = self.prev_end();
        MacroDeclaration {
            annotations,
            is_export,
            is_async,
            name,
            type_params,
            params,
            return_type,
            body,
            span: Span::new(self.source, start, end),
        }
    }

    pub(super) fn parse_declare_global_declaration(&mut self, start: u32) -> Declaration {
        self.bump();
        self.expect_keyword(Keyword::Global, "`global`");
        let mut statements = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start declare global body") {
            while !self.at(TokenKind::RightBrace) && !self.at_eof() {
                let before = (self.pos, self.pending_gt);
                statements.push(self.parse_statement());
                if (self.pos, self.pending_gt) == before
                    && !self.at(TokenKind::RightBrace)
                    && !self.at_eof()
                {
                    self.recover_to_statement();
                    if (self.pos, self.pending_gt) == before {
                        self.bump();
                    }
                }
            }
            self.expect(TokenKind::RightBrace, "`}` to close declare global body");
        }
        let end = self.prev_end();
        Declaration::DeclareGlobal(crate::ast::DeclareGlobalDeclaration {
            statements,
            span: Span::new(self.source, start, end),
        })
    }

    fn parse_optional_return_type(&mut self) -> Option<crate::ast::TypeNode> {
        if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        }
    }

    pub(super) fn parse_optional_block_or_eos(&mut self) -> Option<crate::ast::BlockStmt> {
        if self.at(TokenKind::LeftBrace) {
            Some(self.parse_block_statement())
        } else {
            self.expect_eos();
            None
        }
    }

    pub(super) fn wrap_declaration(&mut self, declaration: Declaration, start: u32) -> Statement {
        let end = self.prev_end();
        let id = self.alloc_id();
        Statement {
            id,
            annotations: Vec::new(),
            kind: StmtKind::Decl(Box::new(declaration)),
            span: Span::new(self.source, start, end),
        }
    }

    pub(super) fn error_statement(
        &mut self,
        annotations: Vec<Annotation>,
        start: u32,
    ) -> Statement {
        let end = self.prev_end().max(start);
        let id = self.alloc_id();
        Statement {
            id,
            annotations,
            kind: StmtKind::Expr {
                expr: self.placeholder_expr(Span::new(self.source, start, end)),
                has_semicolon: false,
            },
            span: Span::new(self.source, start, end),
        }
    }

    // ------------------------------------------------------------------
    // Class and interface members (4.4)
    // ------------------------------------------------------------------

    fn parse_class_members(&mut self) -> Vec<ClassMember> {
        let mut members = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            members.push(self.parse_class_member());
            if (self.pos, self.pending_gt) == before
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
            {
                self.recover_to_statement();
                if (self.pos, self.pending_gt) == before {
                    self.bump();
                }
            }
        }
        self.expect(TokenKind::RightBrace, "`}` to close class body");
        members
    }

    fn parse_class_member(&mut self) -> ClassMember {
        let annotations = self.parse_annotations();
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        if self.at_keyword(Keyword::Static) && self.peek_kind(1) == TokenKind::LeftBrace {
            self.bump();
            let body = self.parse_block_statement();
            let span = Span::new(self.source, start, body.span.end);
            if !annotations.is_empty() {
                self.error(span, "static blocks cannot carry annotations");
            }
            return ClassMember::StaticBlock { body, span };
        }
        let access = self.parse_access_modifier();
        let is_static =
            self.at_modifier_keyword(Keyword::Static) && self.eat_keyword(Keyword::Static);
        let is_abstract =
            self.at_modifier_keyword(Keyword::Abstract) && self.eat_keyword(Keyword::Abstract);
        let is_readonly =
            self.at_modifier_keyword(Keyword::Readonly) && self.eat_keyword(Keyword::Readonly);
        if self.at_keyword(Keyword::Constructor) && self.peek_kind(1) == TokenKind::LeftParen {
            self.bump();
            if is_static || is_abstract || is_readonly {
                self.error(
                    Span::new(self.source, start, self.prev_end()),
                    "class constructors cannot be static, abstract, or readonly",
                );
            }
            let params = self.parse_parameter_list();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Constructor {
                annotations,
                access,
                params,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Get)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_readonly {
                self.error_with_code(
                    "E1101",
                    Span::new(self.source, start, self.prev_end()),
                    "class accessors cannot be readonly",
                );
            }
            let name = self.expect_member_name("after `get`");
            self.expect(TokenKind::LeftParen, "`(`");
            self.expect(TokenKind::RightParen, "`)`");
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Getter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                return_type,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Set)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_readonly {
                self.error_with_code(
                    "E1101",
                    Span::new(self.source, start, self.prev_end()),
                    "class accessors cannot be readonly",
                );
            }
            let name = self.expect_member_name("after `set`");
            self.expect(TokenKind::LeftParen, "`(`");
            let param = self.parse_parameter();
            self.expect(TokenKind::RightParen, "`)`");
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            return ClassMember::Setter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                param: Box::new(param),
                body,
                span: Span::new(self.source, start, end),
            };
        }
        let is_async = self.at_modifier_keyword(Keyword::Async) && self.eat_keyword(Keyword::Async);
        let is_generator = self.eat(TokenKind::Star);
        let name = self.expect_member_name("for class member");
        let is_optional = self.eat(TokenKind::Question);
        if self.at(TokenKind::Less) || self.at(TokenKind::LeftParen) {
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            let end = self.prev_end();
            if is_readonly {
                self.error(
                    Span::new(self.source, start, end),
                    "class methods cannot be readonly",
                );
            }
            return ClassMember::Method {
                annotations,
                access,
                is_static,
                is_abstract,
                is_async,
                is_generator,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if is_async || is_generator {
            self.error(
                Span::new(self.source, start, self.prev_end()),
                "class fields cannot be async or generators",
            );
        }
        let ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        };
        let default = if self.eat(TokenKind::Assign) {
            Some(self.parse_assignment_expression())
        } else {
            None
        };
        let end = self.prev_end();
        self.expect_eos();
        ClassMember::Field {
            annotations,
            access,
            is_static,
            is_abstract,
            is_readonly,
            name,
            is_optional,
            ty,
            default,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_interface_members(&mut self) -> Vec<InterfaceMember> {
        let mut members = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            members.push(self.parse_interface_member());
            if (self.pos, self.pending_gt) == before
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
            {
                self.recover_to_statement();
                if (self.pos, self.pending_gt) == before {
                    self.bump();
                }
            }
        }
        self.expect(TokenKind::RightBrace, "`}` to close interface body");
        members
    }

    fn parse_interface_member(&mut self) -> InterfaceMember {
        let annotations = self.parse_annotations();
        let start = annotations
            .first()
            .map_or(self.current().span.start, |annotation| {
                annotation.span.start
            });
        let is_default =
            self.at_modifier_keyword(Keyword::Default) && self.eat_keyword(Keyword::Default);
        if self.at_keyword(Keyword::New)
            && matches!(self.peek_kind(1), TokenKind::Less | TokenKind::LeftParen)
        {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            self.bump();
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = self.parse_optional_return_type();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at(TokenKind::LeftParen) || self.at(TokenKind::Less) {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = self.parse_optional_return_type();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Get)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let name = self.expect_member_name("after `get`");
            self.expect(TokenKind::LeftParen, "`(`");
            self.expect(TokenKind::RightParen, "`)`");
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            // Outside declaration files, an interface member is a default
            // implementation exactly when it carries a body.
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Getter {
                annotations,
                is_default,
                name,
                return_type,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_keyword(Keyword::Set)
            && self.peek_member_name()
            && self.peek_kind(2) == TokenKind::LeftParen
        {
            self.bump();
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let name = self.expect_member_name("after `set`");
            self.expect(TokenKind::LeftParen, "`(`");
            let param = self.parse_parameter();
            self.expect(TokenKind::RightParen, "`)`");
            let body = self.parse_optional_block_or_eos();
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Setter {
                annotations,
                is_default,
                name,
                param: Box::new(param),
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if self.at_modifier_keyword(Keyword::Readonly) {
            if is_default {
                self.error(
                    Span::new(self.source, start, self.current().span.end),
                    "`default` is only allowed on interface methods and accessors",
                );
            }
            self.bump();
            let name = self.expect_member_name("after `readonly`");
            let is_optional = self.eat(TokenKind::Question);
            self.expect(TokenKind::Colon, "`:` before interface field type");
            let ty = self.parse_type();
            let end = self.prev_end();
            self.expect_eos();
            return InterfaceMember::Field {
                annotations,
                is_readonly: true,
                name,
                is_optional,
                ty,
                span: Span::new(self.source, start, end),
            };
        }
        let name = self.expect_member_name("for interface member");
        let is_optional = self.eat(TokenKind::Question);
        if self.at(TokenKind::Less) || self.at(TokenKind::LeftParen) {
            if is_default && !self.in_declaration_file {
                self.error_with_code(
                    "E1102",
                    Span::new(self.source, start, self.prev_end()),
                    "`default` on interface members is only allowed in declaration (`.d.tsp`) files",
                );
            }
            let type_params = self.parse_type_parameters();
            let params = self.parse_parameter_list();
            let return_type = self.parse_optional_return_type();
            let body = self.parse_optional_block_or_eos();
            let is_default = if self.in_declaration_file {
                is_default
            } else {
                body.is_some()
            };
            let end = self.prev_end();
            return InterfaceMember::Method {
                annotations,
                is_default,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                body,
                span: Span::new(self.source, start, end),
            };
        }
        if is_default {
            self.error(
                Span::new(self.source, start, self.prev_end()),
                "`default` is only allowed on interface methods and accessors",
            );
        }
        self.expect(TokenKind::Colon, "`:` before interface field type");
        let ty = self.parse_type();
        let end = self.prev_end();
        self.expect_eos();
        InterfaceMember::Field {
            annotations,
            is_readonly: false,
            name,
            is_optional,
            ty,
            span: Span::new(self.source, start, end),
        }
    }
}
