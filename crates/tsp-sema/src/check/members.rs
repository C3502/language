//! Nominal types, protocol traversal, and member resolution.

use super::{DeclRef, MemberLookup, TypeChecker};
use crate::symbol::{ScopeId, SymbolId, SymbolKind};
use crate::ty::{MemberSig, Type, TypeId};
use std::collections::{HashMap, HashSet};
use tsp_syntax::ast::TypeParameter;

impl TypeChecker<'_> {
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
        self.find_protocol_implementation_inner(receiver_ty, protocol, &mut visited)
    }

    fn find_protocol_implementation_inner(
        &mut self,
        receiver_ty: TypeId,
        protocol: SymbolId,
        visited: &mut HashSet<TypeId>,
    ) -> Option<Vec<TypeId>> {
        if !visited.insert(receiver_ty) {
            return None;
        }
        let (symbol, args) = match self.arena().get(receiver_ty).clone() {
            Type::Nominal { symbol, args } => (symbol, args),
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) =
                        self.find_protocol_implementation_inner(member, protocol, visited)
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
                if let Some(found) = self.protocol_args_in_type(substituted, protocol, visited) {
                    return Some(found);
                }
            }
            if let Some(base) = class.base_class {
                let substituted = self.substitute_type(base, &subst);
                if let Some(found) =
                    self.find_protocol_implementation_inner(substituted, protocol, visited)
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
        self.protocol_args_in_type(nominal, protocol, &mut interface_visited)
    }

    fn protocol_args_in_type(
        &mut self,
        ty: TypeId,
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
                    if let Some(found) = self.protocol_args_in_type(substituted, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                None
            }
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) = self.protocol_args_in_type(member, protocol, visited) {
                        return Some(found);
                    }
                }
                None
            }
            Type::TypeParam { symbol, .. } => {
                let constraint = self
                    .world
                    .registry
                    .type_params(symbol)?
                    .iter()
                    .find(|param| param.symbol == symbol)
                    .and_then(|param| param.constraint)?;
                self.protocol_args_in_type(constraint, protocol, visited)
            }
            _ => None,
        }
    }

    /// Looks up instance or static member `name` on a receiver type. Returned
    /// member types have receiver type arguments and `this` substituted.
    pub(crate) fn lookup_member(
        &mut self,
        receiver_ty: TypeId,
        name: &str,
        static_access: bool,
    ) -> Option<MemberLookup> {
        match self.arena().get(receiver_ty).clone() {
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
                for (class_symbol, class_args) in self.class_chain_with_args(symbol, args) {
                    let info = self.world.registry.class(class_symbol)?.clone();
                    if let Some(sig) = info.members.get(name) {
                        if sig.is_static {
                            let ty = self.specialize_member_type(
                                sig.ty,
                                class_symbol,
                                &class_args,
                                receiver,
                            );
                            return Some(MemberLookup {
                                owner: class_symbol,
                                sig: sig.clone(),
                                ty,
                            });
                        }
                    }
                }
                None
            }
            // Module namespaces and namespace aliases expose their exports as
            // readonly members whose types come from the exported symbols.
            Type::Namespace(symbol) if self.world.registry.class(symbol).is_none() => {
                self.lookup_namespace_export(symbol, name)
            }
            Type::Nominal { symbol, args } => {
                if self.world.registry.class(symbol).is_some() {
                    let receiver = receiver_ty;
                    for (class_symbol, class_args) in self.class_chain_with_args(symbol, args) {
                        let info = self.world.registry.class(class_symbol)?.clone();
                        if let Some(sig) = info.members.get(name) {
                            if sig.is_static == static_access {
                                let ty = self.specialize_member_type(
                                    sig.ty,
                                    class_symbol,
                                    &class_args,
                                    receiver,
                                );
                                return Some(MemberLookup {
                                    owner: class_symbol,
                                    sig: sig.clone(),
                                    ty,
                                });
                            }
                        }
                    }
                    // Fall back to interface default methods.
                    let class_info = self.world.registry.class(symbol)?.clone();
                    let class_subst = self.nominal_subst(symbol, &self.nominal_args(receiver_ty));
                    for implemented in class_info.implements {
                        let substituted = self.substitute_type(implemented, &class_subst);
                        let Some((interface, interface_args)) = self.nominal_parts(substituted)
                        else {
                            continue;
                        };
                        if let Some(found) =
                            self.lookup_interface_member(interface, interface_args, name, receiver)
                        {
                            return Some(found);
                        }
                    }
                    None
                } else if self.world.registry.interface(symbol).is_some() {
                    self.lookup_interface_member(symbol, args, name, receiver_ty)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Looks up `name` among the exports mirrored by a namespace symbol.
    fn lookup_namespace_export(&mut self, symbol: SymbolId, name: &str) -> Option<MemberLookup> {
        let member = self
            .analysis
            .symbols
            .lookup_member_in_namespace(symbol, name)?;
        let ty = self.symbol_value_type(member);
        if ty == TypeId::UNKNOWN {
            return None;
        }
        Some(MemberLookup {
            owner: symbol,
            sig: MemberSig {
                ty,
                is_readonly: true,
                is_optional: false,
                is_static: true,
                access: tsp_syntax::ast::AccessModifier::Public,
                is_abstract: false,
                has_default: false,
                is_generator: false,
            },
            ty,
        })
    }

    pub(crate) fn nominal_args(&self, ty: TypeId) -> Vec<TypeId> {
        match self.arena().get(ty) {
            Type::Nominal { args, .. } => args.clone(),
            _ => Vec::new(),
        }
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
            if let Some(sig) = info.members.get(name) {
                if !sig.is_static {
                    let ty = self.specialize_member_type(
                        sig.ty,
                        interface_symbol,
                        &interface_args,
                        receiver,
                    );
                    return Some(MemberLookup {
                        owner: interface_symbol,
                        sig: sig.clone(),
                        ty,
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
}
