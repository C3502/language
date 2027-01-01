//! Declaration/implementation capability contract checks.

use std::collections::{BTreeSet, HashMap};

use tsp_diagnostics::Diagnostic;

use super::{Analyzer, CapabilityKey, EffectNode};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId};

impl Analyzer<'_> {
    /// A `.d.tsp` declaration is the public capability contract of its linked
    /// `.tsp` implementation. The implementation body must not require more.
    pub(super) fn check_implementation_contracts(&mut self) {
        let links = self.checked.implementation_links.clone();
        let aliases = self.link_aliases(&links);
        for link in links {
            let decl_node = EffectNode::Symbol(link.decl_symbol);
            let target_node = EffectNode::Symbol(link.target_symbol);
            let is_class_link = self.world.registry.class(link.decl_symbol).is_some()
                && self.world.registry.class(link.target_symbol).is_some();
            if is_class_link {
                self.check_class_implementation_contract(&link, &aliases);
                continue;
            }
            let decl_keys = self.effective_requirements(&decl_node);
            let impl_keys = self.aggregated_requirements(&target_node);
            let missing =
                self.missing_implementation_capabilities(&decl_keys, &impl_keys, &aliases);
            if !missing.is_empty() {
                self.report_implementation_contract_gap(&link, &missing);
            }
        }
    }

    /// Maps declaration-file symbols to the implementation symbols they link
    /// to. Capability keys on either side of a `.d.tsp` / `.tsp` link name the
    /// corresponding declarations through different symbols, so contracts are
    /// compared modulo this mapping.
    pub(super) fn link_aliases(
        &self,
        links: &[crate::ImplementationLink],
    ) -> HashMap<SymbolId, SymbolId> {
        let mut aliases: HashMap<SymbolId, SymbolId> = links
            .iter()
            .map(|link| (link.decl_symbol, link.target_symbol))
            .collect();
        // Interfaces, enums and type aliases mirrored into the `.d.tsp` have no
        // `@Implementation` link of their own. Pair them with the same-named
        // declaration in the linked implementation module so capability keys
        // naming either copy compare equal.
        let mut module_pairs: Vec<(ModuleId, ModuleId)> = links
            .iter()
            .map(|link| (link.decl_module, link.target_module))
            .collect();
        module_pairs.sort_by_key(|(decl_module, target_module)| (decl_module.0, target_module.0));
        module_pairs.dedup();
        for (decl_module, target_module) in module_pairs {
            let Some(target_scope) = self.analysis.module_scopes.get(&target_module).copied()
            else {
                continue;
            };
            for symbol in self.analysis.symbols.iter_symbols() {
                if symbol.module != decl_module || aliases.contains_key(&symbol.id) {
                    continue;
                }
                if !matches!(
                    symbol.kind,
                    crate::symbol::SymbolKind::Class
                        | crate::symbol::SymbolKind::Interface
                        | crate::symbol::SymbolKind::Effect
                        | crate::symbol::SymbolKind::Enum
                        | crate::symbol::SymbolKind::TypeAlias
                        | crate::symbol::SymbolKind::TypeBlock
                        | crate::symbol::SymbolKind::Namespace
                ) {
                    continue;
                }
                let target = self
                    .analysis
                    .symbols
                    .lookup_type_in_scope(target_scope, &symbol.name)
                    .or_else(|| {
                        self.analysis
                            .symbols
                            .lookup_value_in_scope(target_scope, &symbol.name)
                    });
                if let Some(target) = target {
                    aliases.insert(symbol.id, target);
                }
            }
        }
        let mut keys: Vec<SymbolId> = aliases.keys().copied().collect();
        keys.sort_by_key(|key| key.0);
        for key in keys {
            let mut target = aliases[&key];
            for _ in 0..16 {
                match aliases.get(&target).copied() {
                    Some(next) if next != target => target = next,
                    _ => break,
                }
            }
            aliases.insert(key, target);
        }
        aliases
    }

    pub(super) fn missing_implementation_capabilities(
        &self,
        declared: &BTreeSet<CapabilityKey>,
        required: &BTreeSet<CapabilityKey>,
        aliases: &HashMap<SymbolId, SymbolId>,
    ) -> Vec<CapabilityKey> {
        required
            .iter()
            .filter(|key| {
                !declared.iter().any(|contract| {
                    contract.tag == key.tag
                        // `@Inject(Eff)` on a declaration covers every
                        // operation of the effect, while the implementation
                        // body's requirements name individual operations.
                        && (contract.operation == key.operation
                            || (contract.operation.is_none()
                                && key.operation.is_some()
                                && self.is_effect_type(contract.ty)))
                        && self.types_match_modulo_links(contract.ty, key.ty, aliases, 0)
                })
            })
            .cloned()
            .collect()
    }

    /// Whether `ty` is a nominal `effect` declaration.
    fn is_effect_type(&self, ty: TypeId) -> bool {
        matches!(
            self.arena().get(ty),
            Type::Nominal { symbol, .. } if self.world.registry.is_effect(*symbol)
        )
    }

    pub(super) fn types_match_modulo_links(
        &self,
        left: TypeId,
        right: TypeId,
        aliases: &HashMap<SymbolId, SymbolId>,
        depth: u32,
    ) -> bool {
        if left == right {
            return true;
        }
        if depth >= 64 {
            return false;
        }
        let next = depth + 1;
        let arena = self.arena();
        match (arena.get(left), arena.get(right)) {
            (
                Type::Nominal {
                    symbol: left_symbol,
                    args: left_args,
                },
                Type::Nominal {
                    symbol: right_symbol,
                    args: right_args,
                },
            ) => {
                let left_symbol = aliases.get(left_symbol).copied().unwrap_or(*left_symbol);
                let right_symbol = aliases.get(right_symbol).copied().unwrap_or(*right_symbol);
                left_symbol == right_symbol
                    && left_args.len() == right_args.len()
                    && left_args
                        .iter()
                        .zip(right_args.iter())
                        .all(|(l, r)| self.types_match_modulo_links(*l, *r, aliases, next))
            }
            (Type::TypeParam { symbol: left, .. }, Type::TypeParam { symbol: right, .. }) => {
                let left = aliases.get(left).copied().unwrap_or(*left);
                let right = aliases.get(right).copied().unwrap_or(*right);
                left == right
            }
            (
                Type::Tuple {
                    is_readonly: left_readonly,
                    elements: left_elements,
                },
                Type::Tuple {
                    is_readonly: right_readonly,
                    elements: right_elements,
                },
            ) => {
                left_readonly == right_readonly
                    && left_elements.len() == right_elements.len()
                    && left_elements
                        .iter()
                        .zip(right_elements.iter())
                        .all(|(l, r)| {
                            l.label == r.label
                                && l.is_rest == r.is_rest
                                && self.types_match_modulo_links(l.ty, r.ty, aliases, next)
                        })
            }
            (Type::Union(left_items), Type::Union(right_items))
            | (Type::Intersection(left_items), Type::Intersection(right_items)) => {
                left_items.len() == right_items.len()
                    && left_items.iter().all(|l| {
                        right_items
                            .iter()
                            .any(|r| self.types_match_modulo_links(*l, *r, aliases, next))
                    })
            }
            (Type::OverloadSet(left_items), Type::OverloadSet(right_items)) => {
                left_items.len() == right_items.len()
                    && left_items.iter().all(|l| {
                        right_items
                            .iter()
                            .any(|r| self.types_match_modulo_links(*l, *r, aliases, next))
                    })
            }
            (Type::Callable(left_callable), Type::Callable(right_callable)) => {
                left_callable.is_async == right_callable.is_async
                    && left_callable.is_constructor == right_callable.is_constructor
                    && left_callable.params.len() == right_callable.params.len()
                    && left_callable
                        .params
                        .iter()
                        .zip(right_callable.params.iter())
                        .all(|(l, r)| {
                            l.name == r.name
                                && l.is_optional == r.is_optional
                                && l.is_rest == r.is_rest
                                && self.types_match_modulo_links(l.ty, r.ty, aliases, next)
                        })
                    && self.types_match_modulo_links(
                        left_callable.return_type,
                        right_callable.return_type,
                        aliases,
                        next,
                    )
                    && self.types_match_modulo_links(
                        left_callable.throws,
                        right_callable.throws,
                        aliases,
                        next,
                    )
            }
            (Type::Namespace(left), Type::Namespace(right))
            | (Type::ConstructorOf(left), Type::ConstructorOf(right)) => {
                aliases.get(left).copied().unwrap_or(*left)
                    == aliases.get(right).copied().unwrap_or(*right)
            }
            (Type::Literal(left), Type::Literal(right)) => left == right,
            _ => false,
        }
    }

    pub(super) fn check_class_implementation_contract(
        &mut self,
        link: &crate::ImplementationLink,
        aliases: &HashMap<SymbolId, SymbolId>,
    ) {
        let decl_node = EffectNode::Symbol(link.decl_symbol);
        let target_node = EffectNode::Symbol(link.target_symbol);
        let decl_keys = self.effective_requirements(&decl_node);
        let impl_keys = self.aggregated_requirements(&target_node);
        let missing = self.missing_implementation_capabilities(&decl_keys, &impl_keys, aliases);
        if !missing.is_empty() {
            self.report_implementation_contract_gap(link, &missing);
        }
        let Some(info) = self.world.registry.class(link.target_symbol).cloned() else {
            return;
        };
        let mut member_names: Vec<String> = info.members.keys().cloned().collect();
        member_names.sort();
        for name in member_names {
            let Some(impl_member) = self
                .analysis
                .symbols
                .lookup_member_in_namespace(link.target_symbol, &name)
            else {
                continue;
            };
            let Some(decl_member) = self
                .analysis
                .symbols
                .lookup_member_in_namespace(link.decl_symbol, &name)
            else {
                continue;
            };
            let impl_node = EffectNode::Symbol(impl_member);
            if !self.infos.contains_key(&impl_node) {
                continue;
            }
            let decl_keys = self.effective_requirements(&EffectNode::Symbol(decl_member));
            let impl_keys = self.aggregated_requirements(&impl_node);
            let missing = self.missing_implementation_capabilities(&decl_keys, &impl_keys, aliases);
            if missing.is_empty() {
                continue;
            }
            let display = missing
                .iter()
                .map(|key| self.display_key(key.clone()))
                .collect::<Vec<_>>()
                .join(", ");
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "implementation of `{name}` requires capability `{display}` that the `.d.tsp` declaration does not declare"
                ))
                .with_code("E4070")
                .with_primary(
                    self.span_of(&EffectNode::Symbol(decl_member)),
                    "declaration contract is missing this capability",
                )
                .with_secondary(
                    self.analysis.symbols.symbol(impl_member).decl_span,
                    "implementation requires it here",
                ),
            );
        }
    }

    pub(super) fn report_implementation_contract_gap(
        &mut self,
        link: &crate::ImplementationLink,
        missing: &[CapabilityKey],
    ) {
        let display = missing
            .iter()
            .map(|key| self.display_key(key.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        self.diagnostics.push(
            Diagnostic::error(format!(
                "implementation requires capability `{display}` that the `.d.tsp` declaration contract does not cover"
            ))
            .with_code("E4070")
            .with_primary(link.decl_span, "declaration contract is missing this capability")
            .with_secondary(link.target_span, "implementation requires it here"),
        );
    }
}
