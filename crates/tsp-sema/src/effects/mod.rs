//! Capability effect analysis for built-in `@Inject` / `@Provide`.
//!
//! The pass owns lexical provide scopes, call-graph aggregation, public
//! contracts, override checks, closure capture, and scoped escape diagnostics.
//! Its output is also the source of truth consumed by IR lowering: capability
//! keys never participate in ordinary parameter lists.

mod escape;
mod walk;

use std::collections::{BTreeSet, HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::NodeId;

use crate::check::TypeCheckResult;
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::{CapabilityKey, Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

pub use escape::ScopedBinding;

/// Where a call-site capability value comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilitySource {
    /// A `@Provide` in the current lexical scope.
    LocalProvide { symbol: SymbolId },
    /// A separate capability slot supplied to the enclosing callable.
    FunctionParameter { callable: Option<SymbolId> },
    /// A lexical provide captured when a closure was created.
    ClosureCapture { provider: SymbolId },
}

/// The binding selected for one exact capability key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityResolution {
    pub key: CapabilityKey,
    pub source: CapabilitySource,
}

/// Identity of one callable during aggregation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EffectNode {
    Symbol(SymbolId),
    Span(Span),
    /// Module top-level statements have no enclosing named callable. Calls
    /// still record their capability resolutions against this owner so IR
    /// lowering can evaluate the selected providers.
    Module(ModuleId),
}

#[derive(Clone, Debug)]
pub(crate) struct CallableInfo {
    pub(crate) symbol: Option<SymbolId>,
    pub(crate) explicit: BTreeSet<CapabilityKey>,
    /// `true` when this callable has no body in this compilation unit
    /// (`.d.tsp` declarations, `interface` members, signature-only methods).
    /// Its declared `@Inject(...)` keys are then the only contract source and
    /// always act as an upper bound.
    pub(crate) contract_only: bool,
}

impl CallableInfo {
    /// Whether `explicit` is an upper-bound contract for callers.
    ///
    /// A `.tsp` declaration that omits `@Inject(...)` has an empty `explicit`
    /// set and is therefore auto-aggregated: callers receive its full
    /// body-derived capability set. Declarations without a body and
    /// declarations that spell out `@Inject(...)` cap their contract at the
    /// declared keys.
    pub(crate) fn is_explicit_contract(&self) -> bool {
        self.contract_only || !self.explicit.is_empty()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Offer {
    pub(crate) symbol: SymbolId,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LexicalEnv {
    pub(crate) offers: HashMap<CapabilityKey, Offer>,
}

/// Output of the capability pass.
#[derive(Clone, Debug, Default)]
pub struct EffectsResult {
    pub diagnostics: DiagnosticBag,
    /// Effective requirements of each named callable.
    pub requirements: HashMap<SymbolId, Vec<CapabilityKey>>,
    /// Effective requirements of anonymous closures, keyed by expression span.
    pub closure_requirements: HashMap<Span, Vec<CapabilityKey>>,
    /// Constructor requirements of each class, including inherited injected
    /// fields.
    pub class_requirements: HashMap<SymbolId, Vec<CapabilityKey>>,
    /// Selected source for injected bindings and call sites.
    pub resolutions: HashMap<(ModuleId, NodeId), Vec<CapabilityResolution>>,
    /// Captures selected while analyzing each closure.
    pub closure_resolutions: HashMap<Span, Vec<CapabilityResolution>>,
}

impl EffectsResult {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.has_errors()
    }

    pub fn requirements_of(&self, symbol: SymbolId) -> &[CapabilityKey] {
        self.requirements.get(&symbol).map_or(&[], Vec::as_slice)
    }

    pub fn class_requirements_of(&self, symbol: SymbolId) -> &[CapabilityKey] {
        self.class_requirements
            .get(&symbol)
            .map_or(&[], Vec::as_slice)
    }

    pub fn closure_requirements_at(&self, span: Span) -> &[CapabilityKey] {
        self.closure_requirements
            .get(&span)
            .map_or(&[], Vec::as_slice)
    }

    pub fn resolutions_at(&self, module: ModuleId, node: NodeId) -> &[CapabilityResolution] {
        self.resolutions
            .get(&(module, node))
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub(crate) owner: EffectNode,
    pub(crate) target: EffectNode,
    pub(crate) offers: HashMap<CapabilityKey, Offer>,
    pub(crate) module: ModuleId,
    pub(crate) node: NodeId,
    pub(crate) span: Span,
    pub(crate) closure: bool,
}

pub(crate) struct Analyzer<'a> {
    pub(crate) analysis: &'a NameAnalysis,
    pub(crate) world: &'a TypeWorld,
    pub(crate) checked: &'a TypeCheckResult,
    pub(crate) diagnostics: DiagnosticBag,
    /// Effective requirements, seeded with explicit declaration keys.
    pub(crate) needs: HashMap<EffectNode, BTreeSet<CapabilityKey>>,
    /// Requirements discovered from bodies/injected bindings/calls. Public
    /// contract checks compare this set with the declared keys.
    pub(crate) derived: HashMap<EffectNode, BTreeSet<CapabilityKey>>,
    /// Call/binding spans where each derived capability was required.
    pub(crate) derived_sites: HashMap<(EffectNode, CapabilityKey), Vec<Span>>,
    pub(crate) infos: HashMap<EffectNode, CallableInfo>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) resolutions: HashMap<(ModuleId, NodeId), Vec<CapabilityResolution>>,
    pub(crate) closure_resolutions: HashMap<Span, Vec<CapabilityResolution>>,
    pub(crate) class_requirements: HashMap<SymbolId, BTreeSet<CapabilityKey>>,
    /// Capability keys declared directly on a class: class-head `@Inject(...)`,
    /// `@Inject readonly` field bindings, and constructor `@Inject(...)`.
    pub(crate) class_declared: HashMap<SymbolId, BTreeSet<CapabilityKey>>,
    /// Constructor effect nodes registered for each class.
    pub(crate) class_constructors: HashMap<SymbolId, Vec<EffectNode>>,
    pub(crate) scoped: escape::ScopedTracker,
    /// Lexical block depth at which a local binding was declared. Used to
    /// decide whether an assignment writes to an outer variable.
    pub(crate) decl_depths: HashMap<SymbolId, usize>,
}

impl<'a> Analyzer<'a> {
    pub(crate) fn new(
        analysis: &'a NameAnalysis,
        world: &'a TypeWorld,
        checked: &'a TypeCheckResult,
    ) -> Self {
        Self {
            analysis,
            world,
            checked,
            diagnostics: DiagnosticBag::new(),
            needs: HashMap::new(),
            derived: HashMap::new(),
            derived_sites: HashMap::new(),
            infos: HashMap::new(),
            edges: Vec::new(),
            resolutions: HashMap::new(),
            closure_resolutions: HashMap::new(),
            class_requirements: HashMap::new(),
            class_declared: HashMap::new(),
            class_constructors: HashMap::new(),
            scoped: escape::ScopedTracker::default(),
            decl_depths: HashMap::new(),
        }
    }

    pub(crate) fn arena(&self) -> &'a TypeArena {
        &self.world.arena
    }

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

    pub(crate) fn is_declaration_file(&self, module: ModuleId) -> bool {
        self.analysis.modules.module(module).is_declaration_file
    }

    /// Capability keys that flow into a caller of `node`.
    ///
    /// Explicit contracts act as an upper bound; auto-aggregated callables
    /// expose everything discovered in their body.
    pub(crate) fn effective_requirements(&self, node: &EffectNode) -> BTreeSet<CapabilityKey> {
        if let Some(info) = self.infos.get(node) {
            if info.is_explicit_contract() {
                return info.explicit.clone();
            }
            return self.needs.get(node).cloned().unwrap_or_default();
        }
        if let EffectNode::Symbol(symbol) = node {
            if let Some(keys) = self.class_requirements.get(symbol) {
                return keys.clone();
            }
        }
        self.needs.get(node).cloned().unwrap_or_default()
    }

    /// Every capability a callable body actually needs, including capabilities
    /// that exceed an explicit contract. Used when checking `.d.tsp` contract
    /// coverage of an implementation body.
    pub(crate) fn aggregated_requirements(&self, node: &EffectNode) -> BTreeSet<CapabilityKey> {
        match node {
            EffectNode::Symbol(symbol) if !self.infos.contains_key(node) => self
                .class_requirements
                .get(symbol)
                .cloned()
                .unwrap_or_default(),
            _ => self.needs.get(node).cloned().unwrap_or_default(),
        }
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

    fn record_derived_site(&mut self, owner: &EffectNode, key: &CapabilityKey, span: Span) {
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
        self.edges.push(Edge {
            owner: owner.clone(),
            target,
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
            changed |= self.refresh_class_requirements();
            if !changed {
                break;
            }
        }
    }

    /// Recomputes every class's constructor requirement set from its declared
    /// injections, constructor body needs, and inherited requirements.
    fn refresh_class_requirements(&mut self) -> bool {
        let classes: Vec<SymbolId> = self.class_declared.keys().copied().collect();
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

    fn collect_class_requirements(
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
        if let Some(info) = self.world.registry.class(class) {
            if let Some(base) = info.base_class {
                if let Type::Nominal { symbol, .. } = self.arena().get(base) {
                    keys.extend(self.collect_class_requirements(*symbol, seen));
                }
            }
        }
        keys
    }

    fn check_explicit_contracts(&mut self) {
        for (node, info) in &self.infos {
            // A `.tsp` declaration that omits `@Inject(...)` is auto-aggregated
            // and therefore has no declared contract to exceed.
            if !info.is_explicit_contract() {
                continue;
            }
            let missing: Vec<_> = self
                .derived
                .get(node)
                .into_iter()
                .flatten()
                .filter(|key| !info.explicit.contains(*key))
                .cloned()
                .collect();
            if missing.is_empty() {
                continue;
            }
            let decl_span = self.span_of(node);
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
    fn check_module_requirements(&mut self) {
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

    /// A `.d.tsp` declaration is the public capability contract of its linked
    /// `.tsp` implementation. The implementation body must not require more.
    fn check_implementation_contracts(&mut self) {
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
    fn link_aliases(&self, links: &[crate::ImplementationLink]) -> HashMap<SymbolId, SymbolId> {
        let mut aliases: HashMap<SymbolId, SymbolId> = links
            .iter()
            .map(|link| (link.decl_symbol, link.target_symbol))
            .collect();
        // Interfaces, enums and type aliases mirrored into the `.d.tsp` have no
        // `@Implementation` link of their own. Pair them with the same-named
        // declaration in the linked implementation module so capability keys
        // naming either copy compare equal.
        let mut module_pairs: HashSet<(ModuleId, ModuleId)> = links
            .iter()
            .map(|link| (link.decl_module, link.target_module))
            .collect();
        let pairs: Vec<_> = module_pairs.drain().collect();
        for (decl_module, target_module) in pairs {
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
        let keys: Vec<SymbolId> = aliases.keys().copied().collect();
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

    fn missing_implementation_capabilities(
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
                        && self.types_match_modulo_links(contract.ty, key.ty, aliases, 0)
                })
            })
            .cloned()
            .collect()
    }

    fn types_match_modulo_links(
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

    fn check_class_implementation_contract(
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

    fn report_implementation_contract_gap(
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

    fn check_overloads(&mut self) {
        let mut symbols: HashSet<SymbolId> =
            self.infos.values().filter_map(|info| info.symbol).collect();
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

    fn check_overrides(&mut self) {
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
                for (name, member) in &info.members {
                    let Some(base_member) = base_members.get(name) else {
                        continue;
                    };
                    let sub_keys = self.member_effective_requirements(class, name, member.ty);
                    let sup_keys = self.member_effective_requirements(base, name, base_member.ty);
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
    fn member_effective_requirements(
        &self,
        owner: SymbolId,
        name: &str,
        fallback_ty: TypeId,
    ) -> BTreeSet<CapabilityKey> {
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
        all_injects(self.arena(), fallback_ty)
    }

    fn finish(mut self) -> EffectsResult {
        self.propagate();
        self.check_explicit_contracts();
        self.check_module_requirements();
        self.check_implementation_contracts();
        self.check_overloads();
        self.check_overrides();
        self.diagnostics.extend(self.scoped.finish());

        let requirements = self
            .infos
            .iter()
            .filter_map(|(node, info)| {
                let symbol = info.symbol?;
                let mut keys: Vec<_> = if info.is_explicit_contract() {
                    info.explicit.iter().cloned().collect()
                } else {
                    self.needs
                        .get(node)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect()
                };
                keys.sort();
                keys.dedup();
                Some((symbol, keys))
            })
            .collect();
        let closure_requirements = self
            .needs
            .iter()
            .filter_map(|(node, keys)| {
                let EffectNode::Span(span) = node else {
                    return None;
                };
                let mut keys: Vec<_> = keys.iter().cloned().collect();
                keys.sort();
                keys.dedup();
                Some((*span, keys))
            })
            .collect();
        let class_requirements = self
            .class_requirements
            .into_iter()
            .map(|(symbol, keys)| (symbol, keys.into_iter().collect()))
            .collect();
        EffectsResult {
            diagnostics: self.diagnostics,
            requirements,
            closure_requirements,
            class_requirements,
            resolutions: self.resolutions,
            closure_resolutions: self.closure_resolutions,
        }
    }

    fn span_of(&self, node: &EffectNode) -> Span {
        match node {
            EffectNode::Symbol(symbol) => self.analysis.symbols.symbol(*symbol).decl_span,
            EffectNode::Span(span) => *span,
            EffectNode::Module(module) => self.analysis.modules.modules[module.0 as usize].ast.span,
        }
    }

    fn display_key(&self, key: CapabilityKey) -> String {
        let tag = key
            .tag
            .as_ref()
            .map(|tag| format!(", \"{tag}\""))
            .unwrap_or_default();
        format!(
            "({}{tag})",
            self.arena().display(key.ty, &self.analysis.symbols)
        )
    }

    fn overload_explicit_sets(&self, symbol: SymbolId) -> Vec<BTreeSet<CapabilityKey>> {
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

pub(crate) fn callable_injects_in(
    arena: &TypeArena,
    ty: TypeId,
    overload: Option<usize>,
) -> Vec<CapabilityKey> {
    match arena.get(ty) {
        Type::Callable(callable) => callable.injects.clone(),
        Type::OverloadSet(signatures) => {
            if let Some(index) = overload {
                signatures
                    .get(index)
                    .map_or_else(Vec::new, |ty| callable_injects_in(arena, *ty, None))
            } else {
                let mut keys = Vec::new();
                for signature in signatures {
                    keys.extend(callable_injects_in(arena, *signature, None));
                }
                keys.sort();
                keys.dedup();
                keys
            }
        }
        Type::Union(items) | Type::Intersection(items) => {
            let mut keys = Vec::new();
            for item in items {
                keys.extend(callable_injects_in(arena, *item, overload));
            }
            keys.sort();
            keys.dedup();
            keys
        }
        Type::ConstructorOf(symbol) => {
            let keys = arena.get(ty).clone();
            let _ = keys;
            // Constructor signatures are carried by the nominal registry; the
            // callers that need them use the constructor-specific path.
            let _ = symbol;
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn all_injects(arena: &TypeArena, ty: TypeId) -> BTreeSet<CapabilityKey> {
    callable_injects_in(arena, ty, None).into_iter().collect()
}

/// Runs the mutable post-pass and updates inferred private/closure callable
/// types for later consumers.
pub(crate) fn check_effects_mut(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) -> EffectsResult {
    let result = walk::analyze(analysis, world, checked);
    apply_aggregated_types(&result, world, checked);
    result
}

/// Runs the pass against borrowed snapshots without mutating the semantic
/// tables.
pub fn check_effects(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> EffectsResult {
    walk::analyze(analysis, world, checked)
}

fn apply_aggregated_types(
    result: &EffectsResult,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) {
    let old_arena = world.arena.clone();
    let symbols: Vec<_> = checked.binding_types.keys().copied().collect();
    for symbol in symbols {
        let Some(&ty) = checked.binding_types.get(&symbol) else {
            continue;
        };
        let mut changed = false;
        let new_ty = match old_arena.get(ty).clone() {
            Type::Callable(mut callable) => {
                if let Some(keys) = result.requirements.get(&symbol) {
                    if callable.injects != *keys {
                        callable.injects = keys.clone();
                        changed = true;
                    }
                }
                world.arena.intern(Type::Callable(callable))
            }
            Type::OverloadSet(signatures) => {
                // Each overload signature independently carries its declared
                // capability list. The implementation body is checked against
                // their intersection by the effects pass.
                let _ = signatures;
                continue;
            }
            _ => continue,
        };
        if changed {
            checked.binding_types.insert(symbol, new_ty);
            world.value_types.insert(symbol, new_ty);
        }
    }

    let expressions: Vec<_> = checked.expr_types.keys().copied().collect();
    for (module, node) in expressions {
        let Some(&ty) = checked.expr_types.get(&(module, node)) else {
            continue;
        };
        let Type::Callable(mut callable) = old_arena.get(ty).clone() else {
            continue;
        };
        let Some(&span) = checked.expr_spans.get(&(module, node)) else {
            continue;
        };
        let Some(keys) = result.closure_requirements.get(&span) else {
            continue;
        };
        if callable.injects != *keys {
            callable.injects = keys.clone();
            let new_ty = world.arena.intern(Type::Callable(callable));
            checked.expr_types.insert((module, node), new_ty);
        }
    }
}
