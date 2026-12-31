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
use crate::ty::{CapabilityKey, MemberSig, Type, TypeArena, TypeId, TypeWorld};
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
    pub(crate) public: bool,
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
    pub(crate) infos: HashMap<EffectNode, CallableInfo>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) resolutions: HashMap<(ModuleId, NodeId), Vec<CapabilityResolution>>,
    pub(crate) closure_resolutions: HashMap<Span, Vec<CapabilityResolution>>,
    pub(crate) class_requirements: HashMap<SymbolId, BTreeSet<CapabilityKey>>,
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
            infos: HashMap::new(),
            edges: Vec::new(),
            resolutions: HashMap::new(),
            closure_resolutions: HashMap::new(),
            class_requirements: HashMap::new(),
            scoped: escape::ScopedTracker::default(),
            decl_depths: HashMap::new(),
        }
    }

    pub(crate) fn arena(&self) -> &'a TypeArena {
        &self.world.arena
    }

    pub(crate) fn callable_injects(
        &self,
        ty: TypeId,
        overload: Option<usize>,
    ) -> Vec<CapabilityKey> {
        callable_injects_in(self.arena(), ty, overload)
    }

    pub(crate) fn register_callable(
        &mut self,
        node: EffectNode,
        symbol: Option<SymbolId>,
        explicit: Vec<CapabilityKey>,
        public: bool,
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
                public,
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

    pub(crate) fn add_edge(
        &mut self,
        owner: &EffectNode,
        target: EffectNode,
        env: &LexicalEnv,
        module: ModuleId,
        node: NodeId,
        closure: bool,
    ) {
        self.edges.push(Edge {
            owner: owner.clone(),
            target,
            offers: env.offers.clone(),
            module,
            node,
            closure,
        });
    }

    pub(crate) fn propagate(&mut self) {
        loop {
            let mut changed = false;
            for edge in self.edges.clone() {
                let targets = if let Some(info) = self.infos.get(&edge.target) {
                    if info.public {
                        info.explicit.iter().cloned().collect::<Vec<_>>()
                    } else {
                        self.needs
                            .get(&edge.target)
                            .into_iter()
                            .flatten()
                            .cloned()
                            .collect()
                    }
                } else if let EffectNode::Symbol(symbol) = edge.target {
                    self.class_requirements
                        .get(&symbol)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect()
                } else {
                    self.needs
                        .get(&edge.target)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect()
                };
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
            if !changed {
                break;
            }
        }
    }

    fn check_public_contracts(&mut self) {
        for (node, info) in &self.infos {
            if !info.public {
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
            let display = missing
                .iter()
                .map(|key| self.display_key(key.clone()))
                .collect::<Vec<_>>()
                .join(", ");
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "exported callable has undeclared capability requirements `{display}`; add matching `@Inject(...)` to its declaration"
                ))
                .with_code("E4070")
                .with_primary(self.span_of(node), "missing capability contract"),
            );
        }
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
                    if !member_injects_subset(self.arena(), member, base_member) {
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

    fn finish(mut self) -> EffectsResult {
        self.propagate();
        self.check_public_contracts();
        self.check_overloads();
        self.check_overrides();
        self.diagnostics.extend(self.scoped.finish());

        let requirements = self
            .infos
            .iter()
            .filter_map(|(node, info)| {
                let symbol = info.symbol?;
                let mut keys: Vec<_> = self
                    .needs
                    .get(node)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                if info.public {
                    keys.retain(|key| info.explicit.contains(key));
                }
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

fn member_injects_subset(arena: &TypeArena, sub: &MemberSig, sup: &MemberSig) -> bool {
    let sub_keys = all_injects(arena, sub.ty);
    let sup_keys = all_injects(arena, sup.ty);
    sub_keys.is_subset(&sup_keys)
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
