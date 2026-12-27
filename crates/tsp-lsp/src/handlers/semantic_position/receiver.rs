//! A completion cursor may sit after a bare `.`/`?.`, not on an identifier.
//! Map the dot through the same coordinate bridge as a typed member token,
//! then resolve the real AST receiver in that model.

use tsp_sema::ty::TypeId;
use tsp_sema::SemanticModel;

use super::{members, word_bytes, SemanticPosition, Site};

pub(crate) struct MemberCompletion<'a> {
    pub model: &'a SemanticModel,
    pub ty: TypeId,
}

impl<'a> SemanticPosition<'a> {
    /// `None` means this is not a member-completion site. An unresolved
    /// receiver at a member site must not fall through to lexical completion.
    pub fn member_completion(&self, cursor: u32) -> Option<Option<MemberCompletion<'a>>> {
        let text = &self.document.text;
        let word = word_bytes(text, cursor);
        let before = text.get(..word.start as usize)?.trim_end();
        let dot = before.strip_suffix('.')?.len() as u32;
        Some(self.query_sites(dot, &(dot..cursor), |site| {
            let property_start = site.offset + (word.start - dot);
            let ty = site.completion_receiver(site.offset, property_start)?;
            Some(MemberCompletion {
                model: site.model,
                ty,
            })
        }))
    }
}

impl Site<'_> {
    fn completion_receiver(&self, dot: u32, property_start: u32) -> Option<TypeId> {
        if let Some(pattern) = self
            .index
            .pattern_member_at(property_start)
            .or_else(|| self.index.pattern_member_dot_at(dot))
        {
            return members::pattern_receiver_type(self.model, self.module.id, pattern.receiver);
        }
        let receiver = if let Some(member) = self.index.member_at(property_start) {
            member.object
        } else {
            let before_dot = self.text().get(..self.offset as usize)?;
            let before_operator = before_dot.strip_suffix('?').unwrap_or(before_dot);
            let end = before_operator.trim_end().len() as u32;
            self.index.member_receiver_ending_at(end)?
        };
        members::receiver_type(self.model, self.module.id, receiver)
    }
}
