//! Capability requirement propagation and class-constructor aggregation.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::NodeId;

use super::{
    Analyzer, CallableInfo, CapabilityKey, CapabilityResolution, CapabilitySource, Edge,
    EffectNode, LexicalEnv,
};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::Type;

impl Analyzer<'_> {
    pub(crate) fn register_callable(
        &mut self,
        node: EffectNode,
        symbol: Option<SymbolId>,
        explicit: Vec<CapabilityKey>,
        contract_only: bool,
    ) {
        let explicit: BTreeSet<_> = explicit.into_iter().collect();
        self.needs
            .entry(node.clone())
            .or_default()
            .extend(explicit.iter().cloned());
        self.infos.insert(
            node.clone(),
            CallableInfo {
                symbol,
                explicit,
                contract_only,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_requirement(
        &mut self,
        owner: &EffectNode,
        key: CapabilityKey,
        env: &LexicalEnv,
        module: ModuleId,
        node: NodeId,
        site_span: Span,
        closure: bool,
        record: bool,
    ) {
        // An enclosing `try ... catch (Eff.op(...), resume)` handles this
        // operation; the requirement does not escape that `try`.
        if self.is_effect_handled(&key) {
            return;
        }
        let resolution = env.offers.get(&key).map(|offer| {
            let source = if closure {
                CapabilitySource::ClosureCapture {
                    provider: offer.symbol,
                }
            } else {
                CapabilitySource::LocalProvide {
                    symbol: offer.symbol,
                }
            };
            CapabilityResolution {
                key: key.clone(),
                source,
            }
        });
        if let Some(resolution) = resolution {
            if record {
                self.resolutions
                    .entry((module, node))
                    .or_default()
                    .push(resolution.clone());
                if closure {
                    if let EffectNode::Span(span) = owner {
                        self.closure_resolutions
                            .entry(*span)
                            .or_default()
                            .push(resolution);
                    }
                }
            }
            return;
        }
        self.needs
            .entry(owner.clone())
            .or_default()
            .insert(key.clone());
        self.derived
            .entry(owner.clone())
            .or_default()
            .insert(key.clone());
        self.record_derived_site(owner, &key, site_span);
        if record {
            let callable = match owner {
                EffectNode::Symbol(symbol) => Some(*symbol),
                EffectNode::Span(_) | EffectNode::Module(_) => None,
            };
            self.resolutions
                .entry((module, node))
                .or_default()
                .push(CapabilityResolution {
                    key,
                    source: CapabilitySource::FunctionParameter { callable },
                });
        }
    }

    pub(super) fn record_derived_site(
        &mut self,
        owner: &EffectNode,
        key: &CapabilityKey,
        span: Span,
    ) {
        let sites = self
            .derived_sites
            .entry((owner.clone(), key.clone()))
            .or_default();
        if !sites.contains(&span) {
            sites.push(span);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_edge(
        &mut self,
        owner: &EffectNode,
        target: EffectNode,
        env: &LexicalEnv,
        module: ModuleId,
        node: NodeId,
        span: Span,
        closure: bool,
    ) {
        self.add_edge_subtracted(
            owner,
            target,
            BTreeSet::new(),
            env,
            module,
            node,
            span,
            closure,
        );
    }

    /// Runs `walk` with the active `try` handler suppression stack saved and
    /// cleared. Handler subtraction applies at the dynamic call site inside
    /// the `try`, not permanently inside a nested callable definition: a
    /// closure created inside a handled `try` still carries its own
    /// requirements if it escapes and is called outside the `try`.
    pub(super) fn without_handled_effects<T>(&mut self, walk: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::take(&mut self.handled_effects);
        let result = walk(self);
        self.handled_effects = saved;
        result
    }

    /// Adds an edge whose forwarded requirements subtract `subtracted`
    /// (`injects(arg) \ injects(param_type)`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_edge_subtracted(
        &mut self,
        owner: &EffectNode,
        target: EffectNode,
        subtracted: BTreeSet<CapabilityKey>,
        env: &LexicalEnv,
        module: ModuleId,
        node: NodeId,
        span: Span,
        closure: bool,
    ) {
        let suppressed: BTreeSet<CapabilityKey> =
            self.handled_effects.iter().flatten().cloned().collect();
        self.edges.push(Edge {
            owner: owner.clone(),
            target,
            suppressed,
            subtracted,
            offers: env.offers.clone(),
            module,
            node,
            span,
            closure,
        });
    }

    pub(crate) fn propagate(&mut self) {
        loop {
            let mut changed = false;
            for edge in self.edges.clone() {
                let targets: Vec<CapabilityKey> = self
                    .effective_requirements(&edge.target)
                    .into_iter()
                    .collect();
                for key in targets {
                    if edge.suppressed.contains(&key) {
                        continue;
                    }
                    if self.key_subtracted(&key, &edge.subtracted) {
                        continue;
                    }
                    if let Some(offer) = edge.offers.get(&key) {
                        let source = if edge.closure {
                            CapabilitySource::ClosureCapture {
                                provider: offer.symbol,
                            }
                        } else {
                            CapabilitySource::LocalProvide {
                                symbol: offer.symbol,
                            }
                        };
                        let resolution = CapabilityResolution {
                            key: key.clone(),
                            source,
                        };
                        let entry = self
                            .resolutions
                            .entry((edge.module, edge.node))
                            .or_default();
                        if !entry.contains(&resolution) {
                            entry.push(resolution.clone());
                        }
                        if edge.closure {
                            if let EffectNode::Span(span) = &edge.owner {
                                let entry = self.closure_resolutions.entry(*span).or_default();
                                if !entry.contains(&resolution) {
                                    entry.push(resolution);
                                }
                            }
                        }
                        continue;
                    }
                    changed |= self
                        .needs
                        .entry(edge.owner.clone())
                        .or_default()
                        .insert(key.clone());
                    self.derived
                        .entry(edge.owner.clone())
                        .or_default()
                        .insert(key.clone());
                    self.record_derived_site(&edge.owner, &key, edge.span);
                    let callable = match edge.owner {
                        EffectNode::Symbol(symbol) => Some(symbol),
                        EffectNode::Span(_) | EffectNode::Module(_) => None,
                    };
                    let resolution = CapabilityResolution {
                        key,
                        source: CapabilitySource::FunctionParameter { callable },
                    };
                    let entry = self
                        .resolutions
                        .entry((edge.module, edge.node))
                        .or_default();
                    if !entry.contains(&resolution) {
                        entry.push(resolution);
                    }
                }
            }
            changed |= self.propagate_class_initializers();
            changed |= self.refresh_class_requirements();
            if !changed {
                break;
            }
        }
    }

    /// Instance field initializers execute on every construction path, so
    /// their capabilities belong to every constructor of the class. An
    /// explicit constructor contract must therefore mention them as well.
    pub(super) fn propagate_class_initializers(&mut self) -> bool {
        let classes: Vec<SymbolId> = self
            .class_initializers
            .keys()
            .filter(|class| self.class_constructors.contains_key(class))
            .copied()
            .collect();
        let mut changed = false;
        for class in classes {
            let Some(initializers) = self.class_initializers.get(&class).cloned() else {
                continue;
            };
            let Some(constructors) = self.class_constructors.get(&class).cloned() else {
                continue;
            };
            let mut required: BTreeMap<CapabilityKey, Vec<Span>> = BTreeMap::new();
            for initializer in initializers {
                for key in self.effective_requirements(&initializer) {
                    let sites = self
                        .derived_sites
                        .get(&(initializer.clone(), key.clone()))
                        .cloned()
                        .unwrap_or_default();
                    required.entry(key).or_default().extend(sites);
                }
            }
            for constructor in constructors {
                for (key, sites) in &required {
                    changed |= self
                        .needs
                        .entry(constructor.clone())
                        .or_default()
                        .insert(key.clone());
                    changed |= self
                        .derived
                        .entry(constructor.clone())
                        .or_default()
                        .insert(key.clone());
                    for span in sites {
                        let recorded = self
                            .derived_sites
                            .entry((constructor.clone(), key.clone()))
                            .or_default();
                        if !recorded.contains(span) {
                            recorded.push(*span);
                            changed = true;
                        }
                    }
                }
            }
        }
        changed
    }

    /// Recomputes every class's constructor requirement set from its declared
    /// injections, constructor body needs, and inherited requirements.
    pub(super) fn refresh_class_requirements(&mut self) -> bool {
        let mut classes: Vec<SymbolId> = self.class_declared.keys().copied().collect();
        classes.sort_by_key(|class| class.0);
        let mut changed = false;
        for class in classes {
            let mut seen = HashSet::new();
            let keys = self.collect_class_requirements(class, &mut seen);
            if self.class_requirements.get(&class) != Some(&keys) {
                self.class_requirements.insert(class, keys);
                changed = true;
            }
        }
        changed
    }

    pub(super) fn collect_class_requirements(
        &self,
        class: SymbolId,
        seen: &mut HashSet<SymbolId>,
    ) -> BTreeSet<CapabilityKey> {
        if !seen.insert(class) {
            return BTreeSet::new();
        }
        let mut keys = self.class_declared.get(&class).cloned().unwrap_or_default();
        if let Some(constructors) = self.class_constructors.get(&class) {
            for constructor in constructors {
                keys.extend(self.effective_requirements(constructor));
            }
        }
        if let Some(initializers) = self.class_initializers.get(&class) {
            for initializer in initializers {
                keys.extend(self.effective_requirements(initializer));
            }
        }
        if let Some(info) = self.world.registry.class(class) {
            if let Some(base) = info.base_class {
                if let Type::Nominal { symbol, .. } = self.arena().get(base) {
                    keys.extend(self.collect_class_requirements(*symbol, seen));
                }
            }
        }
        keys
    }
}
