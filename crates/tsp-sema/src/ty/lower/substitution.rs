//! Generic type-parameter substitution and `infer` binder discovery.

use std::collections::HashMap;

use tsp_syntax::ast::{TypeKind, TypeMatchPattern, TypeNode};

use super::MAX_DEPTH;
use crate::ty::arena::{
    normalize_capabilities, CallableParam, CallableType, CapabilityKey, TupleElementType, Type,
    TypeArena, TypeId,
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
        _ => ty,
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
    let throws = substitute_inner(arena, callable.throws, subst, depth);
    let mut injects: Vec<CapabilityKey> = callable
        .injects
        .iter()
        .map(|key| CapabilityKey {
            ty: substitute_inner(arena, key.ty, subst, depth),
            tag: key.tag.clone(),
            operation: key.operation.clone(),
        })
        .collect();
    normalize_capabilities(&mut injects);
    CallableType {
        params,
        return_type,
        throws,
        injects,
        ..callable.clone()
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
        TypeKind::Function(function) => {
            for param in &function.type_params {
                if let Some(constraint) = &param.constraint {
                    collect_infer_nodes(constraint, out);
                }
                if let Some(default) = &param.default {
                    collect_infer_nodes(default, out);
                }
            }
            for param in &function.params {
                if let Some(ty) = &param.ty {
                    collect_infer_nodes(ty, out);
                }
            }
            collect_infer_nodes(&function.return_type, out);
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) | TypeKind::TypeQuery(_) => {}
    }
}
