//! Rewrites callable signatures with inferred `@Forward` parameter indices.

use crate::check::TypeCheckResult;
use crate::ty::{CallableType, Type, TypeArena, TypeId, TypeWorld};

use super::Target;

pub(super) fn add_inject_params(
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    target: Target,
    indices: &[usize],
) -> bool {
    match target {
        Target::Function {
            symbol,
            overload_index,
        } => {
            let Some(old) = world.value_types.get(&symbol).copied() else {
                return false;
            };
            let Some(new) = add_indices_to_overload(&mut world.arena, old, overload_index, indices)
            else {
                return false;
            };
            if new == old {
                return false;
            }
            world.value_types.insert(symbol, new);
            if checked.binding_types.contains_key(&symbol) {
                checked.binding_types.insert(symbol, new);
            }
            true
        }
        Target::Method {
            owner,
            name,
            overload_index,
        } => {
            let Some(old) = world
                .registry
                .member(owner, &name)
                .and_then(|member| member.overloads.get(overload_index))
                .map(|signature| signature.ty)
            else {
                return false;
            };
            let Some(new) = add_indices_to_callable(&mut world.arena, old, indices) else {
                return false;
            };
            world.registry.replace_method_overload(
                &mut world.arena,
                owner,
                &name,
                overload_index,
                new,
            )
        }
        Target::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .add_constructor_inject_params(owner, overload_index, indices),
    }
}

fn add_indices_to_overload(
    arena: &mut TypeArena,
    ty: TypeId,
    overload_index: usize,
    indices: &[usize],
) -> Option<TypeId> {
    match arena.get(ty).clone() {
        Type::Callable(callable) if overload_index == 0 => {
            Some(add_indices_to_callable_type(arena, callable, indices))
        }
        Type::OverloadSet(mut signatures) => {
            let signature = signatures.get(overload_index).copied()?;
            let replacement = add_indices_to_callable(arena, signature, indices)?;
            if replacement == signature {
                return Some(ty);
            }
            signatures[overload_index] = replacement;
            Some(arena.intern(Type::OverloadSet(signatures)))
        }
        _ => None,
    }
}

fn add_indices_to_callable(arena: &mut TypeArena, ty: TypeId, indices: &[usize]) -> Option<TypeId> {
    let Type::Callable(callable) = arena.get(ty).clone() else {
        return None;
    };
    Some(add_indices_to_callable_type(arena, callable, indices))
}

fn add_indices_to_callable_type(
    arena: &mut TypeArena,
    mut callable: CallableType,
    indices: &[usize],
) -> TypeId {
    callable.inject_params.extend(indices.iter().copied());
    callable.inject_params.sort_unstable();
    callable.inject_params.dedup();
    callable.throws_params.extend(indices.iter().copied());
    callable.throws_params.sort_unstable();
    callable.throws_params.dedup();
    arena.intern(Type::Callable(callable))
}
