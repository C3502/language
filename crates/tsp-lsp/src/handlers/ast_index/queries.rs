//! Cursor-oriented lookup methods over a [`ModuleIndex`].

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Expr, SourceFile};

use super::{
    span_contains, walker, CallSite, DeclEntry, DeclKind, EnclosingDeclaration, EnclosingOwner,
    ImportSite, MemberSite, ModuleIndex,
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
        index
            .calls
            .sort_by_key(|site| (site.call.span.source.0, site.call.span.start));
        index
    }

    /// Returns the innermost declaration whose name span contains `offset`.
    pub fn decl_at(&self, offset: u32) -> Option<&DeclEntry<'a>> {
        let upper = self
            .decls
            .partition_point(|entry| entry.name_span.start <= offset);
        let mut best: Option<&DeclEntry<'a>> = None;
        for entry in self.decls[..upper].iter().rev() {
            if !span_contains(entry.name_span, offset) {
                continue;
            }
            if best.is_none_or(|current| entry.name_span.len() < current.name_span.len()) {
                best = Some(entry);
            }
        }
        best
    }

    /// Finds the declaration entry matching a symbol's declaration span.
    pub fn decl_by_span(&self, span: Span) -> Option<&DeclEntry<'a>> {
        let upper = self
            .decls
            .partition_point(|entry| entry.name_span.start <= span.start);
        if let Some(entry) = self.decls[..upper]
            .iter()
            .rev()
            .find(|entry| entry.name_span.source == span.source && entry.name_span == span)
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
        let upper = self
            .members
            .partition_point(|site| site.property.span.start <= offset);
        let mut best: Option<&MemberSite<'a>> = None;
        for site in self.members[..upper].iter().rev() {
            if !span_contains(site.property.span, offset) {
                continue;
            }
            if best.is_none_or(|current| site.property.span.len() < current.property.span.len()) {
                best = Some(site);
            }
        }
        best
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
        let upper = self
            .calls
            .partition_point(|site| site.call.span.start <= offset);
        let mut best: Option<(&CallSite<'a>, u32)> = None;
        for site in self.calls[..upper].iter().rev() {
            let target = callee_target_span(site.callee);
            if !span_contains(target, offset) {
                continue;
            }
            if best.is_none_or(|(_, len)| target.len() < len) {
                best = Some((site, target.len()));
            }
        }
        best.map(|(site, _)| site)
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

fn callee_target_span(callee: &Expr) -> Span {
    match &callee.kind {
        tsp_syntax::ast::ExprKind::Member { property, .. } => property.span,
        tsp_syntax::ast::ExprKind::Ident(ident) => ident.span,
        _ => callee.span,
    }
}
