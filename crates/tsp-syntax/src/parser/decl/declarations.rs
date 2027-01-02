//! The remaining declaration forms: enums, functions, namespaces, annotations,
//! macros, `declare global`, and type declarations (grammar.ebnf 4.3).

use tsp_diagnostics::Span;

use crate::ast::{
    Annotation, AnnotationDeclaration, ConstantEnumMember, Declaration, EnumBody,
    EnumConstantValue, EnumDeclaration, ExportModifier, FunctionDeclaration, MacroDeclaration,
    ModuleItem, NamespaceDeclaration, NamespaceItem, Statement, StmtKind, TaggedEnumMember,
    TypeDeclaration,
};
use crate::parser::Parser;
use crate::token::{Keyword, TokenKind};

impl Parser<'_> {
    pub(super) fn parse_enum_declaration(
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

    pub(in crate::parser) fn parse_type_declaration_or_statement(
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

    pub(super) fn parse_function_declaration(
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
        let (return_type, with_effects) = self.parse_optional_return_type_and_effects();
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
            with_effects,
            body,
            span: Span::new(self.source, start, end),
        }
    }

    pub(super) fn parse_namespace_declaration(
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

    pub(super) fn parse_annotation_declaration(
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

    pub(super) fn parse_macro_declaration(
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

    pub(in crate::parser) fn parse_declare_global_declaration(
        &mut self,
        start: u32,
    ) -> Declaration {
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
}
