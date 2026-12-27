//! Declaration identity shared by hover, definition and semantic tokens.
//! Keep resolving a member separate from formatting its signature.

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::ty::Type;
use tsp_sema::{ModuleId, ResolvedCall, SemanticModel, SymbolId};
use tsp_syntax::ast::{ClassDeclaration, ClassMember, InterfaceDeclaration, InterfaceMember};

use super::entry::select_overload_entry;
use super::find::{class_member_head, interface_member_head, select_member, AccessMode};
use super::receiver_candidates;
use crate::handlers::ast_index::{DeclKind, ModuleIndex, ModuleIndexCache};

/// Lightweight declaration identity returned by [`resolve_member_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedMemberTarget {
    pub source_id: SourceId,
    pub name_span: Span,
}

/// Resolves the member or callee under `offset` without building a signature.
pub fn resolve_member_target<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache,
    index: &ModuleIndex<'a>,
    module_id: ModuleId,
    offset: u32,
) -> Option<ResolvedMemberTarget> {
    if let Some(call) = index.call_at(offset) {
        if let Some(resolved) = model.resolved_call(module_id, call.call.id) {
            if let Some(target) = resolve_call_target(model, cache, resolved) {
                return Some(target);
            }
        }
    }
    if let Some(site) = index.pattern_member_at(offset) {
        let receiver = super::pattern_receiver_type(model, module_id, site.receiver)?;
        let member = model.member_of_type(receiver, &site.member.name)?;
        return resolve_symbol_target(model, cache, member.symbol, None);
    }
    let site = index.member_at(offset)?;
    let property = site.property.name.as_str();
    let access_mode = if index.write_spans.contains(&site.property.span) {
        AccessMode::Write
    } else {
        AccessMode::Read
    };
    for (owner, is_static) in receiver_candidates(model, module_id, site.object) {
        if is_static {
            let receiver = match model.types().find(&Type::Namespace(owner)) {
                Some(receiver) => Some(receiver),
                None => model.types().find(&Type::ConstructorOf(owner)),
            };
            if let Some(receiver) = receiver {
                if let Some(member) = model.member_of_type(receiver, property) {
                    if let Some(target) = resolve_symbol_target(model, cache, member.symbol, None) {
                        return Some(target);
                    }
                }
            }
        }
        // Enum variants are descriptor-backed static members. In particular,
        // a nominal enum value must never fall back to the enum declaration
        // namespace when resolving a member.
        let is_enum = model.registry().enumeration(owner).is_some();
        if !is_enum || is_static {
            if let Some(member) = model.symbols().lookup_member_in_namespace(owner, property) {
                let member_module = model
                    .modules()
                    .module(model.symbols().symbol(member).module);
                let member_index = cache.get(member_module.source_id, &member_module.ast);
                let is_accessor = member_index
                    .decl_by_span(model.symbols().symbol(member).decl_span)
                    .and_then(|entry| match entry.kind {
                        DeclKind::ClassMember { member, .. } => Some(member),
                        _ => None,
                    });
                let is_getter = matches!(is_accessor, Some(ClassMember::Getter { .. }));
                let is_setter = matches!(is_accessor, Some(ClassMember::Setter { .. }));
                if (access_mode == AccessMode::Write && !is_getter)
                    || (access_mode == AccessMode::Read && !is_setter)
                {
                    if let Some(target) = resolve_symbol_target(model, cache, member, None) {
                        return Some(target);
                    }
                }
            }
        }
        let mut visited = Vec::new();
        if let Some(target) = find_member_target_cached(
            model,
            cache,
            owner,
            property,
            Some(is_static),
            None,
            access_mode,
            &mut visited,
        ) {
            return Some(target);
        }
    }
    None
}

fn resolve_call_target(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    resolved: &ResolvedCall,
) -> Option<ResolvedMemberTarget> {
    match resolved {
        ResolvedCall::Function {
            symbol,
            overload_index,
        } => resolve_symbol_target(model, cache, *symbol, Some(*overload_index)),
        ResolvedCall::Method {
            owner,
            name,
            overload_index,
        } => resolve_method_target(model, cache, *owner, name, Some(*overload_index)),
        ResolvedCall::OperatorProtocol { protocol, method } => {
            let mut visited = Vec::new();
            find_member_target_cached(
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

fn resolve_method_target(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    owner: SymbolId,
    name: &str,
    overload_index: Option<usize>,
) -> Option<ResolvedMemberTarget> {
    if let Some(member) = model.symbols().lookup_member_in_namespace(owner, name) {
        if let Some(target) = resolve_symbol_target(model, cache, member, overload_index) {
            return Some(target);
        }
    }
    let mut visited = Vec::new();
    find_member_target_cached(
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

pub(crate) fn resolve_symbol_target(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
    overload_index: Option<usize>,
) -> Option<ResolvedMemberTarget> {
    let sym = model.symbols().symbol(symbol);
    let module = model.modules().module(sym.module);
    let index = cache.get(module.source_id, &module.ast);
    let base = index.decl_by_span(sym.decl_span)?;
    let entry = select_overload_entry(&index, base, overload_index);
    Some(ResolvedMemberTarget {
        source_id: module.source_id,
        name_span: entry.name_span,
    })
}

#[allow(clippy::too_many_arguments)]
fn find_member_target_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    owner: SymbolId,
    name: &str,
    static_filter: Option<bool>,
    overload_index: Option<usize>,
    access_mode: AccessMode,
    visited: &mut Vec<SymbolId>,
) -> Option<ResolvedMemberTarget> {
    if visited.contains(&owner) {
        return None;
    }
    visited.push(owner);
    let owner_symbol = model.symbols().symbol(owner);
    let module = model.modules().module(owner_symbol.module);
    let index = cache.get(module.source_id, &module.ast);
    let entry = index.decl_by_span(owner_symbol.decl_span)?;
    let direct = match &entry.kind {
        DeclKind::Class(class) => {
            class_member_target(class, name, static_filter, overload_index, access_mode)
        }
        DeclKind::Interface(interface) => interface_member_target(interface, name, overload_index),
        _ => None,
    };
    if let Some(name_span) = direct {
        return Some(ResolvedMemberTarget {
            source_id: module.source_id,
            name_span,
        });
    }
    for supertype in model.registry().supertypes(owner) {
        if let Type::Nominal { symbol, .. } = model.types().get(supertype) {
            if let Some(target) = find_member_target_cached(
                model,
                cache,
                *symbol,
                name,
                static_filter,
                overload_index,
                access_mode,
                visited,
            ) {
                return Some(target);
            }
        }
    }
    None
}

fn class_member_target(
    class: &ClassDeclaration,
    name: &str,
    static_filter: Option<bool>,
    overload_index: Option<usize>,
    access_mode: AccessMode,
) -> Option<Span> {
    let mut methods = Vec::new();
    for member in &class.members {
        let Some((member_name, member_span, is_static)) = class_member_head(member) else {
            continue;
        };
        if member_name.name != name {
            continue;
        }
        if static_filter.is_some_and(|want| want != is_static) {
            continue;
        }
        if matches!(member, ClassMember::Method { .. }) {
            methods.push((member_name, member_span, member));
        }
    }
    if let Some((member_name, _, _)) = select_member(&methods, overload_index) {
        return Some(member_name.span);
    }
    for member in &class.members {
        let Some((member_name, _, is_static)) = class_member_head(member) else {
            continue;
        };
        if member_name.name != name
            || static_filter.is_some_and(|want| want != is_static)
            || matches!(member, ClassMember::Method { .. })
        {
            continue;
        }
        if access_mode == AccessMode::Read && matches!(member, ClassMember::Setter { .. }) {
            continue;
        }
        if access_mode == AccessMode::Write && matches!(member, ClassMember::Getter { .. }) {
            continue;
        }
        return Some(member_name.span);
    }
    None
}

fn interface_member_target(
    interface: &InterfaceDeclaration,
    name: &str,
    overload_index: Option<usize>,
) -> Option<Span> {
    let mut methods = Vec::new();
    for member in &interface.members {
        let Some((member_name, member_span)) = interface_member_head(member) else {
            continue;
        };
        if member_name.name == name && matches!(member, InterfaceMember::Method { .. }) {
            methods.push((member_name, member_span, member));
        }
    }
    if let Some((member_name, _, _)) = select_member(&methods, overload_index) {
        return Some(member_name.span);
    }
    for member in &interface.members {
        let Some((member_name, _)) = interface_member_head(member) else {
            continue;
        };
        if member_name.name == name && !matches!(member, InterfaceMember::Method { .. }) {
            return Some(member_name.span);
        }
    }
    None
}
