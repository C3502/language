//! Validation of inferred/explicit throws against inherited member contracts.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{DiagnosticBag, Span};

use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId, TypeWorld};

use super::collect::{ThrowsTarget, ThrowsTargetInfo};
use super::infer::callable_throws_at;

/// Which accessor/method direction a throws target names.
///
/// Methods carry their overload index; getters and setters are distinct so an
/// inferred base setter is located as a setter rather than being confused with
/// (or missed because of) the base getter of the same property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemberKind {
    Method(usize),
    Getter,
    Setter,
}

pub(super) fn check_overrides(
    world: &mut TypeWorld,
    targets: &[ThrowsTargetInfo],
    inferred_spans: &HashSet<Span>,
    diagnostics: &mut DiagnosticBag,
) {
    for target in targets {
        let (owner, name, kind) = match &target.target {
            ThrowsTarget::Method {
                owner,
                name,
                overload_index,
            } => (*owner, name.clone(), MemberKind::Method(*overload_index)),
            ThrowsTarget::Getter { owner, name } => (*owner, name.clone(), MemberKind::Getter),
            ThrowsTarget::Setter { owner, name } => (*owner, name.clone(), MemberKind::Setter),
            _ => continue,
        };
        if world.registry.class(owner).is_none() && world.registry.interface(owner).is_none() {
            continue;
        }
        let Some(child) = world
            .registry
            .class(owner)
            .and_then(|info| info.members.get(&name))
            .or_else(|| {
                world
                    .registry
                    .interface(owner)
                    .and_then(|info| info.members.get(&name))
            })
            .cloned()
        else {
            continue;
        };
        let (child_read, child_write) = match kind {
            MemberKind::Method(index) => (
                child
                    .overloads
                    .get(index)
                    .and_then(|sig| callable_throws_at(&world.arena, sig.ty, 0)),
                None,
            ),
            MemberKind::Getter => (Some(child.read_throws), None),
            MemberKind::Setter => (None, Some(child.write_throws)),
        };
        let supertypes = indirect_supertypes(world, owner);
        let mut incompatible = false;
        for (ancestor, subst) in supertypes {
            let Some(parent) = world
                .registry
                .class(ancestor)
                .and_then(|info| info.members.get(&name))
                .or_else(|| {
                    world
                        .registry
                        .interface(ancestor)
                        .and_then(|info| info.members.get(&name))
                })
                .cloned()
            else {
                continue;
            };
            let parent_span = find_member_target_span(targets, ancestor, &name, kind);
            let parent_inferred = parent_span.is_some_and(|span| inferred_spans.contains(&span));
            if !target.infer && !parent_inferred {
                continue;
            }
            match kind {
                MemberKind::Method(index) => {
                    let Some(parent_sig) = parent.overloads.get(index) else {
                        continue;
                    };
                    let Some(parent_throws) = callable_throws_at(&world.arena, parent_sig.ty, 0)
                    else {
                        continue;
                    };
                    let parent_throws =
                        crate::ty::substitute(&mut world.arena, parent_throws, &subst);
                    if let Some(child_throws) = child_read {
                        if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                            incompatible = true;
                            break;
                        }
                    }
                }
                MemberKind::Setter => {
                    if let Some(child_throws) = child_write {
                        let parent_throws =
                            crate::ty::substitute(&mut world.arena, parent.write_throws, &subst);
                        if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                            incompatible = true;
                            break;
                        }
                    }
                }
                MemberKind::Getter => {
                    if let Some(child_throws) = child_read {
                        let parent_throws =
                            crate::ty::substitute(&mut world.arena, parent.read_throws, &subst);
                        if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                            incompatible = true;
                            break;
                        }
                    }
                }
            }
        }
        if incompatible {
            diagnostics.push(
                tsp_diagnostics::Diagnostic::error(format!(
                    "member `{name}` has inferred or declared throws that exceed its inherited contract"
                ))
                .with_code("E3014")
                .with_primary(target.span, "throws are not covered by the base or interface member"),
            );
        }
    }
}

fn find_member_target_span(
    targets: &[ThrowsTargetInfo],
    owner: SymbolId,
    name: &str,
    kind: MemberKind,
) -> Option<Span> {
    targets
        .iter()
        .find_map(|target| match (&target.target, kind) {
            (
                ThrowsTarget::Method {
                    owner: candidate_owner,
                    name: candidate_name,
                    overload_index,
                },
                MemberKind::Method(index),
            ) if *candidate_owner == owner
                && candidate_name == name
                && *overload_index == index =>
            {
                Some(target.span)
            }
            (
                ThrowsTarget::Getter {
                    owner: candidate_owner,
                    name: candidate_name,
                },
                MemberKind::Getter,
            ) if *candidate_owner == owner && candidate_name == name => Some(target.span),
            (
                ThrowsTarget::Setter {
                    owner: candidate_owner,
                    name: candidate_name,
                },
                MemberKind::Setter,
            ) if *candidate_owner == owner && candidate_name == name => Some(target.span),
            _ => None,
        })
}

fn indirect_supertypes(
    world: &mut TypeWorld,
    symbol: SymbolId,
) -> Vec<(SymbolId, HashMap<SymbolId, TypeId>)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(symbol);
    let root = world.registry.class(symbol).and_then(|info| {
        let _ = info;
        None::<TypeId>
    });
    let _ = root;
    let direct = supertype_ids(world, symbol);
    for (super_ty, subst) in direct {
        collect_supertype(world, super_ty, subst, &mut seen, &mut out, 0);
    }
    out
}

fn supertype_ids(
    world: &mut TypeWorld,
    symbol: SymbolId,
) -> Vec<(TypeId, HashMap<SymbolId, TypeId>)> {
    let supers = world.registry.supertypes(symbol);
    let params: Vec<SymbolId> = world
        .registry
        .class(symbol)
        .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        .or_else(|| {
            world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for super_ty in supers {
        let mut subst = HashMap::new();
        if let Type::Nominal { args, .. } = world.arena.get(super_ty).clone() {
            for (param, arg) in params.iter().zip(args) {
                subst.insert(*param, arg);
            }
        }
        let super_ty = crate::ty::substitute(&mut world.arena, super_ty, &subst);
        out.push((super_ty, subst));
    }
    out
}

fn collect_supertype(
    world: &mut TypeWorld,
    super_ty: TypeId,
    outer: HashMap<SymbolId, TypeId>,
    seen: &mut HashSet<SymbolId>,
    out: &mut Vec<(SymbolId, HashMap<SymbolId, TypeId>)>,
    depth: u32,
) {
    if depth > 32 {
        return;
    }
    let Type::Nominal { symbol, args } = world.arena.get(super_ty).clone() else {
        return;
    };
    if !seen.insert(symbol) {
        return;
    }
    let mut subst = outer.clone();
    let params: Vec<SymbolId> = world
        .registry
        .class(symbol)
        .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        .or_else(|| {
            world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        })
        .unwrap_or_default();
    for (param, arg) in params.iter().zip(args) {
        let arg = crate::ty::substitute(&mut world.arena, arg, &outer);
        subst.insert(*param, arg);
    }
    out.push((symbol, subst.clone()));
    for (next_ty, _) in supertype_ids(world, symbol) {
        let next_ty = crate::ty::substitute(&mut world.arena, next_ty, &subst);
        collect_supertype(world, next_ty, subst.clone(), seen, out, depth + 1);
    }
}
