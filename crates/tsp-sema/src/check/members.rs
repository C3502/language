//! Nominal types, protocol traversal, and member resolution.

use super::{DeclRef, MemberLookup, TypeChecker};
use crate::model::{MemberKind, MemberSummary};
use crate::symbol::{ScopeId, SymbolId, SymbolKind};
use crate::ty::{MemberSig, Type, TypeId};
use std::collections::{HashMap, HashSet};
use tsp_syntax::ast::{ClassDeclaration, TypeParameter};

impl TypeChecker<'_> {
    /// Resolves a class declaration to its symbol. Anonymous default-exported
    /// classes have no source identifier, so their symbol is recovered from
    /// the declaration span allocated during collection.
    pub(crate) fn class_declaration_symbol(&self, class: &ClassDeclaration) -> Option<SymbolId> {
        if let Some(name) = &class.name {
            return self.declaration_symbol(name);
        }
        self.analysis
            .symbols
            .iter_symbols()
            .find(|symbol| {
                symbol.module == self.module
                    && symbol.kind == SymbolKind::Class
                    && symbol.decl_span == class.span
            })
            .map(|symbol| symbol.id)
    }

    /// Computes the type-parameter scope introduced by `params`, falling back
    /// to `fallback` when there are none.
    pub(crate) fn type_scope_for_params(
        &self,
        params: &[TypeParameter],
        fallback: ScopeId,
    ) -> ScopeId {
        params
            .iter()
            .find_map(|param| {
                let symbol = self.world.span_symbols.get(&param.name.span)?;
                self.world.type_param_scopes.get(symbol).copied()
            })
            .unwrap_or(fallback)
    }

    /// Returns the lexical scope that should resolve types for `symbol`.
    pub(crate) fn symbol_type_scope(&self, symbol: SymbolId) -> ScopeId {
        let info = self.analysis.symbols.symbol(symbol);
        if let Some(decl_node) = info.decl_node {
            if let Some(decl) = self.decls.get(&(info.module, decl_node)) {
                return match decl {
                    DeclRef::Class(class) => {
                        let snapshot = self.symbol_binding_scope(symbol);
                        self.type_scope_for_params(&class.type_params, snapshot)
                    }
                    DeclRef::Interface(interface) => {
                        let snapshot = self.symbol_binding_scope(symbol);
                        self.type_scope_for_params(&interface.type_params, snapshot)
                    }
                    _ => self.symbol_binding_scope(symbol),
                };
            }
        }
        self.symbol_binding_scope(symbol)
    }

    pub(crate) fn symbol_binding_scope(&self, symbol: SymbolId) -> ScopeId {
        self.world
            .symbol_scopes
            .get(&symbol)
            .copied()
            .unwrap_or_else(|| {
                let module = self.analysis.symbols.symbol(symbol).module;
                self.analysis.module_scopes[&module]
            })
    }

    /// Builds an instance type for a class/interface symbol with type-parameter
    /// arguments.
    pub(crate) fn instance_nominal(&mut self, symbol: SymbolId, args: Vec<TypeId>) -> TypeId {
        self.arena_mut().nominal(symbol, args)
    }

    /// Returns the class/interface type arguments of a nominal receiver after
    /// evaluating its declared type-parameter defaults.
    pub(crate) fn declared_nominal(&mut self, symbol: SymbolId) -> TypeId {
        let params = self
            .world
            .registry
            .type_params(symbol)
            .unwrap_or(&[])
            .to_vec();
        let mut subst = HashMap::new();
        let mut args = Vec::new();
        for param in &params {
            let mut arg = param.default.unwrap_or_else(|| {
                self.arena_mut().intern(Type::TypeParam {
                    symbol: param.symbol,
                    name: param.name.clone(),
                })
            });
            if !subst.is_empty() {
                arg = self.substitute_type(arg, &subst);
            }
            subst.insert(param.symbol, arg);
            args.push(arg);
        }
        self.arena_mut().nominal(symbol, args)
    }

    /// Checks whether `symbol` is a class or interface; returns `true` for
    /// classes.
    pub(crate) fn is_class_symbol(&self, symbol: SymbolId) -> bool {
        matches!(self.analysis.symbols.symbol(symbol).kind, SymbolKind::Class)
    }

    /// Returns a class and its ancestors with type arguments substituted at
    /// each step.
    pub(crate) fn class_chain_with_args(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
    ) -> Vec<(SymbolId, Vec<TypeId>)> {
        let mut out = Vec::new();
        let mut current = Some((symbol, args));
        let mut seen = HashSet::new();
        while let Some((current_symbol, current_args)) = current {
            if !seen.insert(current_symbol) {
                break;
            }
            out.push((current_symbol, current_args.clone()));
            let Some(info) = self.world.registry.class(current_symbol).cloned() else {
                break;
            };
            current = info.base_class.and_then(|base| {
                let subst = self.nominal_subst(current_symbol, &current_args);
                let substituted = self.substitute_type(base, &subst);
                match self.arena().get(substituted).clone() {
                    Type::Nominal { symbol, args } => Some((symbol, args)),
                    _ => None,
                }
            });
        }
        out
    }

    /// Returns an interface and every transitively extended interface with
    /// substituted type arguments.
    pub(crate) fn interface_closure_with_args(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
    ) -> Vec<(SymbolId, Vec<TypeId>)> {
        let receiver = self.instance_nominal(symbol, args.clone());
        self.interface_closure_with_receiver(symbol, args, receiver)
    }

    pub(crate) fn interface_closure_with_receiver(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
        receiver: TypeId,
    ) -> Vec<(SymbolId, Vec<TypeId>)> {
        let mut out = Vec::new();
        let mut stack = vec![(symbol, args)];
        let mut seen = HashSet::new();
        while let Some((current_symbol, current_args)) = stack.pop() {
            let key = self
                .arena_mut()
                .nominal(current_symbol, current_args.clone());
            if !seen.insert(key) {
                continue;
            }
            out.push((current_symbol, current_args.clone()));
            let Some(info) = self.world.registry.interface(current_symbol).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(current_symbol, &current_args);
            for extended in info.extends.iter().rev() {
                let substituted = self.substitute_type(*extended, &subst);
                let substituted = self.replace_this(substituted, receiver);
                if let Some((next_symbol, next_args)) = self.nominal_parts(substituted) {
                    stack.push((next_symbol, next_args));
                }
            }
        }
        out
    }

    /// Finds the type arguments supplied for `protocol` by an implementation
    /// on `receiver_ty`, searching classes, base classes, interfaces, and
    /// intersections.
    pub(crate) fn find_protocol_implementation(
        &mut self,
        receiver_ty: TypeId,
        protocol: SymbolId,
    ) -> Option<Vec<TypeId>> {
        let mut visited = HashSet::new();
        self.find_protocol_implementation_inner(receiver_ty, receiver_ty, protocol, &mut visited)
    }

    fn find_protocol_implementation_inner(
        &mut self,
        receiver_ty: TypeId,
        self_ty: TypeId,
        protocol: SymbolId,
        visited: &mut HashSet<TypeId>,
    ) -> Option<Vec<TypeId>> {
        if !visited.insert(receiver_ty) {
            return None;
        }
        let (symbol, args) = match self.arena().get(receiver_ty).clone() {
            Type::Nominal { symbol, args } => (symbol, args),
            Type::TypeParam { symbol, .. } => {
                let constraint = self.world.type_param_info(symbol)?.constraint?;
                return self
                    .find_protocol_implementation_inner(constraint, self_ty, protocol, visited);
            }
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) =
                        self.find_protocol_implementation_inner(member, self_ty, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                return None;
            }
            _ => return None,
        };
        if symbol == protocol {
            return Some(args);
        }
        if let Some(class) = self.world.registry.class(symbol).cloned() {
            let subst = self.nominal_subst(symbol, &args);
            for implemented in &class.implements {
                let substituted = self.substitute_type(*implemented, &subst);
                let substituted = self.replace_this(substituted, self_ty);
                if let Some(found) =
                    self.protocol_args_in_type(substituted, self_ty, protocol, visited)
                {
                    return Some(found);
                }
            }
            if let Some(base) = class.base_class {
                let substituted = self.substitute_type(base, &subst);
                let substituted = self.replace_this(substituted, self_ty);
                if let Some(found) =
                    self.find_protocol_implementation_inner(substituted, self_ty, protocol, visited)
                {
                    return Some(found);
                }
            }
            return None;
        }
        let nominal = self.arena_mut().nominal(symbol, args);
        // `nominal` is interned and therefore usually the same `TypeId` that
        // was just inserted into `visited` above. `protocol_args_in_type`
        // tracks cycles of its own, so continue with a fresh set instead of
        // immediately short-circuiting on the receiver itself.
        let mut interface_visited = HashSet::new();
        self.protocol_args_in_type(nominal, self_ty, protocol, &mut interface_visited)
    }

    fn protocol_args_in_type(
        &mut self,
        ty: TypeId,
        self_ty: TypeId,
        protocol: SymbolId,
        visited: &mut HashSet<TypeId>,
    ) -> Option<Vec<TypeId>> {
        if !visited.insert(ty) {
            return None;
        }
        match self.arena().get(ty).clone() {
            Type::Nominal { symbol, args } => {
                if symbol == protocol {
                    return Some(args);
                }
                let info = self.world.registry.interface(symbol).cloned()?;
                let subst = self.nominal_subst(symbol, &args);
                for extended in info.extends {
                    let substituted = self.substitute_type(extended, &subst);
                    let substituted = self.replace_this(substituted, self_ty);
                    if let Some(found) =
                        self.protocol_args_in_type(substituted, self_ty, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                None
            }
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) =
                        self.protocol_args_in_type(member, self_ty, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                None
            }
            Type::TypeParam { symbol, .. } => {
                let constraint = self.world.type_param_info(symbol)?.constraint?;
                self.protocol_args_in_type(constraint, self_ty, protocol, visited)
            }
            _ => None,
        }
    }

    /// Looks up instance or static member `name` on a receiver type. Returned
    /// member types have receiver type arguments and `this` substituted.
    pub(crate) fn is_static_member_receiver(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::ConstructorOf(_) | Type::Namespace(_) => true,
            Type::Nominal { symbol, .. } => self
                .world
                .registry
                .interface(*symbol)
                .is_some_and(|info| !info.construct_signatures.is_empty()),
            _ => false,
        }
    }

    pub(crate) fn lookup_member(
        &mut self,
        receiver_ty: TypeId,
        name: &str,
        static_access: bool,
    ) -> Option<MemberLookup> {
        self.lookup_member_with_receiver(
            receiver_ty,
            receiver_ty,
            name,
            static_access,
            &mut HashSet::new(),
        )
    }

    /// Resolves `lookup_ty` while preserving `receiver_ty` as the actual
    /// receiver used to substitute `this`. The two differ when a constrained
    /// type parameter is resolved through its bound.
    fn lookup_member_with_receiver(
        &mut self,
        lookup_ty: TypeId,
        receiver_ty: TypeId,
        name: &str,
        static_access: bool,
        visited_constraints: &mut HashSet<SymbolId>,
    ) -> Option<MemberLookup> {
        match self.arena().get(lookup_ty).clone() {
            Type::ConstructorOf(symbol) | Type::Namespace(symbol)
                if self.world.registry.class(symbol).is_some() && static_access =>
            {
                let params = self
                    .world
                    .registry
                    .type_params(symbol)
                    .unwrap_or(&[])
                    .to_vec();
                let args = params
                    .iter()
                    .map(|param| {
                        self.arena_mut().intern(Type::TypeParam {
                            symbol: param.symbol,
                            name: param.name.clone(),
                        })
                    })
                    .collect::<Vec<_>>();
                let receiver = self.arena_mut().nominal(symbol, args.clone());
                let classes = self.class_chain_with_args(symbol, args);
                self.lookup_class_chain_member(&classes, name, true, receiver)
            }
            // Module namespaces and namespace aliases expose their exports as
            // readonly members whose types come from the exported symbols.
            Type::Namespace(symbol) if self.world.registry.class(symbol).is_none() => self
                .lookup_enum_member(symbol, name)
                .or_else(|| self.lookup_namespace_export(symbol, name)),
            Type::Nominal { symbol, args } => {
                if self.world.registry.class(symbol).is_some() {
                    let receiver = receiver_ty;
                    let classes = self.class_chain_with_args(symbol, args.clone());
                    if let Some(found) =
                        self.lookup_class_chain_member(&classes, name, static_access, receiver)
                    {
                        return Some(found);
                    }
                    // Fall back to interfaces implemented anywhere along the class chain.
                    if !static_access {
                        for (interface, args) in self.class_interfaces(&classes) {
                            if let Some(found) =
                                self.lookup_interface_member(interface, args, name, receiver)
                            {
                                return Some(found);
                            }
                        }
                    }
                    None
                } else if self.world.registry.interface(symbol).is_some() {
                    self.lookup_interface_member(symbol, args, name, receiver_ty)
                } else if self.world.registry.is_effect(symbol) {
                    self.lookup_effect_member(symbol, args, name, receiver_ty)
                } else {
                    None
                }
            }
            Type::TypeParam { symbol, .. } => {
                if !visited_constraints.insert(symbol) {
                    return None;
                }
                let constraint = self.world.type_param_info(symbol)?.constraint?;
                self.lookup_member_with_receiver(
                    constraint,
                    receiver_ty,
                    name,
                    static_access,
                    visited_constraints,
                )
            }
            _ => None,
        }
    }

    /// Resolves a class-chain member, combining partial accessors with the
    /// nearest concrete accessor direction inherited from that chain.
    fn lookup_class_chain_member(
        &mut self,
        classes: &[(SymbolId, Vec<TypeId>)],
        name: &str,
        is_static: bool,
        receiver: TypeId,
    ) -> Option<MemberLookup> {
        let mut chain_members = Vec::new();
        for (owner, args) in classes {
            let Some(mut sig) = self
                .world
                .registry
                .class(*owner)?
                .members
                .get(name)
                .cloned()
            else {
                continue;
            };
            if sig.is_static != is_static {
                continue;
            }
            if sig.is_accessor && sig.read_ty == Some(TypeId::UNKNOWN) {
                let symbol = self.analysis.symbols.symbol(*owner);
                if let Some(DeclRef::Class(class)) = symbol
                    .decl_node
                    .and_then(|node| self.decls.get(&(symbol.module, node)))
                {
                    sig.read_ty = self
                        .world
                        .inferred_getter_type(&class.members, name, is_static)
                        .or(sig.read_ty);
                }
            }
            let subst = self.nominal_subst(*owner, args);
            let mut specialize = |ty| {
                let ty = self.substitute_type(ty, &subst);
                self.replace_this(ty, receiver)
            };
            sig.read_ty = sig.read_ty.map(&mut specialize);
            sig.write_ty = sig.write_ty.map(&mut specialize);
            sig.ty = self.specialize_member_type(sig.ty, *owner, args, receiver);
            chain_members.push((*owner, sig));
        }

        let mut iter = chain_members.iter();
        let (owner, first) = iter.next()?;
        let mut sig = first.clone();
        let (mut read_owner, mut write_owner) = (*owner, *owner);
        if sig.is_accessor {
            for (declaring, ancestor) in iter {
                if sig.read_ty.is_none() && ancestor.read_ty.is_some() {
                    read_owner = *declaring;
                    sig.read_ty = ancestor.read_ty;
                    sig.read_access = ancestor.read_access;
                    sig.read_is_abstract = ancestor.read_is_abstract;
                }
                if sig.write_ty.is_none() && ancestor.write_ty.is_some() {
                    write_owner = *declaring;
                    sig.write_ty = ancestor.write_ty;
                    sig.write_access = ancestor.write_access;
                    sig.write_is_abstract = ancestor.write_is_abstract;
                }
                if !ancestor.is_accessor || (sig.read_ty.is_some() && sig.write_ty.is_some()) {
                    break;
                }
            }
            sig.ty = sig.read_ty.or(sig.write_ty).unwrap_or(sig.ty);
            sig.is_abstract = sig.read_ty.is_some_and(|_| sig.read_is_abstract)
                || sig.write_ty.is_some_and(|_| sig.write_is_abstract);
        }
        Some(MemberLookup {
            owner: *owner,
            read_owner,
            write_owner,
            summary: self.member_summary(
                *owner,
                name,
                sig.ty,
                sig.is_static,
                sig.is_readonly(),
                None,
                None,
                !sig.overloads.is_empty(),
            ),
            sig,
        })
    }

    /// Looks up `name` among the exports mirrored by a namespace symbol.
    fn lookup_namespace_export(&mut self, symbol: SymbolId, name: &str) -> Option<MemberLookup> {
        let member = self
            .analysis
            .symbols
            .lookup_member_in_namespace(symbol, name)?;
        let mut ty = self.symbol_value_type(member);
        if ty == TypeId::UNKNOWN {
            ty = self
                .world
                .lower_symbol_value_type(self.analysis, member)
                .unwrap_or(TypeId::UNKNOWN);
        }
        if ty == TypeId::UNKNOWN {
            return None;
        }
        // Language namespaces export live mutable bindings; ESM namespace
        // objects (`import * as`) expose the same bindings read-only.
        let mutable = !self.analysis.namespace_modules.contains_key(&symbol)
            && matches!(
                self.analysis.symbols.symbol(member).kind,
                crate::symbol::SymbolKind::Variable(tsp_syntax::ast::VariableKind::Let)
            );
        Some(MemberLookup {
            owner: symbol,
            read_owner: symbol,
            write_owner: symbol,
            sig: MemberSig {
                ty,
                read_ty: Some(ty),
                write_ty: mutable.then_some(ty),
                read_throws: TypeId::NEVER,
                write_throws: TypeId::NEVER,
                read_injects: Vec::new(),
                write_injects: Vec::new(),
                is_accessor: false,
                read_access: tsp_syntax::ast::AccessModifier::Public,
                write_access: tsp_syntax::ast::AccessModifier::Public,
                read_is_abstract: false,
                write_is_abstract: false,
                overloads: Vec::new(),
                is_optional: false,
                is_static: true,
                access: tsp_syntax::ast::AccessModifier::Public,
                is_abstract: false,
                has_default: false,
            },
            summary: self.member_summary(symbol, name, ty, true, !mutable, None, None, false),
        })
    }

    /// Resolves one static variant of an enum namespace. Enum variants are
    /// readonly values of the enum's nominal type; tagged payloads are checked
    /// separately by call resolution.
    fn lookup_enum_member(&mut self, symbol: SymbolId, name: &str) -> Option<MemberLookup> {
        let enum_info = self.world.registry.enumeration(symbol)?.clone();
        let variant = enum_info
            .variants
            .iter()
            .find(|variant| variant.name == name)?;
        let ty = self.enum_instance_type(symbol);
        Some(MemberLookup {
            owner: symbol,
            read_owner: symbol,
            write_owner: symbol,
            sig: MemberSig {
                ty,
                read_ty: Some(ty),
                write_ty: None,
                read_throws: TypeId::NEVER,
                write_throws: TypeId::NEVER,
                read_injects: Vec::new(),
                write_injects: Vec::new(),
                is_accessor: false,
                read_access: tsp_syntax::ast::AccessModifier::Public,
                write_access: tsp_syntax::ast::AccessModifier::Public,
                read_is_abstract: false,
                write_is_abstract: false,
                overloads: Vec::new(),
                is_optional: false,
                is_static: true,
                access: tsp_syntax::ast::AccessModifier::Public,
                is_abstract: false,
                has_default: false,
            },
            summary: self.member_summary(
                symbol,
                name,
                ty,
                true,
                true,
                Some(variant.params.clone()),
                variant.constant_value.clone(),
                !variant.params.is_empty(),
            ),
        })
    }

    pub(crate) fn enum_instance_type(&mut self, symbol: SymbolId) -> TypeId {
        let params = self
            .world
            .registry
            .type_params(symbol)
            .unwrap_or(&[])
            .to_vec();
        let args = params
            .iter()
            .map(|param| {
                self.arena_mut().intern(Type::TypeParam {
                    symbol: param.symbol,
                    name: param.name.clone(),
                })
            })
            .collect();
        self.arena_mut().nominal(symbol, args)
    }

    pub(crate) fn nominal_args(&self, ty: TypeId) -> Vec<TypeId> {
        match self.arena().get(ty) {
            Type::Nominal { args, .. } => args.clone(),
            _ => Vec::new(),
        }
    }

    /// Resolves an operation on an instantiated `effect` type so that
    /// `@Inject const h: Eff` handles can invoke `h.op(...)` directly.
    fn lookup_effect_member(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
        name: &str,
        receiver: TypeId,
    ) -> Option<MemberLookup> {
        let mut out = Vec::new();
        let mut stack = vec![(symbol, args)];
        let mut seen = HashSet::new();
        while let Some((current_symbol, current_args)) = stack.pop() {
            let key = self
                .arena_mut()
                .nominal(current_symbol, current_args.clone());
            if !seen.insert(key) {
                continue;
            }
            out.push((current_symbol, current_args.clone()));
            let Some(info) = self.world.registry.effect(current_symbol).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(current_symbol, &current_args);
            for extended in info.extends.iter().rev() {
                let substituted = self.substitute_type(*extended, &subst);
                let substituted = self.replace_this(substituted, receiver);
                if let Some((next_symbol, next_args)) = self.nominal_parts(substituted) {
                    if self.world.registry.is_effect(next_symbol) {
                        stack.push((next_symbol, next_args));
                    }
                }
            }
        }
        let (symbol, args) = out.into_iter().find(|(owner, _)| {
            self.world
                .registry
                .effect(*owner)
                .is_some_and(|info| info.members.contains_key(name))
        })?;
        let info = self.world.registry.effect(symbol)?.clone();
        let mut sig = info.members.get(name).cloned()?;
        sig.ty = self.specialize_member_type(sig.ty, symbol, &args, receiver);
        // Effect operations are exposed as read-only callable members. Their
        // body-less registry entry has no separately lowered accessor type, so
        // the specialized operation signature must also become the read type;
        // otherwise call resolution observes the unspecialized `() => T`.
        sig.read_ty = Some(sig.ty);
        sig.write_ty = None;
        let summary = self.member_summary(
            symbol,
            name,
            sig.ty,
            false,
            sig.is_readonly(),
            None,
            None,
            !sig.overloads.is_empty(),
        );
        Some(MemberLookup {
            owner: symbol,
            read_owner: symbol,
            write_owner: symbol,
            summary,
            sig,
        })
    }

    fn lookup_interface_member(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
        name: &str,
        receiver: TypeId,
    ) -> Option<MemberLookup> {
        for (interface_symbol, interface_args) in self.interface_closure_with_args(symbol, args) {
            let info = self.world.registry.interface(interface_symbol)?.clone();
            let wants_static = !info.construct_signatures.is_empty();
            if let Some(mut sig) = info.members.get(name).cloned() {
                if sig.is_static == wants_static {
                    sig.read_ty = sig.read_ty.map(|read_ty| {
                        self.specialize_member_type(
                            read_ty,
                            interface_symbol,
                            &interface_args,
                            receiver,
                        )
                    });
                    sig.write_ty = sig.write_ty.map(|write_ty| {
                        self.specialize_member_type(
                            write_ty,
                            interface_symbol,
                            &interface_args,
                            receiver,
                        )
                    });
                    sig.ty = self.specialize_member_type(
                        sig.ty,
                        interface_symbol,
                        &interface_args,
                        receiver,
                    );
                    return Some(MemberLookup {
                        owner: interface_symbol,
                        read_owner: interface_symbol,
                        write_owner: interface_symbol,
                        summary: self.member_summary(
                            interface_symbol,
                            name,
                            sig.ty,
                            sig.is_static,
                            sig.is_readonly(),
                            None,
                            None,
                            !sig.overloads.is_empty(),
                        ),
                        sig,
                    });
                }
            }
        }
        None
    }

    fn specialize_member_type(
        &mut self,
        ty: TypeId,
        owner: SymbolId,
        args: &[TypeId],
        receiver: TypeId,
    ) -> TypeId {
        let subst = self.nominal_subst(owner, args);
        let substituted = self.substitute_type(ty, &subst);
        self.replace_this(substituted, receiver)
    }

    /// Builds the shared semantic member descriptor consumed by editor
    /// features. The checker retains its richer [`MemberLookup`] access
    /// contract, but both paths now preserve the same declaration identity and
    /// enum metadata rather than reconstructing variants in LSP code.
    #[allow(clippy::too_many_arguments)]
    fn member_summary(
        &self,
        owner: SymbolId,
        name: &str,
        ty: TypeId,
        is_static: bool,
        is_readonly: bool,
        params: Option<Vec<crate::ty::CallableParam>>,
        constant_value: Option<String>,
        is_method: bool,
    ) -> MemberSummary {
        let symbol = self
            .analysis
            .symbols
            .lookup_member_in_namespace(owner, name)
            .unwrap_or(owner);
        let kind = if self.analysis.symbols.symbol(symbol).kind == SymbolKind::EnumMember {
            MemberKind::EnumMember
        } else if is_method || crate::flow::is_callable_type(&self.world.arena, ty) {
            MemberKind::Method
        } else {
            MemberKind::Property
        };
        let info = self.analysis.symbols.symbol(symbol);
        MemberSummary {
            symbol,
            owner,
            name: name.to_string(),
            kind,
            ty,
            is_static,
            is_readonly,
            is_method: is_method
                || kind == MemberKind::EnumMember && params.as_ref().is_some_and(|p| !p.is_empty()),
            declaration_span: info.decl_span,
            params: params.unwrap_or_default(),
            constant_value,
        }
    }
}
