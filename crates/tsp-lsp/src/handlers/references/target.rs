//! Resolves the semantic declaration group under the cursor.
//!
//! A target group is keyed by the declaration's module path and name spans so
//! the same identity can be matched against separately analyzed snapshots.

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{LoadedModule, SemanticModel, SymbolId};

use crate::handlers::ast_index::{DeclEntry, DeclKind, ModuleIndex, ModuleIndexCache};
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, ResolvedDecl, ResolvedMemberTarget};

use super::TargetGroup;

/// Resolves the group of declarations referenced at `offset`.
pub(super) fn resolve_target_group<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache<'a>,
    module: &LoadedModule,
    index: &ModuleIndex<'a>,
    source_id: SourceId,
    text: &str,
    offset: u32,
) -> Option<TargetGroup> {
    if let Some(site) = index.import_specifier_at(offset) {
        if let Some(target) = members::resolve_import_binding_cached(
            model,
            cache,
            module.id,
            unquote(site.source),
            &site.specifier.name.name,
        ) {
            if let Some(group) = group_for_resolved(model, cache, &target) {
                return Some(group);
            }
        }
    }
    if let Some(target) = members::resolve_member_target(model, cache, index, module.id, offset) {
        if let Some(group) = group_for_target(model, cache, &target) {
            return Some(group);
        }
    }
    if let Some(entry) = index.decl_at(offset) {
        return Some(group_for_entry(model, module, index, entry, None));
    }
    if let Some(annotation) = macro_symbols::annotation_at(text, source_id, offset) {
        if let Some(symbol) = macro_symbols::annotation_symbol(model, module.id, annotation.name) {
            if let Some(group) = group_for_symbol(model, cache, symbol) {
                return Some(group);
            }
        }
    }
    let symbol = members::symbol_at_checked(model, index, source_id, text, offset)?;
    group_for_symbol(model, cache, symbol)
}

/// Returns the narrowest identifier-like span containing `offset`.
pub(super) fn identifier_span_at(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    offset: u32,
) -> Option<Span> {
    let mut best: Option<Span> = None;
    let mut consider = |span: Span| {
        if span.is_empty() || span.source != source_id || !contains_offset(span, offset) {
            return;
        }
        if best.is_none_or(|current| span.len() < current.len()) {
            best = Some(span);
        }
    };
    for entry in &index.decls {
        consider(entry.name_span);
    }
    for site in &index.ref_sites {
        consider(site.span);
    }
    for site in &index.imports {
        consider(site.specifier.name.span);
        if let Some(alias) = &site.specifier.alias {
            consider(alias.span);
        }
    }
    for span in model.analysis().span_refs.keys() {
        consider(*span);
    }
    best
}

fn group_for_symbol<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache<'a>,
    symbol: SymbolId,
) -> Option<TargetGroup> {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    let index = cache.get(module.source_id, &module.ast);
    if let Some(entry) = index
        .decl_by_span(info.decl_span)
        .or_else(|| index.decl_at(info.decl_span.start))
    {
        return Some(group_for_entry(model, module, &index, entry, Some(symbol)));
    }
    Some(TargetGroup {
        path: module.path.clone(),
        name: info.name.clone(),
        spans: vec![(info.decl_span.start, info.decl_span.end)],
        is_stdlib: module.is_stdlib,
    })
}

fn group_for_resolved<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache<'a>,
    target: &ResolvedDecl,
) -> Option<TargetGroup> {
    let module = model
        .modules()
        .iter()
        .find(|module| module.source_id == target.source_id)?;
    let index = cache.get(module.source_id, &module.ast);
    let entry = index
        .decl_by_span(target.name_span)
        .or_else(|| index.decl_at(target.name_span.start))?;
    Some(group_for_entry(model, module, &index, entry, None))
}

fn group_for_target<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache<'a>,
    target: &ResolvedMemberTarget,
) -> Option<TargetGroup> {
    let module = model
        .modules()
        .iter()
        .find(|module| module.source_id == target.source_id)?;
    let index = cache.get(module.source_id, &module.ast);
    let entry = index
        .decl_by_span(target.name_span)
        .or_else(|| index.decl_at(target.name_span.start))?;
    Some(group_for_entry(model, module, &index, entry, None))
}

fn group_for_entry(
    model: &SemanticModel,
    module: &LoadedModule,
    index: &ModuleIndex<'_>,
    entry: &DeclEntry<'_>,
    symbol_hint: Option<SymbolId>,
) -> TargetGroup {
    let symbol = symbol_hint
        .or_else(|| symbol_for_entry(model, module, entry))
        .or_else(|| model.symbol_at(module.source_id, entry.name_span.start));
    let mut group = TargetGroup {
        path: module.path.clone(),
        name: entry.name.clone(),
        spans: vec![(entry.name_span.start, entry.name_span.end)],
        is_stdlib: module.is_stdlib,
    };
    // Non-canonical binding sites (such as the second alternative of an
    // or-pattern) share a semantic symbol whose declaration span belongs to
    // the canonical alternative. Include that span so references and renames
    // started from any alias cover the whole binding.
    if let Some(symbol) = symbol {
        let info = model.symbols().symbol(symbol);
        if info.module == module.id && info.name == entry.name {
            group.add(info.decl_span);
        }
    }
    match &entry.kind {
        DeclKind::Function(_) => {
            if let Some(symbol) = symbol {
                let info = model.symbols().symbol(symbol);
                for other in &index.decls {
                    if other.name != entry.name
                        || other.owner.kind != entry.owner.kind
                        || other.owner.name != entry.owner.name
                        || !matches!(other.kind, DeclKind::Function(_))
                    {
                        continue;
                    }
                    let is_overload = other.name_span == info.decl_span
                        || other
                            .node
                            .is_some_and(|node| info.overloads.contains(&node));
                    if is_overload {
                        group.add(other.name_span);
                    }
                }
            }
        }
        DeclKind::ClassMember { .. } | DeclKind::InterfaceMember { .. } => {
            for other in &index.decls {
                if other.name != entry.name
                    || other.owner.kind != entry.owner.kind
                    || other.owner.name != entry.owner.name
                {
                    continue;
                }
                let same_kind = matches!(
                    (&entry.kind, &other.kind),
                    (DeclKind::ClassMember { .. }, DeclKind::ClassMember { .. })
                        | (
                            DeclKind::InterfaceMember { .. },
                            DeclKind::InterfaceMember { .. }
                        )
                );
                if same_kind {
                    group.add(other.name_span);
                }
            }
        }
        DeclKind::EnumMember { .. } => {
            for other in &index.decls {
                if other.name == entry.name
                    && other.owner.kind == entry.owner.kind
                    && other.owner.name == entry.owner.name
                    && matches!(other.kind, DeclKind::EnumMember { .. })
                {
                    group.add(other.name_span);
                }
            }
        }
        _ => {}
    }
    group
}

fn symbol_for_entry(
    model: &SemanticModel,
    module: &LoadedModule,
    entry: &DeclEntry<'_>,
) -> Option<SymbolId> {
    model
        .symbols()
        .iter_symbols()
        .find(|symbol| {
            symbol.module == module.id
                && symbol.name == entry.name
                && (symbol.decl_span == entry.name_span
                    || entry
                        .node
                        .is_some_and(|node| symbol.overloads.contains(&node)))
        })
        .map(|symbol| symbol.id)
}

fn contains_offset(span: Span, offset: u32) -> bool {
    span.start <= offset && offset < span.end
}

fn unquote(source: &str) -> &str {
    source.trim_matches(|ch| ch == '"' || ch == '\'')
}
