//! Member-access classification for `receiver.member` and `receiver?.member`.
//!
//! Members are resolved through semantic call/member data first, then the
//! receiver symbol's namespace or type, and finally a call-shape heuristic.

use tsp_sema::{SymbolId, SymbolKind};
use tsp_syntax::TokenKind;

use crate::handlers::ast_index::{DeclKind, ModuleIndex};
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, ResolvedDecl};

use super::*;

impl Classifier<'_, '_> {
    pub(super) fn classify_member(&self, position: usize) -> TokenClass {
        let token = &self.tokens[position];
        if let Some(target) =
            members::resolve_member(self.model, self.index, self.module_id, token.span.start)
        {
            if let Some(class) = self.resolved_member_class(&target) {
                return class;
            }
        }
        if let Some(symbol) = self.model.symbol_at(self.source_id, token.span.start) {
            let kind = self.model.symbols().symbol(symbol).kind;
            if !matches!(kind, SymbolKind::Variable(_) | SymbolKind::Parameter) {
                return self.symbol_class(symbol);
            }
        }
        if let Some(class) = self.receiver_member_class(position) {
            return class;
        }
        let token_type = match self.tokens.get(position + 1).map(|next| next.kind) {
            Some(TokenKind::LeftParen) => METHOD,
            _ => PROPERTY,
        };
        TokenClass::plain(token_type)
    }

    /// Resolves a member of a receiver whose surrounding declaration was
    /// filtered out of the semantic model (for example `PlatformTarget.Linux`
    /// inside an inactive `@Platform` branch).
    fn receiver_member_class(&self, position: usize) -> Option<TokenClass> {
        let previous = position
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))?;
        if !matches!(previous.kind, TokenKind::Dot | TokenKind::QuestionDot) {
            return None;
        }
        let receiver = position
            .checked_sub(2)
            .and_then(|index| self.tokens.get(index))?;
        if receiver.kind != TokenKind::Ident {
            return None;
        }
        let receiver_name = self.token_text(receiver);
        let receiver_symbol = self
            .model
            .symbol_at(self.source_id, receiver.span.start)
            .or_else(|| self.module_binding(receiver_name))
            .or_else(|| {
                self.expanded.and_then(|expanded| {
                    macro_symbols::expanded_symbol_by_name(expanded, self.path, receiver_name)
                })
            })
            .or_else(|| {
                macro_symbols::stdlib_symbol(self.model, receiver_name, |kind| {
                    matches!(
                        kind,
                        SymbolKind::Class
                            | SymbolKind::Interface
                            | SymbolKind::Enum
                            | SymbolKind::Namespace
                    )
                })
            })?;
        let kind = self.model.symbols().symbol(receiver_symbol).kind;
        let member_name = self.token_text(&self.tokens[position]);
        if matches!(
            kind,
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum | SymbolKind::Namespace
        ) {
            let member = self
                .model
                .symbols()
                .lookup_member_in_namespace(receiver_symbol, member_name)?;
            return Some(self.symbol_class(member));
        }
        let ty = self.model.type_of_symbol(receiver_symbol)?;
        let member = self
            .model
            .members_of_type(ty)
            .into_iter()
            .find(|member| member.name == member_name)?;
        Some(TokenClass::plain(if member.is_method {
            METHOD
        } else {
            PROPERTY
        }))
    }

    fn module_binding(&self, name: &str) -> Option<SymbolId> {
        let scope = self
            .model
            .analysis()
            .module_scopes
            .get(&self.module_id)
            .copied()?;
        self.model
            .symbols()
            .lookup_value(scope, name)
            .or_else(|| self.model.symbols().lookup_type(scope, name))
    }

    fn resolved_member_class(&self, target: &ResolvedDecl) -> Option<TokenClass> {
        let module = self
            .model
            .modules()
            .iter()
            .find(|module| module.source_id == target.source_id)?;
        let index = ModuleIndex::build(&module.ast);
        let entry = index
            .decl_by_span(target.name_span)
            .or_else(|| index.decl_at(target.name_span.start))?;
        let mut modifiers = if module.is_stdlib { DEFAULT_LIBRARY } else { 0 };
        let token_type = match &entry.kind {
            DeclKind::ClassMember { owner, member } => {
                class_member_type(owner, member, &entry.name, &mut modifiers)?
            }
            DeclKind::InterfaceMember { owner, member } => {
                interface_member_type(owner, member, &entry.name, &mut modifiers)?
            }
            DeclKind::Function(function) => {
                if function.is_async {
                    modifiers |= ASYNC;
                }
                FUNCTION
            }
            DeclKind::EnumMember { .. } => ENUM_MEMBER,
            DeclKind::Class(_) => CLASS,
            DeclKind::Interface(_) => INTERFACE,
            DeclKind::Enum(_) => ENUM,
            DeclKind::Namespace(_) => NAMESPACE,
            DeclKind::TypeAlias(_) | DeclKind::TypeBlock(_) => TYPE,
            DeclKind::Variable { kind, .. } => {
                if matches!(kind, VariableKind::Const) {
                    modifiers |= READONLY;
                }
                VARIABLE
            }
            DeclKind::Parameter { .. } => PARAMETER,
            DeclKind::TypeParameter { .. } => TYPE_PARAMETER,
            DeclKind::Annotation(_) => DECORATOR,
            DeclKind::Macro(_) => MACRO,
        };
        Some(TokenClass::with(token_type, modifiers))
    }
}
