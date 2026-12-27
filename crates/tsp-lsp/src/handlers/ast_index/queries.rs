//! Cursor-oriented lookup methods over a [`ModuleIndex`].

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Expr, QuotePart, SourceFile};

use super::{
    span_contains, walker, CallSite, DeclEntry, DeclKind, EnclosingDeclaration, EnclosingOwner,
    ImportSite, MemberSite, ModuleIndex, PatternMemberSite,
};

impl<'a> ModuleIndex<'a> {
    /// Builds an index for `ast`.
    pub fn build(ast: &'a SourceFile) -> Self {
        let mut index = walker::walk_module(ast);
        index.decls.sort_by_key(|entry| {
            (
                entry.name_span.source.0,
                entry.name_span.start,
                entry.name_span.len(),
            )
        });
        index
            .members
            .sort_by_key(|site| (site.property.span.source.0, site.property.span.start));
        index.member_receivers = index.members.iter().map(|site| site.object).collect();
        index.member_receivers.sort_by_key(|expr| expr.span.end);
        index
            .pattern_members
            .sort_by_key(|site| (site.member.span.source.0, site.member.span.start));
        index
            .calls
            .sort_by_key(|site| (callee_target_span(site.callee).start, site.call.span.start));
        index.decl_ends = prefix_ends(index.decls.iter().map(|entry| entry.name_span));
        index.member_ends = prefix_ends(index.members.iter().map(|site| site.property.span));
        index.pattern_member_ends =
            prefix_ends(index.pattern_members.iter().map(|site| site.member.span));
        index.call_ends = prefix_ends(
            index
                .calls
                .iter()
                .map(|site| callee_target_span(site.callee)),
        );
        index.macro_bodies.sort_by_key(|span| span.start);
        index.macro_body_ends = prefix_ends(index.macro_bodies.iter().copied());
        index.quote_parts = index.quotes.iter().flat_map(|quote| &quote.parts).collect();
        index
            .quote_parts
            .sort_by_key(|part| quote_part_span(part).start);
        index.quote_part_ends =
            prefix_ends(index.quote_parts.iter().map(|part| quote_part_span(part)));
        index
    }

    pub(crate) fn quote_part_at(&self, offset: u32) -> Option<&'a QuotePart> {
        innermost_at(&self.quote_parts, &self.quote_part_ends, offset, |part| {
            quote_part_span(part)
        })
        .copied()
    }

    pub(crate) fn in_macro_body(&self, offset: u32) -> bool {
        innermost_at(&self.macro_bodies, &self.macro_body_ends, offset, |span| {
            *span
        })
        .is_some()
    }

    /// Returns the innermost declaration whose name span contains `offset`.
    pub fn decl_at(&self, offset: u32) -> Option<&DeclEntry<'a>> {
        innermost_at(&self.decls, &self.decl_ends, offset, |entry| {
            entry.name_span
        })
    }

    /// Finds the declaration entry matching a symbol's declaration span.
    pub fn decl_by_span(&self, span: Span) -> Option<&DeclEntry<'a>> {
        let upper = self
            .decls
            .partition_point(|entry| entry.name_span.start <= span.start);
        if let Some(entry) = self.decls[..upper]
            .iter()
            .rev()
            .take_while(|entry| entry.name_span.start == span.start)
            .find(|entry| entry.name_span == span)
        {
            return Some(entry);
        }
        self.decls.iter().find(|entry| {
            entry.full_span.source == span.source
                && span_contains(entry.full_span, span.start)
                && matches!(
                    entry.kind,
                    DeclKind::Variable { .. }
                        | DeclKind::Parameter { .. }
                        | DeclKind::PatternBinding { .. }
                )
        })
    }

    /// Returns the innermost member access whose property name contains `offset`.
    pub fn member_at(&self, offset: u32) -> Option<&MemberSite<'a>> {
        innermost_at(&self.members, &self.member_ends, offset, |site| {
            site.property.span
        })
        .filter(|site| !site.property.name.is_empty())
    }

    /// Also works for a member with a parser-recovered (empty) name.
    pub(crate) fn member_receiver_ending_at(&self, end: u32) -> Option<&'a Expr> {
        let index = self
            .member_receivers
            .partition_point(|expr| expr.span.end < end);
        self.member_receivers
            .get(index)
            .copied()
            .filter(|expr| expr.span.end == end)
    }

    /// Returns the enum-pattern member whose name contains `offset`.
    pub fn pattern_member_at(&self, offset: u32) -> Option<&PatternMemberSite<'a>> {
        innermost_at(
            &self.pattern_members,
            &self.pattern_member_ends,
            offset,
            |site| site.member.span,
        )
        .filter(|site| !site.member.name.is_empty())
    }

    /// Returns the enum-pattern member whose dot contains `offset`. The
    /// separator span may be empty for a bare dot at end of input.
    pub(crate) fn pattern_member_dot_at(&self, offset: u32) -> Option<&PatternMemberSite<'a>> {
        self.pattern_members
            .iter()
            .filter(|site| span_contains(site.dot_span, offset))
            .min_by_key(|site| site.dot_span.len())
    }

    /// Returns the precise `this` keyword span containing `offset`, if any.
    ///
    /// Only AST keyword nodes (type and expression positions) are recorded, so
    /// comments and string literals containing the word `this` never match.
    pub fn this_span_at(&self, offset: u32) -> Option<Span> {
        self.this_spans
            .iter()
            .copied()
            .find(|span| span_contains(*span, offset))
    }

    /// Returns the precise `super` keyword span containing `offset`, if any.
    ///
    /// Only AST expression nodes are recorded, so comments and string
    /// literals containing the word `super` never match.
    pub fn super_span_at(&self, offset: u32) -> Option<Span> {
        self.super_spans
            .iter()
            .copied()
            .find(|span| span_contains(*span, offset))
    }

    /// Returns the innermost class or interface declaration containing `offset`.
    pub fn enclosing_owner_at(&self, offset: u32) -> Option<EnclosingOwner<'a>> {
        let mut best: Option<&DeclEntry<'a>> = None;
        for entry in &self.decls {
            if !matches!(entry.kind, DeclKind::Class(_) | DeclKind::Interface(_)) {
                continue;
            }
            if !span_contains(entry.full_span, offset) {
                continue;
            }
            if best.is_none_or(|current| entry.full_span.len() < current.full_span.len()) {
                best = Some(entry);
            }
        }
        let entry = best?;
        let declaration = match &entry.kind {
            DeclKind::Class(class) => EnclosingDeclaration::Class(class),
            DeclKind::Interface(interface) => EnclosingDeclaration::Interface(interface),
            _ => return None,
        };
        Some(EnclosingOwner {
            name_span: entry.name_span,
            full_span: entry.full_span,
            declaration,
        })
    }

    /// Returns the innermost call whose callee name contains `offset`.
    pub fn call_at(&self, offset: u32) -> Option<&CallSite<'a>> {
        innermost_at(&self.calls, &self.call_ends, offset, |site| {
            callee_target_span(site.callee)
        })
    }

    /// Returns the import specifier binding whose name or alias contains `offset`.
    pub fn import_specifier_at(&self, offset: u32) -> Option<&ImportSite<'a>> {
        for site in &self.imports {
            if span_contains(site.specifier.name.span, offset) {
                return Some(site);
            }
            if let Some(alias) = &site.specifier.alias {
                if span_contains(alias.span, offset) {
                    return Some(site);
                }
            }
        }
        None
    }

    /// Returns the module specifier string literal containing `offset`.
    pub fn module_specifier_at(&self, offset: u32) -> Option<(&'a str, Span)> {
        self.module_specifiers
            .iter()
            .copied()
            .find(|(_, span)| span_contains(*span, offset))
    }

    /// Counts function overload declarations sharing `entry`'s name and owner.
    pub fn function_overload_count(&self, entry: &DeclEntry<'a>) -> usize {
        let count = self
            .decls
            .iter()
            .filter(|other| {
                matches!(other.kind, DeclKind::Function(_))
                    && other.name == entry.name
                    && other.owner.kind == entry.owner.kind
                    && other.owner.name == entry.owner.name
            })
            .count();
        count.max(1)
    }
}

/// Prefix maximum of effective span ends. This bounds the backward search
/// for nested spans when resolving every identifier in a semantic-token pass.
fn prefix_ends(spans: impl Iterator<Item = Span>) -> Vec<u32> {
    let mut end = 0;
    spans
        .map(|span| {
            end = end.max(if span.is_empty() {
                span.end.saturating_add(1)
            } else {
                span.end
            });
            end
        })
        .collect()
}

fn innermost_at<'a, T>(
    entries: &'a [T],
    ends: &[u32],
    offset: u32,
    span: impl Fn(&T) -> Span,
) -> Option<&'a T> {
    let upper = entries.partition_point(|entry| span(entry).start <= offset);
    entries[..upper]
        .iter()
        .rev()
        .zip(ends[..upper].iter().rev())
        .take_while(|(_, end)| **end > offset)
        .map(|(entry, _)| entry)
        .filter(|entry| span_contains(span(entry), offset))
        .min_by_key(|entry| span(entry).len())
}

fn callee_target_span(callee: &Expr) -> Span {
    match &callee.kind {
        tsp_syntax::ast::ExprKind::Member { property, .. } => property.span,
        tsp_syntax::ast::ExprKind::Ident(ident) => ident.span,
        _ => callee.span,
    }
}

fn quote_part_span(part: &QuotePart) -> Span {
    match part {
        QuotePart::Raw(span) => *span,
        QuotePart::Interpolation(splice) => splice.span,
    }
}
