//! Declaration classification for semantic highlighting.
//!
//! Covers both declarations recorded in the syntax index and declarations the
//! semantic model dropped because a `@Platform` filter excluded them from the
//! active target.

use super::*;

impl Classifier<'_, '_> {
    /// Classifies the name of a declaration that the semantic model dropped
    /// because its `@Platform` filter excluded it from the active target.
    pub(super) fn inactive_declaration_class(&self, position: usize) -> Option<TokenClass> {
        let token = self.tokens.get(position)?;
        if !self.in_inactive_region(token.span.start) {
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

    pub(super) fn in_inactive_region(&self, offset: u32) -> bool {
        self.semantic
            .raw_module
            .inactive_regions
            .iter()
            .any(|region| span_contains(region.span, offset))
    }
}

/// Classify a declaration from whichever snapshot resolved it. References
/// share all declaration modifiers except the declaration bit itself.
pub(super) fn declaration_class(
    entry: &DeclEntry<'_>,
    is_stdlib: bool,
    is_declaration: bool,
) -> Option<TokenClass> {
    let mut modifiers = if is_declaration { DECLARATION } else { 0 };
    if is_stdlib {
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
        DeclKind::Interface(_) | DeclKind::Effect(_) => Some(INTERFACE),
        DeclKind::EffectOperation { .. } => Some(FUNCTION),
        DeclKind::ResumeBinding => Some(PARAMETER),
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
        DeclKind::PatternBinding {
            is_mutable,
            is_catch_param,
            ..
        } => {
            if *is_catch_param {
                Some(PARAMETER)
            } else {
                if !is_mutable {
                    modifiers |= READONLY;
                }
                Some(VARIABLE)
            }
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
