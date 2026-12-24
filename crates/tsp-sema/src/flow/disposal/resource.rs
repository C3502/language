//! Disposable protocol conformance for `using` / `await using` resources.
//!
//! Inputs are the inferred initializer type and the syntactic form of the
//! declaration. This module checks that every non-nullish member exposes a
//! callable `dispose()` method and that synchronous `using` is not paired with
//! a promise-returning disposer.

use tsp_syntax::ast::Expr;

use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId};

use super::super::{callable_return_type, non_nullish_members, type_param_subst};
use super::DisposalChecker;

impl DisposalChecker<'_, '_> {
    pub(super) fn check_using(
        &mut self,
        is_await: bool,
        default: Option<&Expr>,
        span: tsp_diagnostics::Span,
    ) {
        if is_await && (self.in_trailing || !self.async_allowed) {
            self.context.error(
                &mut *self.diagnostics,
                "E4022",
                "`await using` is only allowed in an async function or at module top level"
                    .to_string(),
                span,
                "`await using` is not allowed in this synchronous context",
            );
        }
        let Some(default) = default else {
            return;
        };
        let Some(ty) = self.context.expr_type(default) else {
            return;
        };
        self.check_resource_type(ty, is_await, span);
    }

    pub(super) fn check_resource_type(
        &mut self,
        ty: TypeId,
        is_await: bool,
        span: tsp_diagnostics::Span,
    ) {
        let arena = self.context.arena();
        let members = non_nullish_members(arena, ty);
        for member in members {
            if matches!(
                member,
                TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER | TypeId::VOID
            ) {
                continue;
            }
            let display = self.context.display(member);
            let Some(dispose_ty) = self.lookup_member(member, "dispose", 0) else {
                let message = format!(
                    "type `{display}` does not implement `Disposable`: missing `dispose()` method"
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4020",
                    message,
                    span,
                    "this resource cannot be disposed",
                );
                continue;
            };
            let Some(return_ty) = callable_return_type(arena, dispose_ty) else {
                let message = format!(
                    "type `{display}` does not implement `Disposable`: `dispose` is not callable"
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4020",
                    message,
                    span,
                    "`dispose` must be a method",
                );
                continue;
            };
            if !is_await && contains_promise(arena, return_ty) {
                let message = format!(
                    "`{display}.dispose()` returns `{}`, which is asynchronous; use `await using` instead of `using`",
                    self.context.display(return_ty)
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4021",
                    message,
                    span,
                    "synchronous `using` cannot dispose an async resource",
                );
            }
        }
    }

    /// Resolves a member type through a nominal type's inheritance chain.
    pub(super) fn lookup_member(&self, ty: TypeId, name: &str, depth: u32) -> Option<TypeId> {
        if depth > 16 {
            return None;
        }
        let arena = self.context.arena();
        match arena.get(ty) {
            Type::Nominal { symbol, args } => {
                let symbol: SymbolId = *symbol;
                let args = args.clone();
                let subst = type_param_subst(self.context.registry(), symbol, &args);
                if let Some(member) = self.context.registry().member(symbol, name) {
                    return Some(arena.substitute_lookup(member.ty, &subst));
                }
                for super_type in self.context.registry().supertypes(symbol) {
                    let super_type = arena.substitute_lookup(super_type, &subst);
                    if let Some(found) = self.lookup_member(super_type, name, depth + 1) {
                        return Some(found);
                    }
                }
                None
            }
            Type::Intersection(members) | Type::Union(members) => members
                .iter()
                .find_map(|member| self.lookup_member(*member, name, depth + 1)),
            _ => None,
        }
    }
}

/// Returns whether a type is or directly contains a `Promise`.
fn contains_promise(arena: &crate::ty::TypeArena, ty: TypeId) -> bool {
    match arena.get(ty) {
        Type::Nominal { symbol, .. } => arena.well_known().is_promise(*symbol),
        Type::Union(members) | Type::Intersection(members) => members
            .iter()
            .any(|member| contains_promise(arena, *member)),
        _ => false,
    }
}
