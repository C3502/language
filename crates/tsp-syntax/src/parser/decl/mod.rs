//! Module items and declarations (grammar.ebnf 4.2–4.4).
//!
//! This module owns module-item dispatch, export dispatch, declaration
//! dispatch, and the shared declaration wrappers. The submodules parse import
//! and export clauses, signatures, class/interface members, and the remaining
//! declaration forms (enums, functions, namespaces, annotations, macros,
//! `declare global`, and type declarations).

mod class;
mod declarations;
mod effect;
mod imports;
mod interface;
mod signatures;

use tsp_diagnostics::Span;

use crate::ast::{
    Annotation, Declaration, ExportDefaultDeclaration, ExportModifier, ModuleItem, Statement,
    StmtKind,
};
use crate::parser::Parser;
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
        if self.at_effect_start() {
            let declaration = self.parse_effect_declaration(annotations, true, start);
            return self.wrap_declaration(Declaration::Effect(declaration), start);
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
            || self.at_effect_start()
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
        if self.at_effect_start() {
            return Declaration::Effect(self.parse_effect_declaration(annotations, false, start));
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

    pub(super) fn parse_optional_return_type(&mut self) -> Option<crate::ast::TypeNode> {
        if self.eat(TokenKind::Colon) {
            Some(self.parse_type())
        } else {
            None
        }
    }

    /// Parses `: ReturnType` followed by an optional same-line escaping effect
    /// row (`with TypeNode (, TypeNode)*`).
    pub(super) fn parse_optional_return_type_and_effects(
        &mut self,
    ) -> (Option<crate::ast::TypeNode>, Vec<crate::ast::TypeNode>) {
        let Some(return_type) = self.parse_optional_return_type() else {
            return (None, Vec::new());
        };
        let mut with_effects = Vec::new();
        if self.at_contextual_with() && self.has_no_line_terminator() {
            self.bump();
            with_effects.push(self.parse_type());
            while self.at(TokenKind::Comma) {
                if self.peek_token(1).preceded_by_newline
                    || !crate::parser::ty::starts_type(self.peek_kind(1))
                {
                    break;
                }
                self.bump();
                with_effects.push(self.parse_type());
            }
        }
        (Some(return_type), with_effects)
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
}
