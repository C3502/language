//! Member declaration search across classes, interfaces, enums, and supertypes.

use tsp_diagnostics::Span;
use tsp_sema::ty::Type;
use tsp_sema::{SemanticModel, SymbolId};
use tsp_syntax::ast::{ClassMember, InterfaceMember};

use super::{format, ResolvedDecl};
use crate::handlers::ast_index::{DeclKind, ModuleIndexCache};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum AccessMode {
    Read,
    Write,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn find_member_decl_cached(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    owner: SymbolId,
    name: &str,
    static_filter: Option<bool>,
    overload_index: Option<usize>,
    access_mode: AccessMode,
    visited: &mut Vec<SymbolId>,
) -> Option<ResolvedDecl> {
    if visited.contains(&owner) {
        return None;
    }
    visited.push(owner);
    let owner_symbol = model.symbols().symbol(owner);
    let module = model.modules().module(owner_symbol.module);
    let source = model.sources().try_get(module.source_id)?.text();
    let index = cache.get(module.source_id, &module.ast);
    let entry = index.decl_by_span(owner_symbol.decl_span)?;

    let direct = match entry.kind {
        DeclKind::Class(class) => find_class_member(
            model,
            class,
            owner,
            name,
            static_filter,
            overload_index,
            access_mode,
            source,
        ),
        DeclKind::Interface(interface) => {
            find_interface_member(interface, name, overload_index, source)
        }
        DeclKind::Enum(enumeration) => find_enum_member(enumeration, name, source),
        _ => None,
    };
    if let Some((name_span, full_span, signature)) = direct {
        return Some(ResolvedDecl {
            source_id: module.source_id,
            name_span,
            full_span,
            signature,
        });
    }
    for supertype in model.registry().supertypes(owner) {
        if let Type::Nominal { symbol, .. } = model.types().get(supertype) {
            if let Some(decl) = find_member_decl_cached(
                model,
                cache,
                *symbol,
                name,
                static_filter,
                overload_index,
                access_mode,
                visited,
            ) {
                return Some(decl);
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn find_class_member(
    model: &SemanticModel,
    class: &tsp_syntax::ast::ClassDeclaration,
    owner: SymbolId,
    name: &str,
    static_filter: Option<bool>,
    overload_index: Option<usize>,
    access_mode: AccessMode,
    source: &str,
) -> Option<(Span, Span, String)> {
    let owner_name = class.name.as_ref()?.name.as_str();
    let has_setter = class.members.iter().any(
        |member| matches!(member, ClassMember::Setter { name: setter, .. } if setter.name == name),
    );
    let mut methods: Vec<(&tsp_syntax::ast::Ident, Span, &ClassMember)> = Vec::new();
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
    if let Some(selected) = select_member(&methods, overload_index) {
        let (member_name, member_span, member) = selected;
        let total = methods.len();
        let signature = format::class_member_signature(owner_name, member, source, false, None)?;
        return Some((
            member_name.span,
            *member_span,
            format!("{signature}{}", format::overload_suffix(total)),
        ));
    }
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
            continue;
        }
        if access_mode == AccessMode::Read && matches!(member, ClassMember::Setter { .. }) {
            continue;
        }
        if access_mode == AccessMode::Write && matches!(member, ClassMember::Getter { .. }) {
            continue;
        }
        let is_readonly = match member {
            ClassMember::Field { is_readonly, .. } => *is_readonly,
            ClassMember::Getter { .. } => !has_setter,
            _ => false,
        };
        let fallback = model
            .registry()
            .member(owner, name)
            .map(|sig| model.display_type(sig.ty));
        let signature = format::class_member_signature(
            owner_name,
            member,
            source,
            is_readonly,
            fallback.as_deref(),
        )?;
        return Some((member_name.span, member_span, signature));
    }
    None
}

fn find_interface_member(
    interface: &tsp_syntax::ast::InterfaceDeclaration,
    name: &str,
    overload_index: Option<usize>,
    source: &str,
) -> Option<(Span, Span, String)> {
    let owner_name = interface.name.name.as_str();
    let has_setter = interface.members.iter().any(|member| {
        matches!(member, InterfaceMember::Setter { name: setter, .. } if setter.name == name)
    });
    let mut methods: Vec<(&tsp_syntax::ast::Ident, Span, &InterfaceMember)> = Vec::new();
    for member in &interface.members {
        let Some((member_name, member_span)) = interface_member_head(member) else {
            continue;
        };
        if member_name.name == name && matches!(member, InterfaceMember::Method { .. }) {
            methods.push((member_name, member_span, member));
        }
    }
    if let Some((member_name, member_span, member)) = select_member(&methods, overload_index) {
        let total = methods.len();
        let signature = format::interface_member_signature(owner_name, member, source, false)?;
        return Some((
            member_name.span,
            *member_span,
            format!("{signature}{}", format::overload_suffix(total)),
        ));
    }
    for member in &interface.members {
        let Some((member_name, member_span)) = interface_member_head(member) else {
            continue;
        };
        if member_name.name != name || matches!(member, InterfaceMember::Method { .. }) {
            continue;
        }
        let is_readonly = match member {
            InterfaceMember::Field { is_readonly, .. } => *is_readonly,
            InterfaceMember::Getter { .. } => !has_setter,
            _ => false,
        };
        let signature =
            format::interface_member_signature(owner_name, member, source, is_readonly)?;
        return Some((member_name.span, member_span, signature));
    }
    None
}

fn find_enum_member(
    enumeration: &tsp_syntax::ast::EnumDeclaration,
    name: &str,
    source: &str,
) -> Option<(Span, Span, String)> {
    let owner = enumeration.name.name.as_str();
    match &enumeration.body {
        tsp_syntax::ast::EnumBody::Constant(members) => {
            let member = members.iter().find(|member| member.name.name == name)?;
            let signature = format::enum_member_signature(
                owner,
                crate::handlers::ast_index::EnumMemberRef::Constant(member),
                source,
            );
            Some((member.name.span, member.span, signature))
        }
        tsp_syntax::ast::EnumBody::Tagged(members) => {
            let member = members.iter().find(|member| member.name.name == name)?;
            let signature = format::enum_member_signature(
                owner,
                crate::handlers::ast_index::EnumMemberRef::Tagged(member),
                source,
            );
            Some((member.name.span, member.span, signature))
        }
    }
}

pub(super) fn class_member_head(
    member: &ClassMember,
) -> Option<(&tsp_syntax::ast::Ident, Span, bool)> {
    match member {
        ClassMember::Field {
            name,
            span,
            is_static,
            ..
        }
        | ClassMember::Method {
            name,
            span,
            is_static,
            ..
        }
        | ClassMember::Getter {
            name,
            span,
            is_static,
            ..
        }
        | ClassMember::Setter {
            name,
            span,
            is_static,
            ..
        } => Some((name, *span, *is_static)),
        ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => None,
    }
}

pub(super) fn interface_member_head(
    member: &InterfaceMember,
) -> Option<(&tsp_syntax::ast::Ident, Span)> {
    match member {
        InterfaceMember::Field { name, span, .. }
        | InterfaceMember::Method { name, span, .. }
        | InterfaceMember::Getter { name, span, .. }
        | InterfaceMember::Setter { name, span, .. } => Some((name, *span)),
        InterfaceMember::CallSignature { .. } | InterfaceMember::ConstructSignature { .. } => None,
    }
}

pub(super) fn select_member<'a, T>(
    methods: &'a [(&'a tsp_syntax::ast::Ident, Span, T)],
    overload_index: Option<usize>,
) -> Option<&'a (&'a tsp_syntax::ast::Ident, Span, T)> {
    if methods.is_empty() {
        return None;
    }
    let index = overload_index.unwrap_or(0).min(methods.len() - 1);
    Some(&methods[index])
}
