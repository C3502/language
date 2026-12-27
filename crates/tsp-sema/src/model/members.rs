//! Shared semantic member descriptors for completion, lookup, and navigation.
//!
//! Inputs are interned receiver types. The descriptor keeps the declaration
//! symbol and owner alongside the resolved member type, so editor features do
//! not need to rediscover enum variants or discard declaration identity.

use std::collections::BTreeMap;

use tsp_syntax::ast::AccessModifier;

use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::{Type, TypeId};

use super::{MemberKind, MemberSummary, SemanticModel};

impl SemanticModel {
    /// Lists visible members of a class, interface, enum namespace, namespace,
    /// or a union/intersection of those types, sorted by name.
    ///
    /// A nominal enum value intentionally has no variants: enum variants are
    /// static members of the enum namespace and are not instance properties.
    pub fn members_of_type(&self, ty: TypeId) -> Vec<MemberSummary> {
        let mut members = BTreeMap::new();
        self.collect_members(ty, &mut members, 0);
        members.into_values().collect()
    }

    /// Resolves one named member with the same policy and descriptor metadata
    /// as [`Self::members_of_type`].
    pub fn member_of_type(&self, ty: TypeId, name: &str) -> Option<MemberSummary> {
        self.members_of_type(ty)
            .into_iter()
            .find(|member| member.name == name)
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
                        let member_ty = arena.substitute_lookup(sig.ty, &subst);
                        self.insert_nominal_member(
                            out,
                            symbol,
                            name,
                            member_ty,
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
                        let member_ty = arena.substitute_lookup(sig.ty, &subst);
                        self.insert_nominal_member(
                            out,
                            symbol,
                            name,
                            member_ty,
                            false,
                            sig.is_readonly(),
                        );
                    }
                    for extends in &interface.extends {
                        let super_ty = arena.substitute_lookup(*extends, &subst);
                        self.collect_members(super_ty, out, depth + 1);
                    }
                }
                // Enum variants are static members of `Type::Namespace(enum)`.
                // They deliberately do not appear on `Type::Nominal(enum)`.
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

    fn insert_nominal_member(
        &self,
        out: &mut BTreeMap<String, MemberSummary>,
        owner: SymbolId,
        name: &str,
        ty: TypeId,
        is_static: bool,
        is_readonly: bool,
    ) {
        if out.contains_key(name) {
            return;
        }
        let symbol = self
            .analysis
            .symbols
            .lookup_member_in_namespace(owner, name)
            .unwrap_or(owner);
        let is_method = crate::flow::is_callable_type(&self.world.arena, ty);
        out.insert(
            name.to_string(),
            MemberSummary {
                symbol,
                owner,
                name: name.to_string(),
                kind: if is_method {
                    MemberKind::Method
                } else {
                    MemberKind::Property
                },
                ty,
                is_static,
                is_readonly,
                is_method,
                declaration_span: self.analysis.symbols.symbol(symbol).decl_span,
                params: Vec::new(),
                constant_value: None,
            },
        );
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
            self.insert_nominal_member(out, symbol, name, member_ty, true, sig.is_readonly());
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
            self.insert_namespace_member(symbol, name, member, out);
        }
        for (name, &member) in &scope.type_bindings {
            if out.contains_key(name) {
                continue;
            }
            self.insert_namespace_member(symbol, name, member, out);
        }
    }

    fn insert_namespace_member(
        &self,
        owner: SymbolId,
        name: &str,
        symbol: SymbolId,
        out: &mut BTreeMap<String, MemberSummary>,
    ) {
        if out.contains_key(name) {
            return;
        }
        let info = self.analysis.symbols.symbol(symbol);
        let (kind, ty, params, constant_value) = if info.kind == SymbolKind::EnumMember {
            let Some(variant) = self.world.registry.enumeration(owner).and_then(|info| {
                info.variants
                    .iter()
                    .find(|variant| variant.symbol == symbol)
            }) else {
                return;
            };
            (
                MemberKind::EnumMember,
                self.enum_instance_type(owner),
                variant.params.clone(),
                variant.constant_value.clone(),
            )
        } else {
            let ty = self.type_of_symbol(symbol).unwrap_or(TypeId::UNKNOWN);
            let is_method = crate::flow::is_callable_type(&self.world.arena, ty);
            (
                if is_method {
                    MemberKind::Method
                } else {
                    MemberKind::Property
                },
                ty,
                Vec::new(),
                None,
            )
        };
        // Tagged variants are callable constructors even though their editor
        // kind remains `EnumMember` (rather than a method).  Preserve that
        // metadata for signature help and clients that inspect the descriptor.
        let is_method =
            kind == MemberKind::Method || (kind == MemberKind::EnumMember && !params.is_empty());
        out.insert(
            name.to_string(),
            MemberSummary {
                symbol,
                owner,
                name: name.to_string(),
                kind,
                ty,
                is_static: true,
                is_readonly: true,
                is_method,
                declaration_span: info.decl_span,
                params,
                constant_value,
            },
        );
    }

    fn enum_instance_type(&self, symbol: SymbolId) -> TypeId {
        let args = self
            .world
            .registry
            .type_params(symbol)
            .unwrap_or(&[])
            .iter()
            .map(|param| {
                param.default.unwrap_or_else(|| {
                    self.world
                        .arena
                        .find(&Type::TypeParam {
                            symbol: param.symbol,
                            name: param.name.clone(),
                        })
                        .unwrap_or(TypeId::UNKNOWN)
                })
            })
            .collect();
        self.world
            .arena
            .find(&Type::Nominal { symbol, args })
            .unwrap_or(TypeId::UNKNOWN)
    }
}
