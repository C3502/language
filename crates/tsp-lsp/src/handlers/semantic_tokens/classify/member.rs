//! Lexical fallbacks when a member has no resolved declaration identity.

use super::*;

impl Classifier<'_, '_> {
    pub(super) fn classify_unresolved_member(&self, position: usize) -> TokenClass {
        let offset = self.tokens[position].span.start;
        if self.index.member_at(offset).is_none() && !self.semantic.in_raw_quote(offset) {
            // Qualified type references are not member expressions, even
            // though their final segment is lexically after a dot.
            if let Some(symbol) = members::symbol_at_checked(
                self.model,
                self.index,
                self.source_id,
                self.text,
                offset,
            ) {
                return self.symbol_class(symbol);
            }
            if let Some(class) = self.inactive_stdlib_member(position) {
                return class;
            }
        }
        // A lexical hint only: never grant identity or library modifiers to
        // a spelling merely because it's followed by parentheses.
        let token_type = match self.tokens.get(position + 1).map(|next| next.kind) {
            Some(TokenKind::LeftParen) => METHOD,
            _ => PROPERTY,
        };
        TokenClass::plain(token_type)
    }

    /// Preserve highlighting of enum constants in dropped @Platform arguments
    /// (which have no active AST). No expanded IDs are used as raw-model IDs.
    fn inactive_stdlib_member(&self, position: usize) -> Option<TokenClass> {
        let token = self.tokens.get(position)?;
        if !self.in_inactive_region(token.span.start) {
            return None;
        }
        let receiver = position
            .checked_sub(2)
            .and_then(|index| self.tokens.get(index))?;
        if receiver.kind != TokenKind::Ident {
            return None;
        }
        let owner = *self
            .stdlib_receiver_by_name
            .get(self.token_text(receiver))?;
        let member = self
            .model
            .symbols()
            .lookup_member_in_namespace(owner, self.token_text(token))?;
        Some(self.symbol_class(member))
    }
}
