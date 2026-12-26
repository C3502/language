//! Token classification for semantic highlighting.
//!
//! Identifiers are resolved in priority order: annotation/macro calls,
//! member accesses, explicit declarations, semantic symbol references,
//! macro-expanded symbols, and finally an unclassified-variable fallback.
//! Member-access resolution lives in [`member`] and shared syntax helpers in
//! [`types`].

mod member;
mod types;

use std::collections::HashMap;

use tsp_diagnostics::{SourceId, Span};
use tsp_ir::ExpandedModel;
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::VariableKind;
use tsp_syntax::TokenKind;

use crate::handlers::ast_index::{
    span_contains, DeclEntry, DeclKind, ModuleIndex, ModuleIndexCache,
};
use crate::handlers::macro_symbols;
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
    pub(super) expanded: Option<&'a ExpandedModel>,
    pub(super) cache: &'c ModuleIndexCache,
    pub(super) index: &'c ModuleIndex<'a>,
    pub(super) module_id: ModuleId,
    pub(super) source_id: SourceId,
    pub(super) is_stdlib_doc: bool,
    pub(super) text: &'a str,
    pub(super) tokens: &'a [LexToken],
    pub(super) stdlib_type_by_name: HashMap<&'a str, SymbolId>,
    pub(super) stdlib_receiver_by_name: HashMap<&'a str, SymbolId>,
    pub(super) expanded_by_name: HashMap<&'a str, SymbolId>,
    pub(super) annotation_by_name: HashMap<&'a str, SymbolId>,
}

/// Inputs for building a [`Classifier`] for one module's token stream.
pub(super) struct ClassifierInput<'a, 'c> {
    pub(super) model: &'a SemanticModel,
    pub(super) expanded: Option<&'a ExpandedModel>,
    pub(super) cache: &'c ModuleIndexCache,
    pub(super) index: &'c ModuleIndex<'a>,
    pub(super) module_id: ModuleId,
    pub(super) source_id: SourceId,
    pub(super) is_stdlib_doc: bool,
    pub(super) path: &'a str,
    pub(super) text: &'a str,
    pub(super) tokens: &'a [LexToken],
}

impl<'a, 'c> Classifier<'a, 'c> {
    pub(super) fn new(input: ClassifierInput<'a, 'c>) -> Self {
        let ClassifierInput {
            model,
            expanded,
            cache,
            index,
            module_id,
            source_id,
            is_stdlib_doc,
            path,
            text,
            tokens,
        } = input;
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
        let expanded_by_name = build_expanded_table(expanded, path);
        let annotation_by_name = build_annotation_table(model, module_id);
        Self {
            model,
            expanded,
            cache,
            index,
            module_id,
            source_id,
            is_stdlib_doc,
            text,
            tokens,
            stdlib_type_by_name,
            stdlib_receiver_by_name,
            expanded_by_name,
            annotation_by_name,
        }
    }
}

fn build_expanded_table<'a>(
    expanded: Option<&'a ExpandedModel>,
    path: &str,
) -> HashMap<&'a str, SymbolId> {
    let Some(expanded) = expanded else {
        return HashMap::new();
    };
    let Some(module) = expanded
        .model
        .modules()
        .iter()
        .find(|module| module.path == path)
    else {
        return HashMap::new();
    };
    let Some(scope_id) = expanded
        .model
        .analysis()
        .module_scopes
        .get(&module.id)
        .copied()
    else {
        return HashMap::new();
    };
    let scope = expanded.model.symbols().scope(scope_id);
    let mut table = HashMap::new();
    for (name, &symbol) in &scope.type_bindings {
        table.insert(name.as_str(), symbol);
    }
    for (name, &symbol) in &scope.value_bindings {
        table.insert(name.as_str(), symbol);
    }
    table
}

fn build_annotation_table(model: &SemanticModel, module_id: ModuleId) -> HashMap<&str, SymbolId> {
    let mut table = HashMap::new();
    for symbol_id in model.visible_symbols_in_module(module_id) {
        let symbol = model.symbols().symbol(symbol_id);
        if macro_symbols::is_annotation_kind(symbol.kind) {
            table.entry(symbol.name.as_str()).or_insert(symbol.id);
        }
    }
    table
}

impl Classifier<'_, '_> {
    pub(super) fn classify(&self, position: usize) -> Option<TokenClass> {
        let token = self.tokens.get(position)?;
        match token.kind {
            TokenKind::At => Some(self.classify_at(position)),
            TokenKind::Ident => self.classify_ident(position),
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
        if self.is_member(position) {
            return Some(self.classify_member(position));
        }
        if let Some(entry) = self.index.decl_at(token.span.start) {
            return self.declaration_class(entry);
        }
        if let Some(symbol) = self.model.symbol_at(self.source_id, token.span.start) {
            return Some(self.symbol_class(symbol));
        }
        if let Some(class) = self.inactive_declaration_class(position) {
            return Some(class);
        }
        if let Some(expanded) = self.expanded {
            if let Some(&symbol) = self.expanded_by_name.get(self.token_text(token)) {
                return Some(self.expanded_class(expanded, symbol));
            }
        }
        if let Some(&symbol) = self.stdlib_type_by_name.get(self.token_text(token)) {
            return Some(self.symbol_class(symbol));
        }
        Some(TokenClass::plain(VARIABLE))
    }

    /// Classifies the name of a declaration that the semantic model dropped
    /// because its `@Platform` filter excluded it from the active target.
    fn inactive_declaration_class(&self, position: usize) -> Option<TokenClass> {
        let token = self.tokens.get(position)?;
        let module = self.model.modules().module(self.module_id);
        let in_inactive_region = module.inactive_regions.iter().any(|region| {
            region.span.source == self.source_id && span_contains(region.span, token.span.start)
        });
        if !in_inactive_region {
            return None;
        }
        let keyword_index = position.checked_sub(1)?;
        let keyword = self.tokens.get(keyword_index)?;
        if !matches!(keyword.kind, TokenKind::Keyword(_)) {
            return None;
        }
        let mut modifiers = DECLARATION;
        let token_type = match self.token_text(keyword) {
            "function" => {
                if self.preceded_by_async(keyword_index) {
                    modifiers |= ASYNC;
                }
                FUNCTION
            }
            "macro" => MACRO,
            "annotation" => DECORATOR,
            "class" => CLASS,
            "interface" => INTERFACE,
            "enum" => ENUM,
            "namespace" => NAMESPACE,
            "type" => {
                if !self.is_type_declaration_name(position) {
                    return None;
                }
                TYPE
            }
            "const" => {
                modifiers |= READONLY;
                VARIABLE
            }
            "let" => VARIABLE,
            _ => return None,
        };
        Some(TokenClass::with(token_type, modifiers))
    }

    /// A `type` keyword only introduces a declaration when its name is
    /// followed by type parameters, a type block, an alias assignment, or an
    /// explicit colon. Import/export type modifiers (`import { type Name }`,
    /// `import type Name from`, `export { type Name }`) end with `}`/`,`/`as`/
    /// `from` instead.
    fn is_type_declaration_name(&self, position: usize) -> bool {
        self.tokens.get(position + 1).is_some_and(|next| {
            matches!(
                next.kind,
                TokenKind::Assign | TokenKind::Less | TokenKind::LeftBrace | TokenKind::Colon
            )
        })
    }

    fn preceded_by_async(&self, keyword_index: usize) -> bool {
        keyword_index
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))
            .is_some_and(|token| {
                matches!(token.kind, TokenKind::Keyword(_)) && self.token_text(token) == "async"
            })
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

    fn is_stdlib_source(&self, source_id: SourceId) -> bool {
        if source_id == self.source_id && self.is_stdlib_doc {
            return true;
        }
        self.model
            .modules()
            .iter()
            .find(|module| module.source_id == source_id)
            .is_some_and(|module| module.is_stdlib)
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

    fn expanded_class(&self, expanded: &ExpandedModel, symbol: SymbolId) -> TokenClass {
        let info = expanded.model.symbols().symbol(symbol);
        let source_id = expanded.model.modules().module(info.module).source_id;
        let mut modifiers = if self.is_stdlib_source(source_id) {
            DEFAULT_LIBRARY
        } else {
            0
        };
        let token_type = kind_token_type(info.kind, &mut modifiers);
        TokenClass::with(token_type, modifiers)
    }

    fn declaration_class(&self, entry: &DeclEntry<'_>) -> Option<TokenClass> {
        let mut modifiers = DECLARATION;
        if self.is_stdlib_module(self.module_id) {
            modifiers |= DEFAULT_LIBRARY;
        }
        let token_type = match &entry.kind {
            DeclKind::Function(function) => {
                if function.is_async {
                    modifiers |= ASYNC;
                }
                Some(FUNCTION)
            }
            DeclKind::Class(_) => Some(CLASS),
            DeclKind::Interface(_) => Some(INTERFACE),
            DeclKind::Enum(_) => Some(ENUM),
            DeclKind::EnumMember { .. } => Some(ENUM_MEMBER),
            DeclKind::TypeAlias(_) | DeclKind::TypeBlock(_) => Some(TYPE),
            DeclKind::Variable { kind, .. } => {
                if matches!(kind, VariableKind::Const) {
                    modifiers |= READONLY;
                }
                Some(VARIABLE)
            }
            DeclKind::Parameter { param } => {
                if param.access.is_some() {
                    if param.is_readonly {
                        modifiers |= READONLY;
                    }
                    Some(PROPERTY)
                } else {
                    Some(PARAMETER)
                }
            }
            DeclKind::PatternBinding { is_mutable, .. } => {
                if !is_mutable {
                    modifiers |= READONLY;
                }
                Some(VARIABLE)
            }
            DeclKind::TypeParameter { .. } => {
                modifiers &= !DECLARATION;
                Some(TYPE_PARAMETER)
            }
            DeclKind::Namespace(_) => Some(NAMESPACE),
            DeclKind::Annotation(_) => Some(DECORATOR),
            DeclKind::Macro(declaration) => {
                if declaration.is_async {
                    modifiers |= ASYNC;
                }
                Some(MACRO)
            }
            DeclKind::ClassMember { owner, member } => {
                class_member_type(owner, member, &entry.name, &mut modifiers)
            }
            DeclKind::InterfaceMember { owner, member } => {
                interface_member_type(owner, member, &entry.name, &mut modifiers)
            }
        }?;
        Some(TokenClass::with(token_type, modifiers))
    }

    fn token_text(&self, token: &LexToken) -> &str {
        let start = (token.span.start as usize).min(self.text.len());
        let end = (token.span.end as usize).min(self.text.len());
        self.text.get(start..end).unwrap_or("")
    }
}
