//! Shared selectors for named class and interface members.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{ClassMember, InterfaceMember};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum AccessMode {
    Read,
    Write,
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
