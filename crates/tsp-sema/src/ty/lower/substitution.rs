//! Generic type-parameter substitution and `infer` binder discovery.

use std::collections::HashMap;

use tsp_syntax::ast::{TypeKind, TypeMatchPattern, TypeNode};

use super::MAX_DEPTH;
use crate::ty::arena::{
    normalize_capabilities, CallableParam, CallableType, CapabilityKey, EffectRow,
    TupleElementType, Type, TypeArena, TypeId,
};
use crate::SymbolId;

/// Substitutes type parameters recursively while preserving interning.
pub fn substitute(arena: &mut TypeArena, ty: TypeId, subst: &HashMap<SymbolId, TypeId>) -> TypeId {
    if subst.is_empty() {
        ty
    } else {
        substitute_inner(arena, ty, subst, 0)
    }
}

fn substitute_inner(
    arena: &mut TypeArena,
    ty: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> TypeId {
    if depth >= MAX_DEPTH {
        return TypeId::UNKNOWN;
    }
    match arena.get(ty).clone() {
        Type::TypeParam { symbol, .. } => subst.get(&symbol).copied().unwrap_or(ty),
        Type::Nominal { symbol, args } => {
            let m = args
                .iter()
                .map(|a| substitute_inner(arena, *a, subst, depth + 1))
                .collect();
            arena.nominal(symbol, m)
        }
        Type::Tuple {
            is_readonly,
            elements,
        } => {
            let el = elements
                .into_iter()
                .map(|e| TupleElementType {
                    ty: substitute_inner(arena, e.ty, subst, depth + 1),
                    ..e
                })
                .collect();
            arena.intern(Type::Tuple {
                is_readonly,
                elements: el,
            })
        }
        Type::Union(ms) => {
            let m: Vec<_> = ms
                .iter()
                .map(|x| substitute_inner(arena, *x, subst, depth + 1))
                .collect();
            arena.union(&m)
        }
        Type::Intersection(ms) => {
            let m: Vec<_> = ms
                .iter()
                .map(|x| substitute_inner(arena, *x, subst, depth + 1))
                .collect();
            arena.intersection(&m)
        }
        Type::Callable(c) => {
            let m = substitute_callable_inner(arena, &c, subst, depth + 1);
            arena.intern(Type::Callable(m))
        }
        Type::EffectRow(row) => {
            let mapped = substitute_effect_row_inner(arena, &row, subst, depth + 1);
            arena.effect_row(mapped)
        }
        _ => ty,
    }
}
/// Realizes the errors contributed by unresolved effect-row variables of a
/// callable after `subst` binds some or all of them to concrete rows. The
/// returned union contains `base` together with every `throws` reachable
/// through the row variables.
pub(crate) fn realize_row_throws(
    arena: &mut TypeArena,
    base: TypeId,
    row_vars: &[SymbolId],
    subst: &HashMap<SymbolId, TypeId>,
) -> TypeId {
    if row_vars.is_empty() || subst.is_empty() {
        return base;
    }
    let mut throws = vec![base];
    collect_row_throws(arena, row_vars, subst, &mut throws, 0);
    arena.union(&throws)
}

fn collect_row_throws(
    arena: &mut TypeArena,
    row_vars: &[SymbolId],
    subst: &HashMap<SymbolId, TypeId>,
    out: &mut Vec<TypeId>,
    depth: u32,
) {
    if depth > MAX_DEPTH {
        return;
    }
    for var in row_vars {
        let Some(mapped) = subst.get(var).copied() else {
            continue;
        };
        match arena.get(mapped).clone() {
            Type::EffectRow(row) => {
                out.push(row.throws);
                collect_row_throws(arena, &row.row_vars, subst, out, depth + 1);
            }
            Type::TypeParam { symbol, .. } => {
                // A row variable bound to another unresolved row variable:
                // follow the chain if the substitution continues.
                if let Some(next) = subst.get(&symbol).copied() {
                    if let Type::EffectRow(row) = arena.get(next).clone() {
                        out.push(row.throws);
                        collect_row_throws(arena, &row.row_vars, subst, out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn substitute_callable(
    arena: &mut TypeArena,
    callable: &CallableType,
    subst: &HashMap<SymbolId, TypeId>,
) -> CallableType {
    substitute_callable_inner(arena, callable, subst, 0)
}
fn substitute_callable_inner(
    arena: &mut TypeArena,
    callable: &CallableType,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> CallableType {
    let params = callable
        .params
        .iter()
        .map(|p| CallableParam {
            ty: substitute_inner(arena, p.ty, subst, depth),
            ..p.clone()
        })
        .collect();
    let return_type = substitute_inner(arena, callable.return_type, subst, depth);
    let mut throws = substitute_inner(arena, callable.throws, subst, depth);
    let mut injects: Vec<CapabilityKey> = callable
        .injects
        .iter()
        .map(|key| CapabilityKey {
            ty: substitute_inner(arena, key.ty, subst, depth),
            tag: key.tag.clone(),
            operation: key.operation.clone(),
        })
        .collect();
    let mut with_row_vars = Vec::with_capacity(callable.with_row_vars.len());
    for var in &callable.with_row_vars {
        match subst.get(var).copied() {
            Some(mapped) => match arena.get(mapped).clone() {
                Type::EffectRow(row) => {
                    throws = arena.union(&[throws, row.throws]);
                    injects.extend(row.injects);
                    with_row_vars.extend(row.row_vars);
                }
                Type::TypeParam { symbol, .. } => with_row_vars.push(symbol),
                _ => {}
            },
            None => with_row_vars.push(*var),
        }
    }
    normalize_capabilities(&mut injects);
    with_row_vars.sort_unstable();
    with_row_vars.dedup();
    // Errors carried by an instantiated effect row on a callable that returns
    // a `Promise` are promise rejections rather than synchronous throws.
    if callable.is_async || !callable.with_row_vars.is_empty() {
        if let Some(folded) = fold_row_throws_into_promise(arena, return_type, throws) {
            return CallableType {
                params,
                return_type: folded,
                throws: TypeId::NEVER,
                injects,
                with_row_vars,
                ..callable.clone()
            };
        }
    }
    CallableType {
        params,
        return_type,
        throws,
        injects,
        with_row_vars,
        ..callable.clone()
    }
}

/// Merges `throws` into the rejection argument of a `Promise<T, E>` return
/// type. Returns `None` when the return type is not a promise or the error
/// union is empty.
pub(crate) fn fold_row_throws_into_promise(
    arena: &mut TypeArena,
    return_type: TypeId,
    throws: TypeId,
) -> Option<TypeId> {
    if matches!(throws, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
        return None;
    }
    let Type::Nominal { symbol, args } = arena.get(return_type).clone() else {
        return None;
    };
    if !arena.well_known().is_promise(symbol) || args.len() < 2 {
        return None;
    }
    let merged = arena.union(&[args[1], throws]);
    let mut args = args;
    args[1] = merged;
    Some(arena.nominal(symbol, args))
}

/// Replaces effect-row variables inside one row and merges any concrete rows
/// substituted for them. The result is canonical.
fn substitute_effect_row_inner(
    arena: &mut TypeArena,
    row: &EffectRow,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> EffectRow {
    let mut throws = substitute_inner(arena, row.throws, subst, depth);
    let mut injects: Vec<CapabilityKey> = row
        .injects
        .iter()
        .map(|key| CapabilityKey {
            ty: substitute_inner(arena, key.ty, subst, depth),
            tag: key.tag.clone(),
            operation: key.operation.clone(),
        })
        .collect();
    let mut row_vars = Vec::with_capacity(row.row_vars.len());
    for var in &row.row_vars {
        match subst.get(var).copied() {
            Some(mapped) => match arena.get(mapped).clone() {
                Type::EffectRow(concrete) => {
                    throws = arena.union(&[throws, concrete.throws]);
                    injects.extend(concrete.injects);
                    row_vars.extend(concrete.row_vars);
                }
                Type::TypeParam { symbol, .. } => row_vars.push(symbol),
                _ => {}
            },
            None => row_vars.push(*var),
        }
    }
    row_vars.sort_unstable();
    row_vars.dedup();
    normalize_capabilities(&mut injects);
    EffectRow {
        throws,
        injects,
        row_vars,
    }
}

pub(super) fn collect_infer_nodes<'a>(ty: &'a TypeNode, out: &mut Vec<&'a TypeNode>) {
    match &ty.kind {
        TypeKind::Infer { constraint, .. } => {
            out.push(ty);
            if let Some(c) = constraint {
                collect_infer_nodes(c, out);
            }
        }
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            for c in [
                check.as_ref(),
                extends.as_ref(),
                true_type.as_ref(),
                false_type.as_ref(),
            ] {
                collect_infer_nodes(c, out);
            }
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for i in items {
                collect_infer_nodes(i, out);
            }
        }
        TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
            collect_infer_nodes(inner, out)
        }
        TypeKind::IndexedAccess { object, index } => {
            collect_infer_nodes(object, out);
            collect_infer_nodes(index, out);
        }
        TypeKind::Reference(r) => {
            for a in &r.type_args {
                collect_infer_nodes(a, out);
            }
            for a in &r.effect_args {
                collect_infer_nodes(a, out);
            }
        }
        TypeKind::Tuple(elements) => {
            for e in elements {
                collect_infer_nodes(&e.ty, out);
            }
        }
        TypeKind::Match(m) => {
            for arm in &m.arms {
                if let TypeMatchPattern::Type(p) = &arm.pattern {
                    collect_infer_nodes(p, out);
                }
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) | TypeKind::TypeQuery(_) => {}
    }
}
