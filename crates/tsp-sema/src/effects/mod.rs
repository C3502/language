//! Capability effect analysis for built-in `@Inject` / `@Provide`.
//!
//! The pass owns lexical provide scopes, call-graph aggregation, public
//! contracts, override checks, closure capture, and scoped escape diagnostics.
//! Its output is also the source of truth consumed by IR lowering: capability
//! keys never participate in ordinary parameter lists.

mod contracts;
mod escape;
mod generator_scope;
mod implementation;
mod propagate;
mod scoped_promise;
mod walk;
mod walk_decl;
mod walk_expr;
mod walk_stmt;
mod walk_support;
mod walk_symbols;

use std::collections::{BTreeSet, HashMap, HashSet};

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::NodeId;

use crate::check::TypeCheckResult;
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::{CapabilityKey, Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

pub use escape::ScopedBinding;

/// Which accessor direction of a property is being read or written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessorKind {
    Getter,
    Setter,
}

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
    /// Effective requirements of each class/interface getter and setter,
    /// keyed by owning symbol, property name, and accessor direction.
    pub accessor_requirements: HashMap<(SymbolId, String, AccessorKind), Vec<CapabilityKey>>,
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

    pub fn accessor_requirements_of(
        &self,
        owner: SymbolId,
        name: &str,
        kind: AccessorKind,
    ) -> &[CapabilityKey] {
        self.accessor_requirements
            .get(&(owner, name.to_string(), kind))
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
    /// Effect operation keys handled by an enclosing `try` whose body
    /// contains this edge; they are not propagated to the owner.
    pub(crate) suppressed: BTreeSet<CapabilityKey>,
    /// Capability/effect keys handled by the callee's parameter contract
    /// (`@Inject(Eff)` on the parameter type). Callback requirements covered
    /// here are subtracted from what is forwarded to the owner
    /// (`injects(arg) \ injects(param_type)`).
    pub(crate) subtracted: BTreeSet<CapabilityKey>,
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
    /// Capability keys declared directly on a class: `@Inject readonly` field
    /// bindings (constructor contracts are aggregated from their effect
    /// nodes).
    pub(crate) class_declared: HashMap<SymbolId, BTreeSet<CapabilityKey>>,
    /// Constructor effect nodes registered for each class.
    pub(crate) class_constructors: HashMap<SymbolId, Vec<EffectNode>>,
    /// Effect nodes of getter/setter accessors, keyed by owning class or
    /// interface symbol, property name, and direction.
    pub(crate) accessor_nodes: HashMap<(SymbolId, String, AccessorKind), EffectNode>,
    /// Effect nodes created for instance field initializers, keyed by class.
    pub(crate) class_initializers: HashMap<SymbolId, Vec<EffectNode>>,
    pub(crate) scoped: escape::ScopedTracker,
    /// Lexical block depth at which a local binding was declared. Used to
    /// decide whether an assignment writes to an outer variable.
    pub(crate) decl_depths: HashMap<SymbolId, usize>,
    /// Parameter symbols whose callback effects are forwarded to the caller
    /// through the enclosing declaration's `@Forward` contract. Invoking or
    /// forwarding one of these parameters must not add the callback's concrete
    /// capability requirements to the enclosing body.
    pub(crate) inject_param_symbols: HashMap<EffectNode, HashSet<SymbolId>>,
    /// Modules that declare at least one `using` / `await using` binding.
    /// The `Scoped Promise` pass only needs to walk these modules.
    pub(crate) using_modules: HashSet<ModuleId>,
    /// Source spans of `using` / `await using` declarations, grouped by module.
    /// The `Scoped Promise` pass uses these to skip subtrees that cannot
    /// introduce a scoped resource.
    pub(crate) using_spans: HashMap<ModuleId, Vec<Span>>,
    /// Stack of operation keys handled by `try` blocks whose body is being
    /// walked. Requirements for these keys are eliminated from the try body.
    pub(crate) handled_effects: Vec<BTreeSet<CapabilityKey>>,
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
            accessor_nodes: HashMap::new(),
            class_initializers: HashMap::new(),
            scoped: escape::ScopedTracker::default(),
            decl_depths: HashMap::new(),
            inject_param_symbols: HashMap::new(),
            using_modules: HashSet::new(),
            using_spans: HashMap::new(),
            handled_effects: Vec::new(),
        }
    }

    /// Whether an enclosing `try` handles `key` (an effect operation key, or
    /// a whole-effect requirement from a `with` effect row that the handler
    /// intercepts).
    pub(crate) fn is_effect_handled(&self, key: &CapabilityKey) -> bool {
        self.handled_effects
            .iter()
            .any(|handled| self.key_subtracted(key, handled))
    }

    /// Whether `key` is covered by a capability/effect contract in `handled`.
    ///
    /// Exact keys always match. An `effect` entry covers every operation of
    /// that effect type (including operations inherited from parent effects),
    /// so `@Inject(AskConfirm)` subtracts both `(AskConfirm, "confirm")` and
    /// any inherited parent operation keys.
    pub(crate) fn key_subtracted(
        &self,
        key: &CapabilityKey,
        handled: &BTreeSet<CapabilityKey>,
    ) -> bool {
        if handled.is_empty() {
            return false;
        }
        if handled.contains(key) {
            return true;
        }
        let Some(key_symbol) = nominal_type_symbol(self.arena(), key.ty) else {
            return false;
        };
        if !self.world.registry.is_effect(key_symbol) {
            return false;
        }
        for candidate in handled {
            if candidate.tag.is_some() || key.tag.is_some() {
                continue;
            }
            let Some(candidate_symbol) = nominal_type_symbol(self.arena(), candidate.ty) else {
                continue;
            };
            if !self.world.registry.is_effect(candidate_symbol) {
                continue;
            }
            if let (Some(candidate_op), Some(key_op)) = (&candidate.operation, &key.operation) {
                if candidate_op != key_op {
                    continue;
                }
            }
            if self.effect_type_covers(candidate.ty, candidate_symbol, key.ty, key_symbol) {
                return true;
            }
        }
        false
    }

    /// `candidate` (an effect type in a parameter contract) covers `key` when
    /// the two instantiated effect types are identical, or when `candidate` is
    /// a strict ancestor effect of `key`.
    fn effect_type_covers(
        &self,
        candidate_ty: TypeId,
        candidate_symbol: SymbolId,
        key_ty: TypeId,
        key_symbol: SymbolId,
    ) -> bool {
        if candidate_ty == key_ty {
            return true;
        }
        if candidate_symbol == key_symbol {
            // Same effect with different type arguments: only an exact
            // instantiation matches.
            return false;
        }
        let mut pending = vec![key_ty];
        let mut visited = HashSet::new();
        while let Some(current) = pending.pop() {
            if !visited.insert(current) {
                continue;
            }
            let Some((current_symbol, current_args)) = nominal_parts(self.arena(), current) else {
                continue;
            };
            let Some(info) = self.world.registry.effect(current_symbol) else {
                continue;
            };
            let subst: HashMap<SymbolId, TypeId> = info
                .type_params
                .iter()
                .zip(current_args.iter())
                .map(|(param, arg)| (param.symbol, *arg))
                .collect();
            for parent in &info.extends {
                let parent_ty = self.arena().substitute_lookup(*parent, &subst);
                if parent_ty == candidate_ty {
                    return true;
                }
                if nominal_type_symbol(self.arena(), parent_ty).is_some() {
                    pending.push(parent_ty);
                }
            }
        }
        false
    }

    pub(crate) fn arena(&self) -> &'a TypeArena {
        &self.world.arena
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

    fn finish(mut self) -> EffectsResult {
        self.propagate();
        // Report scoped-resource escapes first so the `Scoped Promise` pass
        // can avoid emitting a duplicate diagnostic at the same primary span.
        let scoped_diagnostics = std::mem::take(&mut self.scoped).finish();
        self.diagnostics.extend(scoped_diagnostics);
        let scoped_promise_diagnostics = scoped_promise::check(&self);
        self.diagnostics.extend(scoped_promise_diagnostics);
        self.check_explicit_contracts();
        self.check_module_requirements();
        self.check_implementation_contracts();
        self.check_overloads();
        self.check_overrides();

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
        let accessor_requirements = self
            .accessor_nodes
            .iter()
            .map(|(key, node)| {
                let mut keys: Vec<_> = self.effective_requirements(node).into_iter().collect();
                keys.sort();
                keys.dedup();
                (key.clone(), keys)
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
            accessor_requirements,
            resolutions: self.resolutions,
            closure_resolutions: self.closure_resolutions,
        }
    }

    /// Resolves the effect node backing the getter or setter `name` on a value
    /// of type `receiver_ty`. Fields shadow inherited accessors; a partial
    /// accessor override continues the search into base declarations for the
    /// direction it does not declare.
    pub(crate) fn accessor_effect_node(
        &self,
        receiver_ty: TypeId,
        name: &str,
        kind: AccessorKind,
    ) -> Option<EffectNode> {
        let arena = self.arena();
        let mut members = Vec::new();
        collect_non_nullish(arena, receiver_ty, &mut members, 0);
        members.sort_unstable();
        members.dedup();
        for member_ty in members {
            let mut found: Option<Option<EffectNode>> = None;
            crate::ty::query::visit_members(
                arena,
                &self.world.registry,
                member_ty,
                crate::ty::query::MemberQuery {
                    filter: crate::ty::query::MemberFilter::Receiver,
                    include_private: true,
                    ..crate::ty::query::MemberQuery::INSTANCE_PUBLIC_RAW
                },
                |member| {
                    if member.name != name {
                        return true;
                    }
                    if !member.signature.is_accessor {
                        found = Some(None);
                        return false;
                    }
                    let present = match kind {
                        AccessorKind::Getter => member.signature.read_ty.is_some(),
                        AccessorKind::Setter => member.signature.write_ty.is_some(),
                    };
                    if !present {
                        return true;
                    }
                    found = Some(
                        self.accessor_nodes
                            .get(&(member.owner, name.to_string(), kind))
                            .cloned(),
                    );
                    false
                },
            );
            if let Some(node) = found {
                return node;
            }
        }
        None
    }

    fn span_of(&self, node: &EffectNode) -> Span {
        match node {
            EffectNode::Symbol(symbol) => self.analysis.symbols.symbol(*symbol).decl_span,
            EffectNode::Span(span) => *span,
            EffectNode::Module(module) => self.analysis.modules.modules[module.0 as usize].ast.span,
        }
    }

    fn display_key(&self, key: CapabilityKey) -> String {
        if let Some(operation) = &key.operation {
            return format!(
                "{}.{operation}",
                self.arena().display(key.ty, &self.analysis.symbols)
            );
        }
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

    /// Deterministic ordering key for iterating effect nodes.
    pub(super) fn node_sort_key(&self, node: &EffectNode) -> (u32, u32, u32, u8, u32) {
        let span = self.span_of(node);
        let (kind, id) = match node {
            EffectNode::Symbol(symbol) => (0, symbol.0),
            EffectNode::Span(_) => (1, 0),
            EffectNode::Module(module) => (2, module.0),
        };
        (span.source.0, span.start, span.end, kind, id)
    }
}

fn nominal_type_symbol(arena: &TypeArena, ty: TypeId) -> Option<SymbolId> {
    match arena.get(ty) {
        Type::Nominal { symbol, .. } => Some(*symbol),
        _ => None,
    }
}

fn nominal_parts(arena: &TypeArena, ty: TypeId) -> Option<(SymbolId, &[TypeId])> {
    match arena.get(ty) {
        Type::Nominal { symbol, args } => Some((*symbol, args.as_slice())),
        _ => None,
    }
}

pub(crate) fn callable_injects_in(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    overload: Option<usize>,
) -> Vec<CapabilityKey> {
    match arena.get(ty) {
        Type::Callable(callable) => callable.injects.clone(),
        Type::OverloadSet(signatures) => {
            if let Some(index) = overload {
                signatures.get(index).map_or_else(Vec::new, |ty| {
                    callable_injects_in(arena, registry, *ty, None)
                })
            } else {
                let mut keys = Vec::new();
                for signature in signatures {
                    keys.extend(callable_injects_in(arena, registry, *signature, None));
                }
                keys.sort();
                keys.dedup();
                keys
            }
        }
        Type::Union(items) | Type::Intersection(items) => {
            let mut keys = Vec::new();
            for item in items {
                keys.extend(callable_injects_in(arena, registry, *item, overload));
            }
            keys.sort();
            keys.dedup();
            keys
        }
        Type::Nominal { symbol, args } => {
            let Some(signatures) = registry.call_signatures(*symbol) else {
                return Vec::new();
            };
            let subst = nominal_subst(registry, *symbol, args);
            let mut keys = Vec::new();
            let selected: Vec<&crate::ty::arena::CallableType> = match overload {
                Some(index) => signatures.get(index).into_iter().collect(),
                None => signatures.iter().collect(),
            };
            for signature in selected {
                for key in &signature.injects {
                    keys.push(CapabilityKey {
                        ty: arena.substitute_lookup(key.ty, &subst),
                        tag: key.tag.clone(),
                        operation: key.operation.clone(),
                    });
                }
            }
            crate::ty::arena::normalize_capabilities(&mut keys);
            keys
        }
        _ => Vec::new(),
    }
}

pub(crate) fn nominal_subst(
    registry: &crate::ty::NominalRegistry,
    symbol: SymbolId,
    args: &[TypeId],
) -> HashMap<SymbolId, TypeId> {
    let mut subst = HashMap::new();
    let Some(params) = registry.type_params(symbol) else {
        return subst;
    };
    for (param, arg) in params.iter().zip(args.iter()) {
        subst.insert(param.symbol, *arg);
    }
    subst
}

/// Parameter indices whose callback capabilities are forwarded by a callable
/// type. Overload sets are optionally projected to one selected overload.
pub(crate) fn callable_inject_params_in(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    overload: Option<usize>,
) -> Vec<usize> {
    match arena.get(ty) {
        Type::Callable(callable) => callable.inject_params.clone(),
        Type::OverloadSet(signatures) => {
            if let Some(index) = overload {
                signatures.get(index).map_or_else(Vec::new, |ty| {
                    callable_inject_params_in(arena, registry, *ty, None)
                })
            } else {
                let mut params = Vec::new();
                for signature in signatures {
                    params.extend(callable_inject_params_in(arena, registry, *signature, None));
                }
                params.sort_unstable();
                params.dedup();
                params
            }
        }
        Type::Union(items) | Type::Intersection(items) => {
            let mut params = Vec::new();
            for item in items {
                params.extend(callable_inject_params_in(arena, registry, *item, overload));
            }
            params.sort_unstable();
            params.dedup();
            params
        }
        Type::Nominal { symbol, .. } => {
            let Some(signatures) = registry.call_signatures(*symbol) else {
                return Vec::new();
            };
            let selected: Vec<&crate::ty::arena::CallableType> = match overload {
                Some(index) => signatures.get(index).into_iter().collect(),
                None => signatures.iter().collect(),
            };
            let mut params = Vec::new();
            for signature in selected {
                params.extend(signature.inject_params.iter().copied());
            }
            params.sort_unstable();
            params.dedup();
            params
        }
        _ => Vec::new(),
    }
}

/// Parameter indices whose callback throws are forwarded by a callable type.
/// Overload sets are optionally projected to one selected overload.
pub(crate) fn callable_throws_params_in(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    overload: Option<usize>,
) -> Vec<usize> {
    match arena.get(ty) {
        Type::Callable(callable) => callable.throws_params.clone(),
        Type::OverloadSet(signatures) => {
            if let Some(index) = overload {
                signatures.get(index).map_or_else(Vec::new, |ty| {
                    callable_throws_params_in(arena, registry, *ty, None)
                })
            } else {
                let mut params = Vec::new();
                for signature in signatures {
                    params.extend(callable_throws_params_in(arena, registry, *signature, None));
                }
                params.sort_unstable();
                params.dedup();
                params
            }
        }
        Type::Union(items) | Type::Intersection(items) => {
            let mut params = Vec::new();
            for item in items {
                params.extend(callable_throws_params_in(arena, registry, *item, overload));
            }
            params.sort_unstable();
            params.dedup();
            params
        }
        Type::Nominal { symbol, .. } => {
            let Some(signatures) = registry.call_signatures(*symbol) else {
                return Vec::new();
            };
            let selected: Vec<&crate::ty::arena::CallableType> = match overload {
                Some(index) => signatures.get(index).into_iter().collect(),
                None => signatures.iter().collect(),
            };
            let mut params = Vec::new();
            for signature in selected {
                params.extend(signature.throws_params.iter().copied());
            }
            params.sort_unstable();
            params.dedup();
            params
        }
        _ => Vec::new(),
    }
}

/// Parameter indices forwarded through a callable type's `@Forward` slot.
/// `@Forward` covers both capability and error forwarding, so this is the
/// union of the two metadata lists.
pub(crate) fn callable_forward_params_in(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    overload: Option<usize>,
) -> Vec<usize> {
    let mut params = callable_inject_params_in(arena, registry, ty, overload);
    params.extend(callable_throws_params_in(arena, registry, ty, overload));
    params.sort_unstable();
    params.dedup();
    params
}

fn all_injects(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
) -> BTreeSet<CapabilityKey> {
    callable_injects_in(arena, registry, ty, None)
        .into_iter()
        .collect()
}

fn collect_non_nullish(arena: &TypeArena, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    match arena.get(ty) {
        Type::Union(members) => {
            for &member in members {
                collect_non_nullish(arena, member, out, depth + 1);
            }
        }
        Type::Null | Type::Undefined | Type::Never => {}
        _ => out.push(ty),
    }
}

/// Runs the mutable post-pass and updates inferred private/closure callable
/// types for later consumers.
pub(crate) fn check_effects_mut(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) -> EffectsResult {
    let mut result = walk::analyze(analysis, world, checked);
    result
        .diagnostics
        .extend(generator_scope::check(analysis, checked, &result));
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
    let mut result = walk::analyze(analysis, world, checked);
    result
        .diagnostics
        .extend(generator_scope::check(analysis, checked, &result));
    result
}

fn apply_aggregated_types(
    result: &EffectsResult,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) {
    let old_arena = world.arena.clone();
    let mut symbols: Vec<_> = checked.binding_types.keys().copied().collect();
    symbols.sort_by_key(|symbol| symbol.0);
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

    let mut expressions: Vec<_> = checked.expr_types.keys().copied().collect();
    expressions.sort_by_key(|(module, node)| (module.0, node.0));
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
