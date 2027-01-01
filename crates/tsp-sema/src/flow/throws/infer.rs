//! Fixed-point inference of omitted `@Throws(...)` contracts.

use std::collections::HashMap;

use tsp_diagnostics::Span;

use crate::check::TypeCheckResult;
use crate::ty::{Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

use crate::ModuleNodeId;

use super::collect::{collect_targets, ThrowsTarget, ThrowsTargetInfo};
/// Effective `@Throws` contract of every declaration target after inference.
pub(crate) fn body_contracts(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> HashMap<Span, TypeId> {
    let mut out = HashMap::new();
    for target in collect_targets(analysis, world, checked) {
        if matches!(target.target, ThrowsTarget::Closure { .. }) {
            continue;
        }
        if let Some(throws) = target_throws(world, checked, &target.target) {
            out.insert(target.span, throws);
        }
    }
    out
}

pub(super) fn target_throws(
    world: &TypeWorld,
    checked: &TypeCheckResult,
    target: &ThrowsTarget,
) -> Option<TypeId> {
    match target {
        ThrowsTarget::Function {
            symbol,
            overload_index,
        } => {
            let ty = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())?;
            callable_throws_at(&world.arena, ty, *overload_index)
        }
        ThrowsTarget::Method {
            owner,
            name,
            overload_index,
        } => world
            .registry
            .member(*owner, name)?
            .overloads
            .get(*overload_index)
            .and_then(|signature| callable_throws_at(&world.arena, signature.ty, 0)),
        ThrowsTarget::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .class(*owner)?
            .constructors
            .get(*overload_index)
            .map(|constructor| constructor.throws),
        ThrowsTarget::Getter { owner, name } => {
            Some(world.registry.member(*owner, name)?.read_throws)
        }
        ThrowsTarget::Setter { owner, name } => {
            Some(world.registry.member(*owner, name)?.write_throws)
        }
        ThrowsTarget::Closure { .. } => None,
    }
}

pub(super) fn callable_throws_at(arena: &TypeArena, ty: TypeId, index: usize) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(callable) if index == 0 => Some(callable.throws),
        Type::OverloadSet(signatures) => {
            let signature = *signatures.get(index)?;
            match arena.get(signature) {
                Type::Callable(callable) => Some(callable.throws),
                _ => None,
            }
        }
        _ => None,
    }
}

fn replace_callable_throws(
    arena: &mut TypeArena,
    ty: TypeId,
    index: usize,
    throws: TypeId,
) -> Option<TypeId> {
    match arena.get(ty).clone() {
        Type::Callable(mut callable) if index == 0 => {
            if callable.throws == throws {
                return None;
            }
            callable.throws = throws;
            Some(arena.intern(Type::Callable(callable)))
        }
        Type::OverloadSet(mut signatures) => {
            let old = *signatures.get(index)?;
            let new = replace_callable_throws(arena, old, 0, throws)?;
            signatures[index] = new;
            Some(arena.intern(Type::OverloadSet(signatures)))
        }
        _ => None,
    }
}

fn update_target(
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    target: &ThrowsTarget,
    throws: TypeId,
) -> bool {
    match target {
        ThrowsTarget::Function {
            symbol,
            overload_index,
        } => {
            let Some(old_ty) = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())
            else {
                return false;
            };
            let Some(new_ty) =
                replace_callable_throws(&mut world.arena, old_ty, *overload_index, throws)
            else {
                return false;
            };
            world.value_types.insert(*symbol, new_ty);
            if checked.binding_types.contains_key(symbol) {
                checked.binding_types.insert(*symbol, new_ty);
            }
            true
        }
        ThrowsTarget::Method {
            owner,
            name,
            overload_index,
        } => {
            let Some(old_ty) = world
                .registry
                .member(*owner, name)
                .and_then(|member| member.overloads.get(*overload_index))
                .map(|signature| signature.ty)
            else {
                return false;
            };
            let Some(new_ty) = replace_callable_throws(&mut world.arena, old_ty, 0, throws) else {
                return false;
            };
            world.registry.replace_method_overload(
                &mut world.arena,
                *owner,
                name,
                *overload_index,
                new_ty,
            )
        }
        ThrowsTarget::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .replace_constructor_throws(*owner, *overload_index, throws),
        ThrowsTarget::Getter { owner, name } => world
            .registry
            .replace_accessor_throws(*owner, name, true, throws),
        ThrowsTarget::Setter { owner, name } => world
            .registry
            .replace_accessor_throws(*owner, name, false, throws),
        ThrowsTarget::Closure { span } => {
            let Some(old_ty) = checked.closure_types.get(span).copied() else {
                return false;
            };
            let Some(new_ty) = replace_callable_throws(&mut world.arena, old_ty, 0, throws) else {
                return false;
            };
            checked.closure_types.insert(*span, new_ty);
            // Keep expression types in sync so callback forwarding and
            // immediate invocation observe the updated callable signature.
            let keys: Vec<ModuleNodeId> = checked
                .expr_spans
                .iter()
                .filter(|(key, expr_span)| {
                    **expr_span == *span && checked.expr_types.get(key).copied() == Some(old_ty)
                })
                .map(|(key, _)| *key)
                .collect();
            for key in keys {
                checked.expr_types.insert(key, new_ty);
            }
            true
        }
    }
}

pub(super) fn union_errors(arena: &mut TypeArena, members: &[TypeId]) -> TypeId {
    let mut members: Vec<TypeId> = members
        .iter()
        .copied()
        .filter(|ty| !matches!(*ty, TypeId::NEVER | TypeId::ERROR))
        .collect();
    members.sort_unstable();
    members.dedup();
    match members.as_slice() {
        [] => TypeId::NEVER,
        [only] => *only,
        _ => arena.union(&members),
    }
}

/// Infers omitted `@Throws(...)` contracts to a fixed point using supplied
/// body results, then refreshes call throws after each round.
pub(crate) fn apply_round(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    targets: &[ThrowsTargetInfo],
    throw_bodies: &HashMap<Span, Vec<TypeId>>,
) -> bool {
    let _ = analysis;
    let mut changed = false;
    for target in targets {
        if !target.infer {
            continue;
        }
        let mut members = throw_bodies.get(&target.span).cloned().unwrap_or_default();
        let mut has_body = !members.is_empty() || throw_bodies.contains_key(&target.span);
        for span in &target.extra_body_spans {
            if let Some(extra) = throw_bodies.get(span) {
                has_body = true;
                members.extend(extra.iter().copied());
            }
        }
        if matches!(target.target, ThrowsTarget::Closure { .. }) {
            if !has_body {
                continue;
            }
        } else if !has_body {
            continue;
        }
        let inferred = union_errors(&mut world.arena, &members);
        changed |= update_target(world, checked, &target.target, inferred);
    }
    changed
}

/// Final map of inferred throws for declarations that omitted `@Throws`.
pub(crate) fn inferred_throws(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    targets: &[ThrowsTargetInfo],
) -> HashMap<Span, TypeId> {
    let mut out = HashMap::new();
    for target in targets {
        if !target.infer {
            continue;
        }
        if let Some(throws) = target_throws(world, checked, &target.target) {
            out.insert(target.span, throws);
        }
    }
    let _ = (analysis, &mut world.arena);
    out
}
