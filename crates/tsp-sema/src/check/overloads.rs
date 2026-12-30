//! Shared overload identities for declaration contracts, call lookup, and IR.

use std::collections::{BTreeSet, HashMap, HashSet};

use tsp_syntax::ast::AccessModifier;

use super::{MethodAlias, MethodKey, TypeChecker};
use crate::ty::{nominal::MethodSig, Type, TypeId};
use crate::SymbolId;

pub(super) type Nominal = (SymbolId, Vec<TypeId>);

#[derive(Clone)]
pub(super) struct Method {
    pub key: MethodKey,
    pub sig: MethodSig,
    pub owner_args: Vec<TypeId>,
}

impl TypeChecker<'_> {
    /// Implements edges are traversed after the class chain, in order of
    /// proximity to the receiver. Distinct generic instantiations are retained.
    pub(super) fn class_interfaces(&mut self, classes: &[Nominal]) -> Vec<Nominal> {
        let mut interfaces = Vec::new();
        let mut seen = HashSet::new();
        for (class, args) in classes {
            let Some(info) = self.world.registry.class(*class).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(*class, args);
            for implemented in info.implements {
                let implemented = self.substitute_type(implemented, &subst);
                let receiver = self.instance_nominal(*class, args.clone());
                let implemented = self.replace_this(implemented, receiver);
                interfaces.extend(
                    self.interfaces_in_type_with_receiver(implemented, receiver)
                        .into_iter()
                        .filter(|entry| seen.insert(entry.clone())),
                );
            }
        }
        interfaces
    }

    fn interfaces_in_type_with_receiver(&mut self, ty: TypeId, receiver: TypeId) -> Vec<Nominal> {
        match self.arena().get(ty).clone() {
            Type::Nominal { symbol, args } if self.world.registry.interface(symbol).is_some() => {
                self.interface_closure_with_receiver(symbol, args, receiver)
            }
            Type::Intersection(members) => members
                .into_iter()
                .flat_map(|ty| self.interfaces_in_type_with_receiver(ty, receiver))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn methods_in(
        &mut self,
        owners: &[Nominal],
        name: &str,
        is_static: bool,
        receiver: TypeId,
    ) -> Vec<Method> {
        let mut methods = Vec::new();
        for (owner, args) in owners {
            let Some(member) = self.world.registry.member(*owner, name) else {
                continue;
            };
            let overloads = member.overloads.clone();
            let subst = self.nominal_subst(*owner, args);
            for (overload_index, mut sig) in overloads
                .into_iter()
                .filter(|sig| sig.is_static == is_static)
                .enumerate()
            {
                sig.ty = self.substitute_type(sig.ty, &subst);
                sig.ty = self.replace_this(sig.ty, receiver);
                methods.push(Method {
                    key: MethodKey {
                        owner: *owner,
                        name: name.to_string(),
                        is_static,
                        overload_index,
                    },
                    sig,
                    owner_args: args.clone(),
                });
            }
        }
        methods
    }

    /// Collapse equivalent parameter shapes, not equivalent returns: an
    /// incompatible override still hides that slot and must be diagnosed.
    pub(super) fn effective_methods(&mut self, methods: Vec<Method>) -> Vec<Method> {
        let mut effective: Vec<Method> = Vec::new();
        for method in methods {
            if !effective
                .iter()
                .any(|closer| self.same_method_shape(closer.sig.ty, method.sig.ty))
            {
                effective.push(method);
            }
        }
        effective
    }

    fn rename_method_params(&mut self, left: TypeId, right: TypeId) -> Option<TypeId> {
        let (Type::Callable(left), Type::Callable(right)) = (
            self.arena().get(left).clone(),
            self.arena().get(right).clone(),
        ) else {
            return None;
        };
        if left.type_params.len() != right.type_params.len() {
            return None;
        }
        let subst: HashMap<_, _> = left
            .type_params
            .iter()
            .zip(&right.type_params)
            .filter_map(|(from, to)| {
                if from == to {
                    None
                } else {
                    let name = self.analysis.symbols.symbol(*to).name.clone();
                    Some((
                        *from,
                        self.arena_mut()
                            .intern(Type::TypeParam { symbol: *to, name }),
                    ))
                }
            })
            .collect();
        let mut left = self.substitute_callable(left, &subst);
        left.type_params = right.type_params;
        Some(self.arena_mut().intern(Type::Callable(left)))
    }

    pub(super) fn same_method_shape(&mut self, left: TypeId, right: TypeId) -> bool {
        let Some(left) = self.rename_method_params(left, right) else {
            return false;
        };
        let (Type::Callable(left), Type::Callable(right)) =
            (self.arena().get(left), self.arena().get(right))
        else {
            return false;
        };
        left.params.len() == right.params.len()
            && left.params.iter().zip(&right.params).all(|(a, b)| {
                a.is_optional == b.is_optional
                    && a.is_rest == b.is_rest
                    && self.is_equivalent(a.ty, b.ty)
            })
    }

    pub(super) fn method_satisfies(&mut self, found: &Method, required: &Method) -> bool {
        if !visibility_covers(found.sig.access, required.sig.access)
            || found.sig.is_generator != required.sig.is_generator
        {
            return false;
        }
        self.rename_method_params(found.sig.ty, required.sig.ty)
            .is_some_and(|ty| self.is_assignable(ty, required.sig.ty))
    }

    /// Record virtual aliases only when they can distinguish overloads or
    /// redirect an abstract/interface slot to a differently shaped method.
    /// Ordinary methods retain the existing name-based runtime ABI.
    pub(super) fn record_method_aliases(
        &mut self,
        class: SymbolId,
        receiver: TypeId,
        classes: &[Nominal],
        interfaces: &[Nominal],
    ) {
        let mut names = BTreeSet::new();
        for (owner, _) in classes.iter().chain(interfaces) {
            let members = if let Some(info) = self.world.registry.class(*owner) {
                &info.members
            } else if let Some(info) = self.world.registry.interface(*owner) {
                &info.members
            } else {
                continue;
            };
            for (name, member) in members {
                for sig in &member.overloads {
                    names.insert((name.clone(), sig.is_static));
                }
            }
        }
        let mut aliases = Vec::new();
        for (name, is_static) in names {
            let class_methods = self.methods_in(classes, &name, is_static, receiver);
            let interface_methods = self.methods_in(interfaces, &name, is_static, receiver);
            let targets: Vec<_> = class_methods
                .iter()
                .chain(&interface_methods)
                .cloned()
                .collect();
            let effective = self.effective_methods(targets.clone());
            if effective.len() > 1 {
                self.result
                    .overloaded_slots
                    .extend(targets.iter().map(|method| method.key.clone()));
            }
            let class_effective = self.effective_methods(class_methods);
            let defaults = self
                .effective_methods(interface_methods)
                .into_iter()
                .filter(|method| method.sig.has_default);
            let implementations: Vec<_> = class_effective
                .into_iter()
                .filter(|method| !method.sig.is_abstract)
                .chain(defaults)
                .collect();
            for target in targets {
                let is_interface = self.world.registry.interface(target.key.owner).is_some();
                let exact = implementations.iter().find(|method| {
                    self.same_method_shape(method.sig.ty, target.sig.ty)
                        && self.method_satisfies(method, &target)
                });
                let compatible = if exact.is_none() && (is_interface || target.sig.is_abstract) {
                    implementations
                        .iter()
                        .find(|method| self.method_satisfies(method, &target))
                } else {
                    None
                };
                if let Some(method) = exact.or(compatible) {
                    if compatible.is_some() {
                        self.result.overloaded_slots.insert(target.key.clone());
                    }
                    aliases.push(MethodAlias {
                        slot: target.key,
                        implementation: method.key.clone(),
                    });
                }
            }
        }
        if !aliases.is_empty() {
            self.result.method_aliases.insert(class, aliases);
        }
    }
}

pub(super) fn visibility_covers(found: AccessModifier, wanted: AccessModifier) -> bool {
    match wanted {
        AccessModifier::Public => found == AccessModifier::Public,
        AccessModifier::Protected => found != AccessModifier::Private,
        AccessModifier::Private => true,
    }
}
