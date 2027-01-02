//! Token classification for semantic highlighting.
//!
//! Active code uses the same declaration identities as hover and navigation.
//! Lexical fallbacks retain highlighting for incomplete or inactive code.

mod declarations;
mod member;
mod tables;
mod types;

use std::collections::HashMap;

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::VariableKind;
use tsp_syntax::TokenKind;

use crate::handlers::ast_index::{span_contains, DeclEntry, DeclKind, ModuleIndex};
use crate::handlers::semantic_position::{Entity, EntityKind, SemanticPosition};
use crate::handlers::{macro_symbols, members};
use declarations::declaration_class;
use types::{class_member_type, interface_member_type, kind_token_type};

const NAMESPACE: u32 = 0;
const TYPE: u32 = 1;
const CLASS: u32 = 2;
const ENUM: u32 = 3;
const INTERFACE: u32 = 4;
const TYPE_PARAMETER: u32 = 5;
const PARAMETER: u32 = 6;
const VARIABLE: u32 = 7;
const PROPERTY: u32 = 8;
const ENUM_MEMBER: u32 = 9;
const FUNCTION: u32 = 10;
const METHOD: u32 = 11;
const MACRO: u32 = 12;
const DECORATOR: u32 = 13;

const DECLARATION: u32 = 1;
const READONLY: u32 = 2;
const STATIC: u32 = 4;
const ASYNC: u32 = 8;
const DEFAULT_LIBRARY: u32 = 16;

/// One lexed token reduced to the two fields classification needs.
#[derive(Clone, Copy)]
pub(super) struct LexToken {
    pub(super) kind: TokenKind,
    pub(super) span: Span,
}

/// Token type plus modifier bitmask emitted to the LSP client.
#[derive(Clone, Copy)]
pub(super) struct TokenClass {
    pub(super) token_type: u32,
    pub(super) modifiers: u32,
}

impl TokenClass {
    fn plain(token_type: u32) -> Self {
        Self {
            token_type,
            modifiers: 0,
        }
    }

    fn with(token_type: u32, modifiers: u32) -> Self {
        Self {
            token_type,
            modifiers,
        }
    }
}

/// Classification context for one module's token stream.
pub(super) struct Classifier<'a, 'c> {
    pub(super) model: &'a SemanticModel,
    semantic: &'c SemanticPosition<'a>,
    pub(super) index: &'c ModuleIndex<'a>,
    pub(super) module_id: ModuleId,
    pub(super) source_id: SourceId,
    pub(super) is_stdlib_doc: bool,
    pub(super) text: &'a str,
    pub(super) tokens: &'c [LexToken],
    pub(super) stdlib_type_by_name: HashMap<&'a str, SymbolId>,
    pub(super) stdlib_receiver_by_name: HashMap<&'a str, SymbolId>,
    pub(super) annotation_by_name: HashMap<&'a str, SymbolId>,
}

impl<'a, 'c> Classifier<'a, 'c> {
    pub(super) fn new(
        semantic: &'c SemanticPosition<'a>,
        is_stdlib_doc: bool,
        tokens: &'c [LexToken],
    ) -> Self {
        let model = semantic.raw_model();
        let module_id = semantic.raw_module.id;
        let mut stdlib_type_by_name = HashMap::new();
        let mut stdlib_receiver_by_name = HashMap::new();
        for symbol in model.symbols().iter_symbols() {
            if !model.modules().module(symbol.module).is_stdlib {
                continue;
            }
            match symbol.kind {
                SymbolKind::Class
                | SymbolKind::Interface
                | SymbolKind::Enum
                | SymbolKind::TypeAlias
                | SymbolKind::TypeBlock => {
                    stdlib_type_by_name.insert(symbol.name.as_str(), symbol.id);
                }
                _ => {}
            }
            if matches!(
                symbol.kind,
                SymbolKind::Class
                    | SymbolKind::Interface
                    | SymbolKind::Enum
                    | SymbolKind::Namespace
            ) {
                stdlib_receiver_by_name.insert(symbol.name.as_str(), symbol.id);
            }
        }
        let annotation_by_name = tables::build_annotation_table(model, module_id);
        Self {
            model,
            semantic,
            index: &semantic.raw_index,
            module_id,
            source_id: semantic.raw_module.source_id,
            is_stdlib_doc,
            text: &semantic.document.text,
            tokens,
            stdlib_type_by_name,
            stdlib_receiver_by_name,
            annotation_by_name,
        }
    }
}

impl Classifier<'_, '_> {
    pub(super) fn classify(&self, position: usize) -> Option<TokenClass> {
        let token = self.tokens.get(position)?;
        match token.kind {
            TokenKind::At => Some(self.classify_at(position)),
            TokenKind::Ident => self.classify_ident(position),
            TokenKind::Keyword(_) => self.classify_keyword(position),
            _ => None,
        }
    }

    fn classify_at(&self, position: usize) -> TokenClass {
        let Some(next) = self.tokens.get(position + 1) else {
            return TokenClass::plain(DECORATOR);
        };
        if next.kind != TokenKind::Ident {
            return TokenClass::plain(DECORATOR);
        }
        let token_type = match self.annotation_kind(next) {
            Some(SymbolKind::Macro) => MACRO,
            _ => DECORATOR,
        };
        TokenClass::plain(token_type)
    }

    fn classify_ident(&self, position: usize) -> Option<TokenClass> {
        let token = &self.tokens[position];
        if self.token_text(token) == "effect" {
            if let Some(next) = self.tokens.get(position + 1) {
                if self.index.decl_at(next.span.start).is_some_and(|entry| {
                    matches!(entry.kind, DeclKind::Effect(_)) && entry.name_span == next.span
                }) {
                    // `effect` is a contextual declaration keyword. Leaving it
                    // unclassified lets the TextMate storage-type scope show
                    // through instead of overlaying a variable token.
                    return None;
                }
            }
        }
        if self.token_text(token) == "with"
            && !self.is_member(position)
            && self.semantic.resolve(token.span.start).is_none()
        {
            // `with` in `<T with E>` / `: R with E` is a contextual keyword
            // with no authored entity. Leaving it unclassified lets TextMate
            // highlight it as a keyword, while `obj.with` still reaches the
            // member path below.
            return None;
        }
        if position
            .checked_sub(1)
            .and_then(|previous| self.tokens.get(previous))
            .is_some_and(|previous| previous.kind == TokenKind::At)
        {
            return Some(TokenClass::plain(match self.annotation_kind(token) {
                Some(SymbolKind::Macro) => MACRO,
                _ => DECORATOR,
            }));
        }
        if let Some(class) = self
            .semantic
            .resolve(token.span.start)
            .filter(|entity| self.semantic.has_authored_token(entity, token.span))
            .and_then(|entity| self.entity_class(&entity))
        {
            return Some(class);
        }
        if self.is_member(position) {
            return Some(self.classify_unresolved_member(position));
        }
        if let Some(symbol) = members::symbol_at_checked(
            self.model,
            self.index,
            self.source_id,
            self.text,
            token.span.start,
        ) {
            return Some(self.symbol_class(symbol));
        }
        if let Some(class) = self.inactive_declaration_class(position) {
            return Some(class);
        }
        if let Some(&symbol) = self.stdlib_type_by_name.get(self.token_text(token)) {
            return Some(self.symbol_class(symbol));
        }
        Some(TokenClass::plain(VARIABLE))
    }

    fn classify_keyword(&self, position: usize) -> Option<TokenClass> {
        let token = &self.tokens[position];
        let is_member = self.is_member(position);
        let is_member_declaration = self.index.decl_at(token.span.start).is_some_and(|entry| {
            matches!(
                entry.kind,
                DeclKind::ClassMember { .. }
                    | DeclKind::InterfaceMember { .. }
                    | DeclKind::EnumMember { .. }
                    | DeclKind::EffectOperation { .. }
            )
        });

        // A contextual keyword used as a declaration name still resolves to
        // its authored member entity (for example `match` in a class body).
        // Resolve that identity before requiring an expression member site;
        // control-flow and declaration keywords have no authored entity here.
        if !is_member_declaration && !is_member {
            return None;
        }
        if let Some(class) = self
            .semantic
            .resolve(token.span.start)
            .filter(|entity| self.semantic.has_authored_token(entity, token.span))
            .and_then(|entity| self.entity_class(&entity))
        {
            return Some(class);
        }

        // For member expressions, use the same lexical fallback path as an
        // identifier. This covers unresolved keyword-named properties such as
        // `receiver.match` and `receiver?.match`.
        if !is_member {
            return None;
        }
        Some(self.classify_unresolved_member(position))
    }

    fn annotation_kind(&self, token: &LexToken) -> Option<SymbolKind> {
        if let Some(symbol) = self.model.symbol_at(self.source_id, token.span.start) {
            let kind = self.model.symbols().symbol(symbol).kind;
            if macro_symbols::is_annotation_kind(kind) {
                return Some(kind);
            }
        }
        let name = self.token_text(token);
        self.annotation_by_name
            .get(name)
            .map(|symbol| self.model.symbols().symbol(*symbol).kind)
    }

    fn is_member(&self, position: usize) -> bool {
        let token = &self.tokens[position];
        let after_dot = position
            .checked_sub(1)
            .and_then(|previous| self.tokens.get(previous))
            .is_some_and(|previous| {
                matches!(previous.kind, TokenKind::Dot | TokenKind::QuestionDot)
            });
        after_dot || self.index.member_at(token.span.start).is_some()
    }

    fn is_stdlib_module(&self, module_id: ModuleId) -> bool {
        let module = self.model.modules().module(module_id);
        module.is_stdlib || (module_id == self.module_id && self.is_stdlib_doc)
    }

    fn entity_class(&self, entity: &Entity<'_>) -> Option<TokenClass> {
        let model = entity.model;
        let module = model.modules().module(
            model
                .analysis()
                .module_for_source(entity.target.source_id)?,
        );
        let index = self
            .semantic
            .document
            .cache
            .get(module.source_id, &module.ast);
        let entry = index.decl_by_span(entity.target.name_span)?;
        let is_stdlib =
            module.is_stdlib || (self.is_stdlib_doc && module.path == self.semantic.document.path);
        declaration_class(
            entry,
            is_stdlib,
            matches!(entity.kind, EntityKind::Declaration),
        )
    }

    fn symbol_class(&self, symbol: SymbolId) -> TokenClass {
        let info = self.model.symbols().symbol(symbol);
        let mut modifiers = if self.is_stdlib_module(info.module) {
            DEFAULT_LIBRARY
        } else {
            0
        };
        if let Some(entry) = self.index.decl_by_span(info.decl_span) {
            match &entry.kind {
                DeclKind::Function(function) if function.is_async => modifiers |= ASYNC,
                DeclKind::Macro(declaration) if declaration.is_async => modifiers |= ASYNC,
                _ => {}
            }
        }
        TokenClass::with(kind_token_type(info.kind, &mut modifiers), modifiers)
    }

    fn token_text(&self, token: &LexToken) -> &str {
        let start = (token.span.start as usize).min(self.text.len());
        let end = (token.span.end as usize).min(self.text.len());
        self.text.get(start..end).unwrap_or("")
    }
}
