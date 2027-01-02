//! Capability contract, overload, and override diagnostics.

use std::collections::{BTreeSet, HashSet};

use tsp_diagnostics::{Diagnostic, Span};

use super::{all_injects, AccessorKind, Analyzer, CapabilityKey, EffectNode};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::Type;

impl Analyzer<'_> {
    pub(super) fn check_explicit_contracts(&mut self) {
        // `infos` is a `HashMap`, so visit callables in source order to keep
        // diagnostic emission deterministic.
        let mut nodes: Vec<EffectNode> = self.infos.keys().cloned().collect();
        nodes.sort_by_key(|node| self.node_sort_key(node));
        for node in nodes {
            let Some(info) = self.infos.get(&node).cloned() else {
                continue;
            };
            // A `.tsp` declaration that omits `@Inject(...)` is auto-aggregated
            // and therefore has no declared contract to exceed.
            if !info.is_explicit_contract() {
                continue;
            }
            let missing: Vec<_> = self
                .derived
                .get(&node)
                .into_iter()
                .flatten()
                .filter(|key| !info.explicit.contains(*key))
                .cloned()
                .collect();
            if missing.is_empty() {
                continue;
            }
            let decl_span = self.span_of(&node);
            let mut by_site: std::collections::BTreeMap<
                (u32, u32, u32),
                (Span, Vec<CapabilityKey>),
            > = std::collections::BTreeMap::new();
            let mut fallback = Vec::new();
            for key in missing {
                if let Some(sites) = self.derived_sites.get(&(node.clone(), key.clone())) {
                    for &span in sites {
                        let entry = by_site
                            .entry((span.source.0, span.start, span.end))
                            .or_insert_with(|| (span, Vec::new()));
                        if !entry.1.contains(&key) {
                            entry.1.push(key.clone());
                        }
                    }
                } else {
                    fallback.push(key);
                }
            }
            for (_, (site_span, keys)) in by_site {
                let display = keys
                    .iter()
                    .map(|key| self.display_key(key.clone()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut diagnostic = Diagnostic::error(format!(
                    "missing capability `{display}` at this call site; `@Provide` it in scope or add it to the declaration's `@Inject(...)` contract"
                ))
                .with_code("E4070")
                .with_primary(site_span, format!("requires `{display}`"));
                if site_span != decl_span {
                    diagnostic = diagnostic.with_secondary(
                        decl_span,
                        "explicit `@Inject(...)` contract does not include this capability",
                    );
                }
                self.diagnostics.push(diagnostic);
            }
            if !fallback.is_empty() {
                let display = fallback
                    .iter()
                    .map(|key| self.display_key(key.clone()))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "declaration requires capabilities `{display}` beyond its explicit `@Inject(...)` contract; add them to the declaration or `@Provide` them in scope"
                    ))
                    .with_code("E4070")
                    .with_primary(decl_span, "missing capability contract"),
                );
            }
        }
    }

    /// Module top-level statements have no enclosing callable to carry their
    /// capability needs. Any need that remains unresolved at module scope must
    /// be reported at the top-level call site.
    pub(super) fn check_module_requirements(&mut self) {
        let modules: Vec<ModuleId> = self.analysis.modules.iter().map(|m| m.id).collect();
        for module in modules {
            let node = EffectNode::Module(module);
            let Some(keys) = self.needs.get(&node).cloned() else {
                continue;
            };
            if keys.is_empty() {
                continue;
            }
            let module_span = self.span_of(&node);
            let mut by_site: std::collections::BTreeMap<
                (u32, u32, u32),
                (Span, Vec<CapabilityKey>),
            > = std::collections::BTreeMap::new();
            let mut fallback = Vec::new();
            for key in keys {
                if let Some(sites) = self.derived_sites.get(&(node.clone(), key.clone())) {
                    for &span in sites {
                        let entry = by_site
                            .entry((span.source.0, span.start, span.end))
                            .or_insert_with(|| (span, Vec::new()));
                        if !entry.1.contains(&key) {
                            entry.1.push(key.clone());
                        }
                    }
                } else {
                    fallback.push(key);
                }
            }
            for (_, (site_span, keys)) in by_site {
                let display = keys
                    .iter()
                    .map(|key| self.display_key(key.clone()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut diagnostic = Diagnostic::error(format!(
                    "missing capability `{display}` at this top-level call site; `@Provide` it in the module scope"
                ))
                .with_code("E4070")
                .with_primary(site_span, format!("requires `{display}`"));
                let mut secondary_seen = HashSet::new();
                for edge in &self.edges {
                    if edge.owner != node || edge.span != site_span {
                        continue;
                    }
                    for key in &keys {
                        if let Some(origins) =
                            self.derived_sites.get(&(edge.target.clone(), key.clone()))
                        {
                            let key_display = self.display_key(key.clone());
                            for &origin_span in origins {
                                if origin_span != site_span
                                    && secondary_seen.insert((
                                        origin_span.source.0,
                                        origin_span.start,
                                        origin_span.end,
                                    ))
                                {
                                    diagnostic = diagnostic.with_secondary(
                                        origin_span,
                                        format!("capability `{key_display}` required here"),
                                    );
                                }
                            }
                        }
                    }
                }
                self.diagnostics.push(diagnostic);
            }
            if !fallback.is_empty() {
                let display = fallback
                    .iter()
                    .map(|key| self.display_key(key.clone()))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "module top-level statements require capabilities `{display}`; `@Provide` them in the module scope"
                    ))
                    .with_code("E4070")
                    .with_primary(module_span, "unresolved module-level capability requirement"),
                );
            }
        }
    }

    pub(super) fn check_overloads(&mut self) {
        let mut symbols: Vec<SymbolId> =
            self.infos.values().filter_map(|info| info.symbol).collect();
        symbols.sort_by_key(|symbol| self.node_sort_key(&EffectNode::Symbol(*symbol)));
        symbols.dedup();
        symbols.retain(|symbol| self.analysis.symbols.symbol(*symbol).overloads.len() > 1);
        for symbol in symbols {
            let mut intersection: Option<BTreeSet<CapabilityKey>> = None;
            // The implementation body requirements must be accepted by every
            // overload. Explicit keys on each overload were already lowered
            // into its callable type; use the best available broad set when a
            // declaration node has no checked type record.
            let explicit_sets = self.overload_explicit_sets(symbol);
            if explicit_sets.iter().all(BTreeSet::is_empty) {
                // Overloads that omit `@Inject(...)` are auto-aggregated: the
                // implementation body's needs become the shared contract.
                continue;
            }
            if !explicit_sets.is_empty() {
                intersection = explicit_sets
                    .into_iter()
                    .reduce(|a, b| a.intersection(&b).cloned().collect());
            }
            let allowed = intersection.unwrap_or_default();
            if let Some(extra) = self
                .derived
                .get(&EffectNode::Symbol(symbol))
                .into_iter()
                .flatten()
                .find(|key| !allowed.contains(*key))
            {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "overload implementation requires `{}` which is not required by every overload signature",
                        self.display_key(extra.clone())
                    ))
                    .with_code("E4071")
                    .with_primary(
                        self.analysis.symbols.symbol(symbol).decl_span,
                        "implementation capability exceeds the overload intersection",
                    ),
                );
            }
        }
    }

    pub(super) fn check_overrides(&mut self) {
        let classes: Vec<_> = self
            .analysis
            .symbols
            .iter_symbols()
            .filter(|symbol| symbol.kind == crate::SymbolKind::Class)
            .map(|symbol| symbol.id)
            .collect();
        for class in classes {
            let Some(info) = self.world.registry.class(class).cloned() else {
                continue;
            };
            let mut supers = Vec::new();
            if let Some(base) = info.base_class {
                supers.push(base);
            }
            supers.extend(info.implements.iter().copied());
            for super_ty in supers {
                let Type::Nominal { symbol: base, .. } = self.arena().get(super_ty).clone() else {
                    continue;
                };
                let base_members = self
                    .world
                    .registry
                    .class(base)
                    .map(|info| &info.members)
                    .or_else(|| {
                        self.world
                            .registry
                            .interface(base)
                            .map(|info| &info.members)
                    });
                let Some(base_members) = base_members else {
                    continue;
                };
                let mut member_names: Vec<&String> = info.members.keys().collect();
                member_names.sort();
                for name in member_names {
                    let member = &info.members[name];
                    let Some(base_member) = base_members.get(name) else {
                        continue;
                    };
                    let sub_keys = self.member_effective_requirements(class, name, member);
                    let sup_keys = self.member_effective_requirements(base, name, base_member);
                    if !sub_keys.is_subset(&sup_keys) {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "override of `{name}` requires capabilities not required by its overridden declaration"
                            ))
                            .with_code("E4072")
                            .with_primary(
                                self.analysis.symbols.symbol(class).decl_span,
                                "override adds capability requirements",
                            ),
                        );
                    }
                }
            }
        }
    }

    /// Effective capability set of one class or interface member, preferring
    /// the aggregated effect analysis over the declared callable type.
    pub(super) fn member_effective_requirements(
        &self,
        owner: SymbolId,
        name: &str,
        member: &crate::ty::MemberSig,
    ) -> BTreeSet<CapabilityKey> {
        if member.is_accessor {
            let mut keys = BTreeSet::new();
            let mut found = false;
            for (kind, present) in [
                (AccessorKind::Getter, member.read_ty.is_some()),
                (AccessorKind::Setter, member.write_ty.is_some()),
            ] {
                if !present {
                    continue;
                }
                if let Some(node) = self.accessor_nodes.get(&(owner, name.to_string(), kind)) {
                    found = true;
                    keys.extend(self.effective_requirements(node));
                }
            }
            if found {
                return keys;
            }
        }
        if let Some(symbol) = self
            .analysis
            .symbols
            .lookup_member_in_namespace(owner, name)
        {
            let node = EffectNode::Symbol(symbol);
            if self.infos.contains_key(&node) {
                return self.effective_requirements(&node);
            }
        }
        all_injects(self.arena(), &self.world.registry, member.ty)
    }

    pub(super) fn overload_explicit_sets(&self, symbol: SymbolId) -> Vec<BTreeSet<CapabilityKey>> {
        let Some(ty) = self
            .checked
            .binding_types
            .get(&symbol)
            .copied()
            .or_else(|| self.world.value_types.get(&symbol).copied())
        else {
            return Vec::new();
        };
        match self.arena().get(ty) {
            Type::OverloadSet(signatures) => signatures
                .iter()
                .filter_map(|signature| match self.arena().get(*signature) {
                    Type::Callable(callable) => Some(callable.injects.iter().cloned().collect()),
                    _ => None,
                })
                .collect(),
            Type::Callable(callable) => vec![callable.injects.iter().cloned().collect()],
            _ => Vec::new(),
        }
    }
}
