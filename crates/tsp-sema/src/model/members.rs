//! Shared semantic member descriptors for completion, lookup, and navigation.
//!
//! Inputs are interned receiver types. The descriptor keeps the declaration
//! symbol and owner alongside the resolved member type, so editor features do
//! not need to rediscover enum variants or discard declaration identity.

use std::collections::BTreeMap;

use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::query::{nominal_hierarchy, visit_members, MemberQuery};
use crate::ty::{Type, TypeId};

use super::{MemberKind, MemberSummary, SemanticModel};

impl SemanticModel {
    /// Returns `owner` followed by its transitive base classes and
    /// implemented/extended interfaces in deterministic, cycle-safe order.
    ///
    /// This is the canonical nominal inheritance traversal for member and
    /// editor lookup; callers should not re-walk
    /// [`crate::ty::NominalRegistry::supertypes`] themselves.
    pub fn nominal_hierarchy(&self, owner: SymbolId) -> Vec<SymbolId> {
        nominal_hierarchy(&self.world.arena, &self.world.registry, owner)
    }

    /// Lists visible members of a class, interface, enum namespace, namespace,
    /// or a union/intersection of those types, sorted by name.
    ///
    /// A nominal enum value intentionally has no variants: enum variants are
    /// static members of the enum namespace and are not instance properties.
    pub fn members_of_type(&self, ty: TypeId) -> Vec<MemberSummary> {
        let mut members = BTreeMap::new();
        visit_members(
            &self.world.arena,
            &self.world.registry,
            ty,
            MemberQuery {
                filter: crate::ty::query::MemberFilter::Receiver,
                ..MemberQuery::INSTANCE_PUBLIC_RAW
            },
            |member| {
                self.insert_nominal_member(
                    &mut members,
                    member.owner,
                    member.name,
                    member.ty,
                    member.is_static,
                    member.signature.is_readonly(),
                );
                true
            },
        );
        match self.world.arena.get(ty) {
            Type::Namespace(symbol) => {
                self.collect_namespace_members(*symbol, &mut members);
            }
            // A class value (for example `Int`) also carries the value
            // exports of a same-named merged namespace (`Int.Int8`, ...).
            // Class members were already inserted above and win on conflicts;
            // only the namespace's value bindings are merged here so pure
            // interfaces and type aliases stay out of value positions.
            Type::ConstructorOf(symbol) => {
                self.collect_merged_namespace_value_members(*symbol, &mut members);
            }
            _ => {}
        }
        members.into_values().collect()
    }

    /// Resolves one named member with the same policy and descriptor metadata
    /// as [`Self::members_of_type`].
    pub fn member_of_type(&self, ty: TypeId, name: &str) -> Option<MemberSummary> {
        self.members_of_type(ty)
            .into_iter()
            .find(|member| member.name == name)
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

    fn collect_merged_namespace_value_members(
        &self,
        symbol: SymbolId,
        out: &mut BTreeMap<String, MemberSummary>,
    ) {
        let Some(scope) = self.analysis.symbols.symbol(symbol).namespace_scope else {
            return;
        };
        let scope = self.analysis.symbols.scope(scope);
        for (name, &member) in &scope.value_bindings {
            // Class/interface instance and static members share this scope
            // with a merged namespace. They are already filtered by
            // `visit_members` above, so do not re-insert them here.
            if self.world.registry.member(symbol, name).is_some() {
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
            // Declaration-file functions have no checked body, so their type
            // is not cached in `binding_types`.  Their symbol kind is still
            // enough to classify them as methods instead of properties.
            let is_method = info.kind == SymbolKind::Function
                || crate::flow::is_callable_type(&self.world.arena, ty);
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
