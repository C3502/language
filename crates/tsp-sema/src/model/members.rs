//! Member-summary collection for [`super::SemanticModel`].
//!
//! Inputs are interned types. Classes, interfaces, enums, namespaces, and
//! unions of them produce a name-sorted [`super::MemberSummary`] map for
//! completion and hover queries, following inheritance and generic
//! substitution.

use std::collections::BTreeMap;

use tsp_syntax::ast::AccessModifier;

use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId};

use super::{MemberSummary, SemanticModel};

impl SemanticModel {
    /// Lists visible members of a class, interface, enum, namespace, or a
    /// union/intersection of those types, sorted by name.
    pub fn members_of_type(&self, ty: TypeId) -> Vec<MemberSummary> {
        let mut members = BTreeMap::new();
        self.collect_members(ty, &mut members, 0);
        members.into_values().collect()
    }

    fn collect_members(&self, ty: TypeId, out: &mut BTreeMap<String, MemberSummary>, depth: u32) {
        if depth > 24 {
            return;
        }
        let arena = &self.world.arena;
        let registry = &self.world.registry;
        match arena.get(ty) {
            Type::Nominal { symbol, args } => {
                let symbol = *symbol;
                let args = args.clone();
                if let Some(class) = registry.class(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, &args);
                    for (name, sig) in &class.members {
                        if sig.is_static || sig.access == AccessModifier::Private {
                            continue;
                        }
                        self.insert_member(
                            out,
                            name,
                            arena.substitute_lookup(sig.ty, &subst),
                            false,
                            sig.is_readonly(),
                        );
                    }
                    for super_ty in registry.supertypes(symbol) {
                        let super_ty = arena.substitute_lookup(super_ty, &subst);
                        self.collect_members(super_ty, out, depth + 1);
                    }
                } else if let Some(interface) = registry.interface(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, &args);
                    for (name, sig) in &interface.members {
                        if sig.is_static || sig.access == AccessModifier::Private {
                            continue;
                        }
                        self.insert_member(
                            out,
                            name,
                            arena.substitute_lookup(sig.ty, &subst),
                            false,
                            sig.is_readonly(),
                        );
                    }
                    for extends in &interface.extends {
                        let super_ty = arena.substitute_lookup(*extends, &subst);
                        self.collect_members(super_ty, out, depth + 1);
                    }
                } else if let Some(info) = registry.enumeration(symbol) {
                    for variant in &info.variants {
                        out.entry(variant.name.clone())
                            .or_insert_with(|| MemberSummary {
                                name: variant.name.clone(),
                                ty,
                                is_static: true,
                                is_readonly: true,
                                is_method: false,
                            });
                    }
                }
            }
            Type::ConstructorOf(symbol) => self.collect_static_members(*symbol, out, depth),
            Type::Namespace(symbol) => self.collect_namespace_members(*symbol, out),
            Type::Union(members) | Type::Intersection(members) => {
                for &member in members {
                    self.collect_members(member, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn insert_member(
        &self,
        out: &mut BTreeMap<String, MemberSummary>,
        name: &str,
        ty: TypeId,
        is_static: bool,
        is_readonly: bool,
    ) {
        out.entry(name.to_string())
            .or_insert_with(|| MemberSummary {
                name: name.to_string(),
                ty,
                is_static,
                is_readonly,
                is_method: crate::flow::is_callable_type(&self.world.arena, ty),
            });
    }

    fn collect_static_members(
        &self,
        symbol: SymbolId,
        out: &mut BTreeMap<String, MemberSummary>,
        depth: u32,
    ) {
        if depth > 24 {
            return;
        }
        let registry = &self.world.registry;
        let arena = &self.world.arena;
        let Some(class) = registry.class(symbol) else {
            return;
        };
        let subst = crate::flow::type_param_subst(registry, symbol, &[]);
        for (name, sig) in &class.members {
            if !sig.is_static || sig.access == AccessModifier::Private {
                continue;
            }
            let member_ty = arena.substitute_lookup(sig.ty, &subst);
            self.insert_member(out, name, member_ty, true, sig.is_readonly());
        }
        if let Some(base) = class.base_class {
            if let Type::Nominal {
                symbol: base_symbol,
                ..
            } = arena.get(base)
            {
                self.collect_static_members(*base_symbol, out, depth + 1);
            }
        }
    }

    fn collect_namespace_members(
        &self,
        symbol: SymbolId,
        out: &mut BTreeMap<String, MemberSummary>,
    ) {
        let Some(scope) = self.analysis.symbols.symbol(symbol).namespace_scope else {
            return;
        };
        let scope = self.analysis.symbols.scope(scope);
        for (name, &member) in &scope.value_bindings {
            let ty = self.type_of_symbol(member).unwrap_or(TypeId::UNKNOWN);
            self.insert_member(out, name, ty, true, true);
        }
        for (name, &member) in &scope.type_bindings {
            if out.contains_key(name) {
                continue;
            }
            let ty = self.type_of_symbol(member).unwrap_or(TypeId::UNKNOWN);
            self.insert_member(out, name, ty, true, true);
        }
    }
}
