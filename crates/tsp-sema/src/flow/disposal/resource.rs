//! Disposable protocol conformance for `using` / `await using` resources.
//!
//! Inputs are the inferred initializer type and the syntactic form of the
//! declaration. This module checks that every non-nullish member exposes a
//! callable `dispose()` method and that synchronous `using` is not paired with
//! a promise-returning disposer.

use tsp_syntax::ast::Expr;

use crate::symbol::SymbolId;
use crate::ty::{Type, TypeArena, TypeId};

use super::super::{non_nullish_members, type_param_subst};
use super::DisposalChecker;

impl DisposalChecker<'_, '_> {
    /// Rejects `await using` outside an async function or the module top level.
    pub(super) fn check_await_context(&mut self, is_await: bool, span: tsp_diagnostics::Span) {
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
    }

    pub(super) fn check_using(
        &mut self,
        is_await: bool,
        default: Option<&Expr>,
        span: tsp_diagnostics::Span,
    ) {
        self.check_await_context(is_await, span);
        let Some(default) = default else {
            let keyword = if is_await { "await using" } else { "using" };
            self.context.error(
                &mut *self.diagnostics,
                "E4023",
                format!("`{keyword}` declaration requires an initializer"),
                span,
                "missing resource initializer",
            );
            return;
        };
        let Some(ty) = self.context.expr_type(default) else {
            return;
        };
        if is_await {
            let mut members = Vec::new();
            awaited_members(self.context.arena(), ty, &mut members, 0);
            for member in members {
                self.check_resource_type(member, is_await, span);
            }
        } else {
            self.check_resource_type(ty, is_await, span);
        }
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
            let return_types = callable_return_types(arena, dispose_ty, 0);
            if return_types.is_empty() {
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
            }
            if is_await {
                continue;
            }
            if let Some(return_ty) = return_types
                .iter()
                .copied()
                .find(|return_ty| contains_promise(arena, *return_ty))
            {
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
        if depth > 64 {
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

/// Expands a (possibly unioned or promise-wrapped) `await using` initializer
/// type into the resource types that are actually disposed.
fn awaited_members(arena: &TypeArena, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    match arena.get(ty) {
        Type::Union(members) => {
            for &member in members {
                awaited_members(arena, member, out, depth + 1);
            }
        }
        Type::Nominal { symbol, args } if arena.well_known().is_promise(*symbol) => {
            let inner = args.first().copied().unwrap_or(TypeId::UNKNOWN);
            awaited_members(arena, inner, out, depth + 1);
        }
        _ => out.push(ty),
    }
}

/// Collects the return types of every callable member of `ty`.
fn callable_return_types(arena: &TypeArena, ty: TypeId, depth: u32) -> Vec<TypeId> {
    if depth > 32 {
        return Vec::new();
    }
    match arena.get(ty) {
        Type::Callable(callable) => vec![callable.return_type],
        Type::Union(members) => members
            .iter()
            .flat_map(|member| callable_return_types(arena, *member, depth + 1))
            .collect(),
        _ => Vec::new(),
    }
}

/// Returns whether a type is or directly contains a `Promise`.
fn contains_promise(arena: &TypeArena, ty: TypeId) -> bool {
    contains_promise_at(arena, ty, 0)
}

fn contains_promise_at(arena: &TypeArena, ty: TypeId, depth: u32) -> bool {
    if depth > 32 {
        return false;
    }
    match arena.get(ty) {
        Type::Nominal { symbol, .. } => arena.well_known().is_promise(*symbol),
        Type::Union(members) | Type::Intersection(members) => members
            .iter()
            .any(|member| contains_promise_at(arena, *member, depth + 1)),
        _ => false,
    }
}
