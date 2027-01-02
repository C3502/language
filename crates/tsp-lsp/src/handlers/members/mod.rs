//! Resolves symbol references and member accesses to declaration targets.
//!
//! Member access (`receiver.member`) is not always name-resolved by the
//! semantic model, especially for instance members and inherited interface
//! methods. This module combines the semantic model's call resolution and
//! receiver types with syntax indexes over the declaring modules to locate the
//! exact member declaration and produce a TypeScript-style signature.

use std::ops::Range;

mod entry;
mod find;
mod target;

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::ty::{CallableParam, Type, TypeId};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{Expr, ExprKind, QualifiedName};

use crate::handlers::ast_index::{DeclEntry, DeclKind, ModuleIndex, ModuleIndexCache};
use crate::handlers::format;
use crate::handlers::jsdoc;
use entry::{overload_total, select_overload_entry};

pub(crate) use entry::{entry_annotation_signature, entry_signature};
pub(crate) use target::resolve_symbol_target;
pub use target::{resolve_member_target, ResolvedMemberTarget};

/// Semantic completion detail shared by member completions and signature help.
pub(crate) fn member_detail(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
) -> String {
    if item.kind == tsp_sema::MemberKind::EnumMember {
        return enum_member_detail(model, item);
    }
    member_completion_fields(model, cache, item).0
}

/// Returns the detail line and optional Markdown JSDoc for one member
/// completion item.
pub(crate) fn member_completion_fields(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
) -> (String, Option<String>) {
    if item.kind == tsp_sema::MemberKind::EnumMember {
        let documentation = resolve_symbol_cached(model, cache, item.symbol, None)
            .as_ref()
            .and_then(|target| declaration_documentation(model, target))
            .or_else(|| declaration_span_documentation(model, cache, item));
        return (enum_member_detail(model, item), documentation);
    }
    let resolved = resolve_symbol_cached(model, cache, item.symbol, None);
    let documentation = resolved
        .as_ref()
        .and_then(|target| declaration_documentation(model, target))
        .or_else(|| declaration_span_documentation(model, cache, item));
    let detail = member_completion_detail(model, cache, item, resolved.as_ref());
    (detail, documentation)
}

fn member_completion_detail(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
    resolved: Option<&ResolvedDecl>,
) -> String {
    let Some(target) = resolved else {
        return model.display_type(item.ty);
    };
    if is_nominal_member_symbol(model, cache, item.symbol) {
        if item.kind == tsp_sema::MemberKind::Method || item.is_method {
            return method_completion_detail(model, cache, item)
                .unwrap_or_else(|| model.display_type(item.ty));
        }
        if member_uses_declaration_signature(model, cache, item.symbol) {
            return target.signature.clone();
        }
        if item.ty != TypeId::UNKNOWN {
            return model.display_type(item.ty);
        }
    }
    target.signature.clone()
}

fn member_uses_declaration_signature(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
) -> bool {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    let index = cache.get(module.source_id, &module.ast);
    index.decl_by_span(info.decl_span).is_some_and(|entry| {
        matches!(
            entry.kind,
            DeclKind::ClassMember {
                member: tsp_syntax::ast::ClassMember::Getter { .. }
                    | tsp_syntax::ast::ClassMember::Setter { .. }
                    | tsp_syntax::ast::ClassMember::Constructor { .. },
                ..
            } | DeclKind::InterfaceMember {
                member: tsp_syntax::ast::InterfaceMember::Getter { .. }
                    | tsp_syntax::ast::InterfaceMember::Setter { .. },
                ..
            }
        )
    })
}

fn method_completion_detail(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
) -> Option<String> {
    let info = model.symbols().symbol(item.symbol);
    let module = model.modules().module(info.module);
    let source = model.sources().try_get(module.source_id)?.text();
    let index = cache.get(module.source_id, &module.ast);
    let base = index.decl_by_span(info.decl_span)?;
    let entry = select_overload_entry(&index, base, None);
    let mut signature = entry::completion_method_signature(
        model,
        entry,
        item.is_static,
        source,
        Some(item.symbol),
    )?;
    signature.push_str(&format::overload_suffix(overload_total(&index, entry)));
    Some(signature)
}

/// Whether `symbol` is a member declared directly on a class or interface
/// (as opposed to a top-level declaration exported by a merged namespace).
pub(crate) fn is_nominal_member_symbol(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
) -> bool {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    let index = cache.get(module.source_id, &module.ast);
    index.decl_by_span(info.decl_span).is_some_and(|entry| {
        matches!(
            entry.kind,
            DeclKind::ClassMember { .. } | DeclKind::InterfaceMember { .. }
        )
    })
}

fn declaration_span_documentation(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    item: &tsp_sema::MemberSummary,
) -> Option<String> {
    // `declaration_span` points at the declared name.  Look up its full
    // declaration in the syntax index so JSDoc extraction starts before
    // modifiers/annotations instead of at the name token.
    let info = model.symbols().symbol(item.symbol);
    let module = model.modules().module(info.module);
    let index = cache.get(module.source_id, &module.ast);
    let source_id = item.declaration_span.source;
    let decl_start = index
        .decl_by_span(item.declaration_span)
        .filter(|entry| entry.full_span.source == source_id)
        .map_or(item.declaration_span.start, |entry| entry.full_span.start);
    let source = model.sources().try_get(source_id)?;
    documentation_markdown(source.text(), decl_start)
}

fn declaration_documentation(model: &SemanticModel, target: &ResolvedDecl) -> Option<String> {
    let source = model.sources().try_get(target.source_id)?;
    documentation_markdown(source.text(), target.full_span.start)
}

fn documentation_markdown(text: &str, decl_start: u32) -> Option<String> {
    let doc = jsdoc::extract(text, decl_start)?;
    let markdown = doc.to_markdown();
    (!markdown.is_empty()).then_some(markdown)
}

fn enum_member_detail(model: &SemanticModel, item: &tsp_sema::MemberSummary) -> String {
    let owner = &model.symbols().symbol(item.owner).name;
    let mut detail = format!("(enum member) {owner}.{}", item.name);
    if !item.params.is_empty() {
        detail.push('(');
        detail.push_str(
            &item
                .params
                .iter()
                .map(|param| {
                    let rest = if param.is_rest { "..." } else { "" };
                    let optional = if param.is_optional { "?" } else { "" };
                    format!(
                        "{rest}{}{optional}: {}",
                        param.name,
                        member_param_type(model, param)
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
        );
        detail.push(')');
    } else if let Some(value) = &item.constant_value {
        detail.push_str(" = ");
        detail.push_str(value);
    }
    detail
}

/// Formats the authored part of an optional payload parameter.  Lowering
/// widens optional parameters with `undefined` for type checking, while LSP
/// labels should retain the source-level `label?: String` spelling.
pub(crate) fn member_param_type(model: &SemanticModel, param: &CallableParam) -> String {
    if param.is_optional {
        if let Type::Union(members) = model.types().get(param.ty) {
            let authored = members
                .iter()
                .copied()
                .filter(|member| *member != TypeId::UNDEFINED)
                .map(|member| model.display_type(member))
                .collect::<Vec<_>>();
            if !authored.is_empty() {
                return authored.join(" | ");
            }
        }
    }
    model.display_type(param.ty)
}

/// Resolves a member site through the semantic descriptor, including enum
/// static policy and payload metadata.
pub(crate) fn resolve_member_summary(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    module_id: ModuleId,
    offset: u32,
) -> Option<tsp_sema::MemberSummary> {
    let site = index.member_at(offset)?;
    let receiver = receiver_type(model, module_id, site.object)?;
    model.member_of_type(receiver, &site.property.name)
}

/// Resolves the enum owner of a qualified pattern receiver such as
/// `ArchitectureTarget` or `types.ArchitectureTarget`. The final path segment
/// is the variant and is intentionally excluded from this walk.
pub(crate) fn pattern_receiver_symbol(
    model: &SemanticModel,
    module: ModuleId,
    path: &QualifiedName,
) -> Option<SymbolId> {
    let receiver_parts = path.parts.get(..path.parts.len().checked_sub(1)?)?;
    let first = receiver_parts.first()?;
    let mut symbol = receiver_symbol(model, module, first.span.start, &first.name)?;
    for part in &receiver_parts[1..] {
        symbol = model
            .symbols()
            .lookup_member_in_namespace(symbol, &part.name)?;
    }
    (model.symbols().symbol(symbol).kind == tsp_sema::SymbolKind::Enum).then_some(symbol)
}

/// Resolves a qualified enum-pattern receiver to its static namespace type.
pub(crate) fn pattern_receiver_type(
    model: &SemanticModel,
    module: ModuleId,
    path: &QualifiedName,
) -> Option<TypeId> {
    let symbol = pattern_receiver_symbol(model, module, path)?;
    model
        .type_of_symbol(symbol)
        .filter(|ty| usable_receiver_type(*ty))
}

/// A declaration target found for hover or go-to-definition.
#[derive(Clone, Debug)]
pub struct ResolvedDecl {
    /// Source file that contains the declaration.
    pub source_id: SourceId,
    /// Span of the declared name (used as the definition range).
    pub name_span: Span,
    /// Span of the whole declaration (used to locate leading JSDoc).
    pub full_span: Span,
    /// TypeScript-LSP-style signature line.
    pub signature: String,
}

/// Resolves a semantic symbol to its declaration and formatted signature.
///
/// When `overload_index` is present, the matching overload declaration is
/// selected instead of the first one.
pub fn resolve_symbol(
    model: &SemanticModel,
    symbol: SymbolId,
    overload_index: Option<usize>,
) -> Option<ResolvedDecl> {
    let cache = ModuleIndexCache::new();
    resolve_symbol_cached(model, &cache, symbol, overload_index)
}

/// Cached variant of [`resolve_symbol`] sharing one request-level index map.
pub fn resolve_symbol_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
    overload_index: Option<usize>,
) -> Option<ResolvedDecl> {
    let sym = model.symbols().symbol(symbol);
    let module = model.modules().module(sym.module);
    let source = model.sources().try_get(module.source_id)?.text();
    let index = cache.get(module.source_id, &module.ast);
    let base = index.decl_by_span(sym.decl_span)?;
    let entry = select_overload_entry(&index, base, overload_index);
    let overload_total = overload_total(&index, entry);
    let signature = entry_signature(model, entry, Some(symbol), source)?;
    let mut signature = signature;
    signature.push_str(&format::overload_suffix(overload_total));
    Some(ResolvedDecl {
        source_id: module.source_id,
        name_span: entry.name_span,
        full_span: entry.full_span,
        signature,
    })
}

/// Resolves the member access or call under the cursor.
///
/// The cursor may be on a called function/method name, on a member property
/// such as `vec.add`, or on a static/namespace member such as `Console.info`
/// or `Maybe.Some`.
pub fn resolve_member(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    module_id: ModuleId,
    offset: u32,
) -> Option<ResolvedDecl> {
    let cache = ModuleIndexCache::new();
    resolve_member_cached(model, &cache, index, module_id, offset)
}

/// Cached variant of [`resolve_member`] sharing one request-level index map.
pub fn resolve_member_cached<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache,
    index: &ModuleIndex<'a>,
    module_id: ModuleId,
    offset: u32,
) -> Option<ResolvedDecl> {
    let target = resolve_member_target(model, cache, index, module_id, offset)?;
    declaration_from_target(model, cache, target)
}

/// Formats the same declaration identity used for navigation and tokens.
pub(crate) fn declaration_from_target(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    target: ResolvedMemberTarget,
) -> Option<ResolvedDecl> {
    let module = model
        .modules()
        .module(model.analysis().module_for_source(target.source_id)?);
    let index = cache.get(module.source_id, &module.ast);
    let entry = index.decl_by_span(target.name_span)?;
    format_entry(model, &index, module.source_id, entry)
}

/// Resolves an explicit declaration name under the cursor, especially a
/// particular overload or generic declaration whose name span is known.
pub fn resolve_declaration_at(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    offset: u32,
) -> Option<ResolvedDecl> {
    format_entry(model, index, source_id, index.decl_at(offset)?)
}

fn format_entry(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    entry: &DeclEntry<'_>,
) -> Option<ResolvedDecl> {
    let symbol = model
        .symbol_at(source_id, entry.name_span.start)
        .filter(|symbol| model.symbols().symbol(*symbol).name == entry.name);
    let source = model.sources().try_get(source_id)?.text();
    let mut signature = entry_signature(model, entry, symbol, source)?;
    signature.push_str(&format::overload_suffix(overload_total(index, entry)));
    Some(ResolvedDecl {
        source_id,
        name_span: entry.name_span,
        full_span: entry.full_span,
        signature,
    })
}

/// Resolves a module import specifier binding to the exported declaration.
pub fn resolve_import_binding(
    model: &SemanticModel,
    module_id: ModuleId,
    specifier: &str,
    name: &str,
) -> Option<ResolvedDecl> {
    let cache = ModuleIndexCache::new();
    resolve_import_binding_cached(model, &cache, module_id, specifier, name)
}

/// Cached variant of [`resolve_import_binding`].
pub fn resolve_import_binding_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    module_id: ModuleId,
    specifier: &str,
    name: &str,
) -> Option<ResolvedDecl> {
    let symbol = import_binding_symbol(model, module_id, specifier, name)?;
    resolve_symbol_cached(model, cache, symbol, None)
}

pub(crate) fn import_binding_symbol(
    model: &SemanticModel,
    module_id: ModuleId,
    specifier: &str,
    name: &str,
) -> Option<SymbolId> {
    let target = model.modules().resolve_specifier(module_id, specifier)?;
    let exports = model.symbols().module_exports(target)?;
    let export = exports.named.get(name)?;
    export.value.or(export.ty)
}

/// Determines the receiver type for both member lookup and completion.
/// Prefer the expression's flow type, falling back to a symbol (for example
/// a namespace receiver that did not need a separate type-checking step).
pub(crate) fn receiver_type(
    model: &SemanticModel,
    module: ModuleId,
    object: &Expr,
) -> Option<TypeId> {
    if let ExprKind::Ident(ident) = &object.kind {
        if let Some(symbol) = receiver_symbol(model, module, ident.span.start, &ident.name) {
            let info = model.symbols().symbol(symbol);
            if info.namespace_scope.is_some()
                && matches!(
                    info.kind,
                    SymbolKind::Interface | SymbolKind::TypeAlias | SymbolKind::TypeBlock
                )
            {
                if let Some(ty) = model.world().arena.find(&Type::Namespace(symbol)) {
                    return Some(ty);
                }
            }
        }
    }
    model
        .type_of_expr(module, object.id)
        .filter(|ty| usable_receiver_type(*ty))
        .or_else(|| {
            let ExprKind::Ident(ident) = &object.kind else {
                return None;
            };
            let symbol = receiver_symbol(model, module, ident.span.start, &ident.name)?;
            model
                .type_of_symbol(symbol)
                .filter(|ty| usable_receiver_type(*ty))
        })
}

pub(crate) fn usable_receiver_type(ty: TypeId) -> bool {
    !matches!(ty, TypeId::ERROR | TypeId::UNKNOWN)
}

pub(crate) fn receiver_symbol(
    model: &SemanticModel,
    module: ModuleId,
    offset: u32,
    name: &str,
) -> Option<SymbolId> {
    let source_id = model.modules().module(module).source_id;
    model
        .symbol_at(source_id, offset)
        .filter(|symbol| model.symbols().symbol(*symbol).name == name)
        .or_else(|| {
            let scope = *model.analysis().module_scopes.get(&module)?;
            model
                .symbols()
                .lookup_value(scope, name)
                .or_else(|| model.symbols().lookup_type(scope, name))
        })
}

fn receiver_candidates(
    model: &SemanticModel,
    module: ModuleId,
    object: &Expr,
) -> Vec<(SymbolId, bool)> {
    let mut out = Vec::new();
    if let Some(ty) = receiver_type(model, module, object) {
        collect_type_owners(model, ty, &mut out, 0);
    }
    out
}

fn collect_type_owners(
    model: &SemanticModel,
    ty: TypeId,
    out: &mut Vec<(SymbolId, bool)>,
    depth: u32,
) {
    if depth > 8 {
        return;
    }
    match model.types().get(ty) {
        Type::Nominal { symbol, .. } => push_candidate(out, *symbol, false),
        Type::ConstructorOf(symbol) | Type::Namespace(symbol) => push_candidate(out, *symbol, true),
        Type::Union(items) | Type::Intersection(items) => {
            for item in items {
                collect_type_owners(model, *item, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn push_candidate(out: &mut Vec<(SymbolId, bool)>, symbol: SymbolId, is_static: bool) {
    if !out.iter().any(|(existing, _)| *existing == symbol) {
        out.push((symbol, is_static));
    }
}

/// Returns the identifier-like word around `offset` in `text`.
pub fn cursor_word(text: &str, offset: u32) -> &str {
    let word = word_bytes(text, offset);
    &text[word.start as usize..word.end as usize]
}

pub(crate) fn word_bytes(text: &str, offset: u32) -> Range<u32> {
    let cursor = (offset as usize).min(text.len());
    if !text.is_char_boundary(cursor) {
        let boundary = text.floor_char_boundary(cursor) as u32;
        return boundary..boundary;
    }
    let start = text[..cursor]
        .rmatch_indices(|ch: char| !is_cursor_word_char(ch))
        .next()
        .map_or(0, |(index, ch)| index + ch.len());
    let end = text[cursor..]
        .find(|ch: char| !is_cursor_word_char(ch))
        .map_or(text.len(), |index| cursor + index);
    start as u32..end as u32
}

fn is_cursor_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}

pub(super) fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}

/// Resolves the symbol at `offset`, discarding results whose name does not
/// match the identifier under the cursor.
///
/// Some semantic spans (e.g. a qualified type) cover more than one
/// identifier. Match the spelling unless this is an actual import binding.
pub fn symbol_at_checked(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    text: &str,
    offset: u32,
) -> Option<SymbolId> {
    let bytes = word_bytes(text, offset);
    if bytes.contains(&offset) {
        let span = Span::new(source_id, bytes.start, bytes.end);
        if let Some(&symbol) = model.analysis().span_refs.get(&span) {
            return Some(symbol);
        }
    }
    let symbol = model.symbol_at(source_id, offset)?;
    let name = model.symbols().symbol(symbol).name.as_str();
    let word = &text[bytes.start as usize..bytes.end as usize];
    if word.is_empty() || word == name {
        return Some(symbol);
    }
    if let Some(scope) = model
        .analysis()
        .module_for_source(source_id)
        .and_then(|module| model.analysis().module_scopes.get(&module))
    {
        let symbols = model.symbols();
        if [
            symbols.lookup_value(*scope, word),
            symbols.lookup_type(*scope, word),
        ]
        .contains(&Some(symbol))
        {
            return Some(symbol);
        }
    }
    let aliased = index.imports.iter().any(|site| {
        site.specifier.name.name == name
            && site
                .specifier
                .alias
                .as_ref()
                .is_some_and(|alias| alias.name == word)
    });
    aliased.then_some(symbol)
}
