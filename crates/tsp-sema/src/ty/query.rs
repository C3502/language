//! Canonical, read-only traversal of nominal member declarations.
//!
//! All consumers that need to walk a nominal type use this module so that
//! inheritance order, generic substitution, and recursion limits stay
//! consistent.

use std::collections::HashSet;

use tsp_syntax::ast::AccessModifier;

use super::{MemberSig, NominalRegistry, Type, TypeArena, TypeId};
use crate::flow::type_param_subst;
use crate::SymbolId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberFilter {
    Instance,
    Static,
    All,
    Receiver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberType {
    Raw,
    Read,
}

#[derive(Clone, Copy, Debug)]
pub struct MemberQuery {
    pub filter: MemberFilter,
    pub include_private: bool,
    pub ty: MemberType,
}

impl MemberQuery {
    pub const INSTANCE_PUBLIC_RAW: Self = Self {
        filter: MemberFilter::Instance,
        include_private: false,
        ty: MemberType::Raw,
    };

    pub const ALL_READ: Self = Self {
        filter: MemberFilter::All,
        include_private: true,
        ty: MemberType::Read,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct NominalMember<'a> {
    pub owner: SymbolId,
    pub name: &'a str,
    pub signature: &'a MemberSig,
    pub ty: TypeId,
    pub is_static: bool,
}

/// Visits declared members in receiver-first, declaration-order inheritance
/// order. A name is deliberately not deduplicated here; callers choose the
/// shadowing policy appropriate to their projection.
pub fn visit_members(
    arena: &TypeArena,
    registry: &NominalRegistry,
    ty: TypeId,
    query: MemberQuery,
    mut visit: impl FnMut(NominalMember<'_>) -> bool,
) {
    let mut walker = Walker {
        arena,
        registry,
        query,
        seen: HashSet::new(),
    };
    walker.visit_type(ty, 0, &mut visit);
}

/// Returns `owner` followed by its transitive nominal base classes and
/// implemented/extended interfaces in deterministic, cycle-safe order.
///
/// The traversal matches [`visit_members`]: receiver first, then
/// `NominalRegistry::supertypes` in declaration order (base class before
/// implemented interfaces for classes, declared `extends` order for
/// interfaces). Revisiting a type is suppressed, so cyclic declarations
/// terminate.
pub fn nominal_hierarchy(
    arena: &TypeArena,
    registry: &NominalRegistry,
    owner: SymbolId,
) -> Vec<SymbolId> {
    let mut hierarchy = Vec::new();
    let mut seen = HashSet::new();
    visit_nominal_hierarchy(arena, registry, owner, &mut hierarchy, &mut seen);
    hierarchy
}

fn visit_nominal_hierarchy(
    arena: &TypeArena,
    registry: &NominalRegistry,
    owner: SymbolId,
    hierarchy: &mut Vec<SymbolId>,
    seen: &mut HashSet<SymbolId>,
) {
    if !seen.insert(owner) {
        return;
    }
    hierarchy.push(owner);
    for super_ty in registry.supertypes(owner) {
        if let Type::Nominal { symbol, .. } = arena.get(super_ty) {
            visit_nominal_hierarchy(arena, registry, *symbol, hierarchy, seen);
        }
    }
}

struct Walker<'a> {
    arena: &'a TypeArena,
    registry: &'a NominalRegistry,
    query: MemberQuery,
    seen: HashSet<TypeId>,
}

impl Walker<'_> {
    fn visit_type(
        &mut self,
        ty: TypeId,
        depth: u32,
        visit: &mut impl FnMut(NominalMember<'_>) -> bool,
    ) {
        if depth > 64 || !self.seen.insert(ty) {
            return;
        }
        match self.arena.get(ty) {
            Type::Nominal { symbol, args } => {
                self.visit_nominal(*symbol, args, depth, visit);
            }
            Type::ConstructorOf(symbol) => self.visit_static(*symbol, depth, visit),
            Type::Union(members) | Type::Intersection(members) => {
                for &member in members {
                    self.visit_type(member, depth + 1, visit);
                }
            }
            _ => {}
        }
    }

    fn visit_nominal(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        depth: u32,
        visit: &mut impl FnMut(NominalMember<'_>) -> bool,
    ) {
        let subst = type_param_subst(self.registry, symbol, args);
        if let Some(info) = self.registry.class(symbol) {
            self.visit_declared(symbol, &info.members, &subst, false, visit);
            for super_ty in self.registry.supertypes(symbol) {
                self.visit_type(
                    self.arena.substitute_lookup(super_ty, &subst),
                    depth + 1,
                    visit,
                );
            }
        } else if let Some(info) = self.registry.interface(symbol) {
            self.visit_declared(symbol, &info.members, &subst, false, visit);
            for super_ty in &info.extends {
                self.visit_type(
                    self.arena.substitute_lookup(*super_ty, &subst),
                    depth + 1,
                    visit,
                );
            }
        } else if let Some(info) = self.registry.effect(symbol) {
            // Effect capabilities are member sets: an `@Inject` handle exposes
            // one operation per declared member, including inherited ones.
            self.visit_declared(symbol, &info.members, &subst, false, visit);
            for super_ty in &info.extends {
                self.visit_type(
                    self.arena.substitute_lookup(*super_ty, &subst),
                    depth + 1,
                    visit,
                );
            }
        }
    }

    fn visit_static(
        &mut self,
        symbol: SymbolId,
        depth: u32,
        visit: &mut impl FnMut(NominalMember<'_>) -> bool,
    ) {
        if depth > 64 {
            return;
        }
        let Some(class) = self.registry.class(symbol) else {
            return;
        };
        let subst = type_param_subst(self.registry, symbol, &[]);
        self.visit_declared(symbol, &class.members, &subst, true, visit);
        if let Some(base) = class.base_class {
            if let Type::Nominal {
                symbol: base_symbol,
                ..
            } = self.arena.get(base)
            {
                self.visit_static(*base_symbol, depth + 1, visit);
            }
        }
    }

    fn visit_declared(
        &self,
        owner: SymbolId,
        members: &std::collections::HashMap<String, MemberSig>,
        subst: &std::collections::HashMap<SymbolId, TypeId>,
        nominal_static: bool,
        visit: &mut impl FnMut(NominalMember<'_>) -> bool,
    ) {
        for (name, signature) in members {
            if signature.access == AccessModifier::Private && !self.query.include_private {
                continue;
            }
            let selected = match self.query.filter {
                MemberFilter::All => true,
                MemberFilter::Instance => !signature.is_static,
                MemberFilter::Static => signature.is_static,
                MemberFilter::Receiver => signature.is_static == nominal_static,
            };
            if !selected {
                continue;
            }
            let raw = match self.query.ty {
                MemberType::Raw => signature.ty,
                MemberType::Read => signature.read_ty.unwrap_or(signature.ty),
            };
            if !visit(NominalMember {
                owner,
                name,
                signature,
                ty: self.arena.substitute_lookup(raw, subst),
                is_static: signature.is_static,
            }) {
                return;
            }
        }
    }
}
