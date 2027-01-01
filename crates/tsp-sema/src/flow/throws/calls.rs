//! Recomputes recorded call throws from inferred contracts and callback
//! arguments after each inference round.

use std::collections::HashMap;

use tsp_syntax::ast::NodeId;

use crate::check::{CallArgument, ResolvedCall, TypeCheckResult};
use crate::symbol::SymbolId;
use crate::ty::{CallableType, Type, TypeArena, TypeId, TypeWorld};
use crate::ModuleNodeId;
use crate::NameAnalysis;

use super::infer::union_errors;

fn selected_signature(
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    module: crate::ModuleId,
    node: NodeId,
    resolved: &ResolvedCall,
) -> Option<TypeId> {
    match resolved {
        ResolvedCall::Function {
            symbol,
            overload_index,
        } => {
            let ty = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())?;
            select_overload(&world.arena, ty, *overload_index)
        }
        ResolvedCall::Method {
            owner,
            name,
            overload_index,
        } => world
            .registry
            .member(*owner, name)?
            .overloads
            .get(*overload_index)
            .map(|signature| signature.ty),
        ResolvedCall::Constructor {
            class_symbol,
            overload_index,
        } => {
            let constructor = world
                .registry
                .class(*class_symbol)?
                .constructors
                .get(*overload_index)?;
            Some(world.arena.intern(Type::Callable(constructor.clone())))
        }
        ResolvedCall::ConstructValue { targets } => {
            let _ = (module, node);
            // Each target is a constructor signature; union their throws below.
            let mut ids = Vec::new();
            for (class, index) in targets {
                if let Some(constructor) = world
                    .registry
                    .class(*class)
                    .and_then(|info| info.constructors.get(*index))
                {
                    let mut c = constructor.clone();
                    c.throws = constructor.throws;
                    ids.push(world.arena.intern(Type::Callable(c)));
                }
            }
            if ids.is_empty() {
                None
            } else {
                let mut all = Vec::new();
                for id in ids {
                    all.push(id);
                }
                Some(world.arena.intern(Type::OverloadSet(all)))
            }
        }
        ResolvedCall::OverloadValue { index } => {
            let callee_ty = checked
                .call_callee_types
                .get(&(module, node))
                .copied()
                .unwrap_or(TypeId::UNKNOWN);
            select_overload(&world.arena, callee_ty, *index)
        }
        ResolvedCall::CallableValue => checked.call_callee_types.get(&(module, node)).copied(),
        ResolvedCall::OperatorProtocol { .. } => None,
    }
}

fn select_overload(arena: &TypeArena, ty: TypeId, index: usize) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(_) if index == 0 => Some(ty),
        Type::OverloadSet(signatures) => signatures.get(index).copied(),
        _ => None,
    }
}

fn callable_throws_in(world: &mut TypeWorld, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    let kind = world.arena.get(ty).clone();
    match kind {
        Type::Callable(callable) => {
            if !matches!(
                callable.throws,
                TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN
            ) {
                out.push(callable.throws);
            }
        }
        Type::OverloadSet(items) | Type::Union(items) => {
            for item in items {
                callable_throws_in(world, item, out, depth + 1);
            }
        }
        Type::Intersection(items) => {
            for item in items {
                callable_throws_in(world, item, out, depth + 1);
            }
        }
        Type::Nominal { symbol, args } => {
            let Some(signatures) = world.registry.call_signatures(symbol) else {
                return;
            };
            let params: Vec<SymbolId> = world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
                .unwrap_or_default();
            let mut subst = HashMap::new();
            for (param, arg) in params.iter().zip(args.iter()) {
                subst.insert(*param, *arg);
            }
            let signatures = signatures.to_vec();
            for signature in signatures {
                let throws = crate::ty::substitute(&mut world.arena, signature.throws, &subst);
                if !matches!(throws, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
                    out.push(throws);
                }
            }
        }
        _ => {}
    }
}

/// Recomputes every recorded call's synchronous error union from the current
/// inferred declaration contracts and callback arguments.
pub(crate) fn refresh_call_throws(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) -> bool {
    let keys: Vec<ModuleNodeId> = checked.resolved_calls.keys().copied().collect();
    let mut changed = false;
    for key in keys {
        let Some(resolved) = checked.resolved_calls.get(&key).cloned() else {
            continue;
        };
        // `selected_signature` can intern temporary types for construct values.
        let Some(signature_ty) = selected_signature(world, checked, key.0, key.1, &resolved) else {
            continue;
        };
        let Some((throws, throws_params)) = signature_throws_and_params(world, signature_ty) else {
            continue;
        };
        let subst = checked
            .call_substitutions
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let base = crate::ty::substitute(&mut world.arena, throws, &subst);
        let mut errors = Vec::new();
        if !matches!(base, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            errors.push(base);
        }
        if !throws_params.is_empty() {
            if let Some(slots) = checked.call_argument_slots.get(&key).cloned() {
                for slot in slots {
                    if !throws_params.contains(&slot.param_index) {
                        continue;
                    }
                    let actual =
                        argument_callable_type(analysis, world, checked, key.0, slot.argument);
                    if let Some(actual) = actual {
                        callable_throws_in(world, actual, &mut errors, 0);
                    }
                }
            }
        }
        let next = union_errors(&mut world.arena, &errors);
        if next == TypeId::NEVER {
            if checked.call_throws.remove(&key).is_some() {
                changed = true;
            }
        } else if checked.call_throws.get(&key).copied() != Some(next) {
            checked.call_throws.insert(key, next);
            changed = true;
        }
    }
    changed
}

fn argument_callable_type(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
    module: crate::ModuleId,
    argument: CallArgument,
) -> Option<TypeId> {
    match argument {
        CallArgument::Expr(node) => {
            if let Some(symbol) = analysis.value_refs.get(&(module, node)) {
                if let Some(ty) = world.value_types.get(symbol) {
                    return Some(*ty);
                }
            }
            checked
                .expr_types
                .get(&(module, node))
                .copied()
                .or_else(|| {
                    checked
                        .expr_spans
                        .get(&(module, node))
                        .and_then(|span| checked.closure_types.get(span).copied())
                })
        }
        CallArgument::TrailingClosure(span) => checked.closure_types.get(&span).copied(),
    }
}

fn signature_throws_and_params(world: &mut TypeWorld, ty: TypeId) -> Option<(TypeId, Vec<usize>)> {
    match world.arena.get(ty).clone() {
        Type::Callable(callable) => Some((callable.throws, callable.throws_params)),
        Type::OverloadSet(signatures)
        | Type::Union(signatures)
        | Type::Intersection(signatures) => {
            let mut throws = Vec::new();
            let mut params = Vec::new();
            for signature in signatures {
                if let Some((member_throws, member_params)) =
                    signature_throws_and_params(world, signature)
                {
                    throws.push(member_throws);
                    params.extend(member_params);
                }
            }
            let throws = union_errors(&mut world.arena, &throws);
            params.sort_unstable();
            params.dedup();
            Some((throws, params))
        }
        Type::Nominal { symbol, args } => {
            let signatures = world.registry.call_signatures(symbol)?.to_vec();
            let type_params: Vec<SymbolId> = world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
                .unwrap_or_default();
            let mut subst = HashMap::new();
            for (param, arg) in type_params.iter().zip(args.iter()) {
                subst.insert(*param, *arg);
            }
            let mut throws = Vec::new();
            let mut params = Vec::new();
            for signature in signatures {
                let member_throws =
                    crate::ty::substitute(&mut world.arena, signature.throws, &subst);
                throws.push(member_throws);
                params.extend(signature.throws_params.iter().copied());
            }
            let throws = union_errors(&mut world.arena, &throws);
            params.sort_unstable();
            params.dedup();
            Some((throws, params))
        }
        _ => None,
    }
}

pub(super) fn arena_callable(arena: &TypeArena, ty: TypeId) -> Option<CallableType> {
    match arena.get(ty) {
        Type::Callable(callable) => Some(callable.clone()),
        _ => None,
    }
}
