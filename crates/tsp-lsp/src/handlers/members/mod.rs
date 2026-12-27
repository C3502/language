//! Resolves symbol references and member accesses to declaration targets.
//!
//! Member access (`receiver.member`) is not always name-resolved by the
//! semantic model, especially for instance members and inherited interface
//! methods. This module combines the semantic model's call resolution and
//! receiver types with syntax indexes over the declaring modules to locate the
//! exact member declaration and produce a TypeScript-style signature.

mod entry;
mod find;
mod target;

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::{ModuleId, ResolvedCall, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{Expr, ExprKind};

use crate::handlers::ast_index::{DeclKind, ModuleIndex, ModuleIndexCache};
use crate::handlers::format;
use entry::{overload_total, select_overload_entry};
use find::{find_member_decl_cached, AccessMode};

pub(crate) use entry::entry_signature;
pub use target::{resolve_member_target, ResolvedMemberTarget};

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
    if let Some(call) = index.call_at(offset) {
        if let Some(resolved) = model.resolved_call(module_id, call.call.id) {
            if let Some(decl) = resolve_call_cached(model, cache, resolved) {
                return Some(decl);
            }
        }
    }
    let site = index.member_at(offset)?;
    let property = site.property.name.as_str();
    let access_mode = if index.write_spans.contains(&site.property.span) {
        AccessMode::Write
    } else {
        AccessMode::Read
    };
    let module = model.modules().module(module_id);
    let source_id = module.source_id;
    for (owner, is_static) in receiver_candidates(model, module_id, source_id, site.object) {
        if access_mode == AccessMode::Write {
            if let Some(member) = model.symbols().lookup_member_in_namespace(owner, property) {
                let member_module = model
                    .modules()
                    .module(model.symbols().symbol(member).module);
                let member_index = cache.get(member_module.source_id, &member_module.ast);
                let is_getter = member_index
                    .decl_by_span(model.symbols().symbol(member).decl_span)
                    .is_some_and(|entry| {
                        matches!(
                            entry.kind,
                            DeclKind::ClassMember {
                                member: tsp_syntax::ast::ClassMember::Getter { .. },
                                ..
                            }
                        )
                    });
                if !is_getter {
                    if let Some(decl) = resolve_symbol_cached(model, cache, member, None) {
                        return Some(decl);
                    }
                }
            }
        } else if let Some(member) = model.symbols().lookup_member_in_namespace(owner, property) {
            let member_module = model
                .modules()
                .module(model.symbols().symbol(member).module);
            let member_index = cache.get(member_module.source_id, &member_module.ast);
            let is_setter = member_index
                .decl_by_span(model.symbols().symbol(member).decl_span)
                .is_some_and(|entry| {
                    matches!(
                        entry.kind,
                        DeclKind::ClassMember {
                            member: tsp_syntax::ast::ClassMember::Setter { .. },
                            ..
                        }
                    )
                });
            if !is_setter {
                if let Some(decl) = resolve_symbol_cached(model, cache, member, None) {
                    return Some(decl);
                }
            }
        }
        let mut visited = Vec::new();
        if let Some(decl) = find_member_decl_cached(
            model,
            cache,
            owner,
            property,
            Some(is_static),
            None,
            access_mode,
            &mut visited,
        ) {
            return Some(decl);
        }
    }
    None
}

/// Resolves an explicit declaration name under the cursor, especially a
/// particular overload or generic declaration whose name span is known.
pub fn resolve_declaration_at(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    offset: u32,
) -> Option<ResolvedDecl> {
    let entry = index.decl_at(offset)?;
    let symbol = model
        .symbol_at(source_id, entry.name_span.start)
        .filter(|symbol| model.symbols().symbol(*symbol).name == entry.name);
    let source = model.sources().try_get(source_id)?.text();
    let signature = entry_signature(model, entry, symbol, source)?;
    let overload_total = overload_total(index, entry);
    let mut signature = signature;
    signature.push_str(&format::overload_suffix(overload_total));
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
    let target = model.modules().resolve_specifier(module_id, specifier)?;
    let exports = model.symbols().module_exports(target)?;
    let export = exports.named.get(name)?;
    let symbol = export.value.or(export.ty)?;
    resolve_symbol_cached(model, cache, symbol, None)
}

fn resolve_call_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    resolved: &ResolvedCall,
) -> Option<ResolvedDecl> {
    match resolved {
        ResolvedCall::Function {
            symbol,
            overload_index,
        } => resolve_symbol_cached(model, cache, *symbol, Some(*overload_index)),
        ResolvedCall::Method {
            owner,
            name,
            overload_index,
        } => resolve_method_cached(model, cache, *owner, name, Some(*overload_index)),
        ResolvedCall::OperatorProtocol { protocol, method } => {
            let mut visited = Vec::new();
            find_member_decl_cached(
                model,
                cache,
                *protocol,
                method,
                None,
                Some(0),
                AccessMode::Read,
                &mut visited,
            )
        }
        ResolvedCall::Constructor { .. }
        | ResolvedCall::OverloadValue { .. }
        | ResolvedCall::ConstructValue { .. }
        | ResolvedCall::CallableValue => None,
    }
}

fn resolve_method_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    owner: SymbolId,
    name: &str,
    overload_index: Option<usize>,
) -> Option<ResolvedDecl> {
    if let Some(member) = model.symbols().lookup_member_in_namespace(owner, name) {
        if let Some(decl) = resolve_symbol_cached(model, cache, member, overload_index) {
            return Some(decl);
        }
    }
    let mut visited = Vec::new();
    find_member_decl_cached(
        model,
        cache,
        owner,
        name,
        None,
        overload_index,
        AccessMode::Read,
        &mut visited,
    )
}

/// Finds a class, interface, or enum member declaration on `owner` or any of
pub(super) fn receiver_candidates(
    model: &SemanticModel,
    module_id: ModuleId,
    source_id: SourceId,
    object: &Expr,
) -> Vec<(SymbolId, bool)> {
    let mut out = Vec::new();
    if let Some(ty) = model.type_of_expr(module_id, object.id) {
        collect_type_owners(model, ty, &mut out, 0);
    }
    if let ExprKind::Ident(ident) = &object.kind {
        let symbol = model
            .symbol_at(source_id, ident.span.start)
            .filter(|symbol| model.symbols().symbol(*symbol).name == ident.name)
            .or_else(|| lookup_module_binding(model, module_id, &ident.name));
        if let Some(symbol) = symbol {
            let kind = model.symbols().symbol(symbol).kind;
            match kind {
                SymbolKind::Class | SymbolKind::Enum | SymbolKind::Namespace => {
                    push_candidate(&mut out, symbol, true);
                }
                _ => {
                    if let Some(ty) = model.type_of_symbol(symbol) {
                        collect_type_owners(model, ty, &mut out, 0);
                    }
                }
            }
        }
    }
    out
}

fn lookup_module_binding(
    model: &SemanticModel,
    module_id: ModuleId,
    name: &str,
) -> Option<SymbolId> {
    let scope = model.analysis().module_scopes.get(&module_id).copied()?;
    model
        .symbols()
        .lookup_value(scope, name)
        .or_else(|| model.symbols().lookup_type(scope, name))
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
    let cursor = (offset as usize).min(text.len());
    if !text.is_char_boundary(cursor) {
        return "";
    }
    let mut start = cursor;
    let Some(before) = text.get(..cursor) else {
        return "";
    };
    for (index, ch) in before.char_indices().rev() {
        if !is_cursor_word_char(ch) {
            break;
        }
        start = index;
    }
    let mut end = cursor;
    let Some(after) = text.get(cursor..) else {
        return "";
    };
    for (index, ch) in after.char_indices() {
        if !is_cursor_word_char(ch) {
            break;
        }
        end = cursor + index + ch.len_utf8();
    }
    text.get(start..end).unwrap_or("")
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
/// Module-local `NodeId` maps can contain entries from other modules when a
/// name is unresolved; comparing the cursor word prevents a stale symbol from
/// another file from being reported as a local reference.
pub fn symbol_at_checked(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    source_id: SourceId,
    text: &str,
    offset: u32,
) -> Option<SymbolId> {
    let symbol = model.symbol_at(source_id, offset)?;
    let name = model.symbols().symbol(symbol).name.as_str();
    let word = cursor_word(text, offset);
    if word.is_empty() || word == name {
        return Some(symbol);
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
