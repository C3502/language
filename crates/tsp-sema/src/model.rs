//! Read-only semantic snapshot of a TSP project.
//!
//! [`SemanticModel`] runs name resolution, type lowering/checking, and the
//! control-flow post-pass once, then exposes the immutable results together
//! with LSP-friendly position queries (`symbol_at`, `type_at`), definition
//! spans, member summaries, and module visibility. It is the single public
//! entry point downstream consumers (IR lowering, editors) should hold.

mod members;
mod query;
mod semantic;
pub(crate) mod walk;

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tsp_diagnostics::{Diagnostic, Severity, SourceId, SourceMap, Span};
use tsp_syntax::ast::NodeId;

use crate::module_graph::{DiskFs, LinkMode, MemoryFs, ModuleGraph, ModuleId, ModuleSource};
use crate::symbol::{SymbolId, SymbolKind, SymbolTable};
use crate::target::CompilationTarget;
use crate::ty::{
    CallableParam, CallableType, CapabilityKey, NominalRegistry, Type, TypeArena, TypeId,
    TypeLowerer, TypeWorld,
};
use query::SourceQueryIndex;

pub use crate::check::TypeCheckResult;
pub use crate::check::{CapabilityAnnotation, MethodAlias, MethodKey, ResolvedCall};
pub use crate::effects::{CapabilityResolution, CapabilitySource, EffectsResult, ScopedBinding};
pub use crate::flow::FlowCheckResult;
use crate::{NameAnalysis, ScopeId};

pub use semantic::{SemanticMember, SemanticTypeShape};

/// The semantic role of one resolved member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Property,
    Method,
    EnumMember,
}

/// Summary of one visible member exposed for completion and hover queries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberSummary {
    /// Declaration symbol and identity of the member itself.
    pub symbol: SymbolId,
    /// Declaration symbol of the class, interface, enum, or namespace that
    /// owns the member.
    pub owner: SymbolId,
    /// Member or variant name.
    pub name: String,
    /// Semantic member kind used to project editor completion and styling.
    pub kind: MemberKind,
    /// Type of the member value (callable type for methods).
    pub ty: TypeId,
    /// Whether the member is accessed statically (`Type.member`).
    pub is_static: bool,
    /// Whether the member is read-only.
    pub is_readonly: bool,
    /// Whether the member's type is callable.
    pub is_method: bool,
    /// Authored declaration span for navigation and source mapping.
    pub declaration_span: Span,
    /// Tagged-enum payload parameters, when this member is a tagged variant.
    pub params: Vec<CallableParam>,
    /// Authored constant value, when this member is a constant enum variant.
    pub constant_value: Option<String>,
}

/// Immutable semantic snapshot produced by running every analysis pass once.
#[derive(Clone)]
pub struct SemanticModel {
    analysis: Arc<NameAnalysis>,
    world: TypeWorld,
    checked: TypeCheckResult,
    flow: FlowCheckResult,
    effects: crate::effects::EffectsResult,
    /// Expanded type of every non-generic `type` alias that resolved to a
    /// concrete type. Populated once while the type world is still mutable so
    /// hover queries never clone the world to expand an alias.
    type_alias_displays: Arc<HashMap<SymbolId, TypeId>>,
    query_cache: Arc<Mutex<HashMap<SourceId, Arc<SourceQueryIndex>>>>,
}

impl SemanticModel {
    /// Loads `entry` and its dependencies through `fs` and runs every pass for
    /// the host compilation target.
    pub fn analyze_project(entry: &str, fs: &dyn ModuleSource) -> Self {
        Self::analyze_project_with_target(entry, fs, CompilationTarget::host())
    }

    /// Loads `entry` and its dependencies through `fs` and runs every pass for
    /// an explicit compilation target.
    pub fn analyze_project_with_target(
        entry: &str,
        fs: &dyn ModuleSource,
        target: CompilationTarget,
    ) -> Self {
        Self::analyze_project_with_options(entry, fs, target, LinkMode::FullImplementation)
    }

    /// Loads `entry` and its dependencies through `fs` and runs every pass for
    /// an explicit compilation target and declaration/implementation link
    /// mode.
    ///
    /// [`LinkMode::ContractOnly`] analyzes `.d.tsp` contracts without loading
    /// or type-checking their backing `.tsp` implementation modules.
    pub fn analyze_project_with_options(
        entry: &str,
        fs: &dyn ModuleSource,
        target: CompilationTarget,
        link_mode: LinkMode,
    ) -> Self {
        let analysis = crate::analyze_project_with_options(entry, fs, target, link_mode);
        Self::from_analysis(analysis)
    }

    /// Analyzes one in-memory source file; the embedded `std` is available.
    pub fn analyze_file(path: &str, text: &str) -> Self {
        Self::analyze_file_with_target(path, text, CompilationTarget::host())
    }

    /// Analyzes one in-memory source file for an explicit compilation target.
    pub fn analyze_file_with_target(path: &str, text: &str, target: CompilationTarget) -> Self {
        let fs = MemoryFs::new().with(path, text);
        Self::analyze_project_with_target(path, &fs, target)
    }

    /// Reads `path` from disk, loads its dependencies, and runs every pass.
    pub fn analyze_disk_file(path: &Path) -> Result<Self, io::Error> {
        Self::analyze_disk_file_with_target(path, CompilationTarget::host())
    }

    /// Reads `path` from disk, loads its dependencies, and runs every pass for
    /// an explicit compilation target.
    pub fn analyze_disk_file_with_target(
        path: &Path,
        target: CompilationTarget,
    ) -> Result<Self, io::Error> {
        Self::analyze_disk_file_with_options(path, target, LinkMode::FullImplementation)
    }

    /// Reads `path` from disk, loads its dependencies, and runs every pass for
    /// an explicit compilation target and declaration/implementation link
    /// mode.
    pub fn analyze_disk_file_with_options(
        path: &Path,
        target: CompilationTarget,
        link_mode: LinkMode,
    ) -> Result<Self, io::Error> {
        std::fs::read_to_string(path)?;
        let entry = path.to_string_lossy().into_owned();
        Ok(Self::analyze_project_with_options(
            &entry,
            &DiskFs::new(),
            target,
            link_mode,
        ))
    }

    fn from_analysis(analysis: NameAnalysis) -> Self {
        let crate::check::TypeCheckOutput {
            analysis,
            mut world,
            mut checked,
        } = crate::check::check_analysis(analysis);
        ensure_declaration_types(&analysis, &mut world);
        let flow = crate::flow::check_flow_mut(&analysis, &mut world, &mut checked);
        let effects = crate::effects::check_effects_mut(&analysis, &mut world, &mut checked);
        let type_alias_displays = precompute_type_alias_display_types(&analysis, &mut world);
        Self {
            analysis: Arc::new(analysis),
            world,
            checked,
            flow,
            effects,
            type_alias_displays: Arc::new(type_alias_displays),
            query_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Every diagnostic from loading, names, types, and control flow, in pass
    /// order.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = self.analysis.diagnostics.clone().into_vec();
        diagnostics.extend(self.world.diagnostics.iter().cloned());
        diagnostics.extend(self.checked.diagnostics.iter().cloned());
        diagnostics.extend(self.flow.diagnostics.iter().cloned());
        diagnostics.extend(self.effects.diagnostics.iter().cloned());
        diagnostics
    }

    /// Returns whether any pass reported an error.
    pub fn has_errors(&self) -> bool {
        self.analysis.diagnostics.has_errors()
            || self.world.diagnostics.has_errors()
            || self.checked.diagnostics.has_errors()
            || self.flow.has_errors()
            || self.effects.has_errors()
    }

    /// Source files loaded for this project.
    pub fn sources(&self) -> &SourceMap {
        &self.analysis.sources
    }

    /// Loaded module graph.
    pub fn modules(&self) -> &ModuleGraph {
        &self.analysis.modules
    }

    /// Symbol table.
    pub fn symbols(&self) -> &SymbolTable {
        &self.analysis.symbols
    }

    /// Interned type arena.
    pub fn types(&self) -> &TypeArena {
        &self.world.arena
    }

    /// Nominal class, interface, and enum registry.
    pub fn registry(&self) -> &NominalRegistry {
        &self.world.registry
    }

    /// Expression and binding types produced by the checker.
    pub fn checked(&self) -> &TypeCheckResult {
        &self.checked
    }

    /// Every declaration ↔ implementation link resolved for this project.
    pub fn implementation_links(&self) -> &[crate::ImplementationLink] {
        &self.checked.implementation_links
    }

    /// The implementation link whose declaration is `symbol`, if any.
    pub fn implementation_for_symbol(
        &self,
        symbol: SymbolId,
    ) -> Option<&crate::ImplementationLink> {
        self.checked
            .implementation_links
            .iter()
            .find(|link| link.decl_symbol == symbol)
    }

    /// The implementation link whose declaration span is `span`.
    ///
    /// An exact match wins; otherwise a link whose declaration span is
    /// contained within `span` (for example the whole declaration node rather
    /// than its name) is returned.
    pub fn implementation_for_span(&self, span: Span) -> Option<&crate::ImplementationLink> {
        if let Some(link) = self
            .checked
            .implementation_links
            .iter()
            .find(|link| link.decl_span == span)
        {
            return Some(link);
        }
        self.checked.implementation_links.iter().find(|link| {
            link.decl_span.source == span.source
                && link.decl_span.start >= span.start
                && link.decl_span.end <= span.end
        })
    }

    /// Every `.tsp` implementation module linked from `decl_module`, in link
    /// order and without duplicates.
    ///
    /// Layer 2 consumers (code generation, tree shaking, macro expansion, and
    /// secondary editor navigation) use this to find the implementation
    /// sources for a declaration file.
    pub fn declaration_implementation_modules(&self, decl_module: ModuleId) -> Vec<ModuleId> {
        let mut modules = Vec::new();
        for link in &self.checked.implementation_links {
            if link.decl_module == decl_module && !modules.contains(&link.target_module) {
                modules.push(link.target_module);
            }
        }
        modules
    }

    /// Whether type checking rejected this macro's executable body.
    ///
    /// An unrelated error in pre-expansion runtime code does not block a
    /// macro: valid expansion can supply names missing from the raw model.
    pub fn has_macro_body_errors(&self, symbol: SymbolId) -> bool {
        self.checked.invalid_macro_bodies.contains(&symbol)
    }

    /// Whether semantic analysis reported an error inside this macro
    /// invocation. Expansion uses this per-annotation query so one bad
    /// invocation cannot disable a different valid call to the same macro.
    pub fn has_macro_invocation_errors(&self, invocation: Span) -> bool {
        let contains_error = |diagnostic: &Diagnostic| {
            diagnostic.severity == Severity::Error
                && diagnostic.labels.iter().any(|label| {
                    label.is_primary
                        && label.span.source == invocation.source
                        && label.span.start >= invocation.start
                        && label.span.end <= invocation.end
                })
        };
        self.analysis
            .diagnostics
            .iter()
            .chain(self.world.diagnostics.iter())
            .chain(self.checked.diagnostics.iter())
            .chain(self.flow.diagnostics.iter())
            .chain(self.effects.diagnostics.iter())
            .any(contains_error)
    }

    /// Control-flow analysis result.
    pub fn flow(&self) -> &FlowCheckResult {
        &self.flow
    }

    /// Capability requirements, selected providers, and scoped escape
    /// diagnostics produced by the `@Inject` / `@Provide` post-pass.
    pub fn effects(&self) -> &crate::effects::EffectsResult {
        &self.effects
    }

    /// Canonical `@Inject(...)` annotation lines for a capability key set.
    ///
    /// Untagged capabilities are merged into one sorted, deduplicated line;
    /// every tagged capability gets its own line. Shared by LSP hover and the
    /// `.d.tsp` declaration generator so both surface the same derived
    /// contract.
    pub fn inject_annotation_lines(&self, keys: &[CapabilityKey]) -> Vec<String> {
        let mut untagged: Vec<String> = Vec::new();
        let mut tagged: Vec<(String, String)> = Vec::new();
        for key in keys {
            let display = self.display_type(key.ty);
            match &key.operation {
                // Effect requirements are contracted as `@Inject(Eff)`: one
                // type entry covers every operation of the effect.
                Some(_) => untagged.push(display),
                None => match &key.tag {
                    Some(tag) => tagged.push((display, tag.clone())),
                    None => untagged.push(display),
                },
            }
        }
        untagged.sort();
        untagged.dedup();
        tagged.sort();
        tagged.dedup();
        let mut lines = Vec::new();
        if !untagged.is_empty() {
            lines.push(format!("@Inject({})", untagged.join(", ")));
        }
        for (display, tag) in tagged {
            lines.push(format!("@Inject({display}, {tag:?})"));
        }
        lines
    }

    /// Parameter indices forwarded through a callable type's `@Forward`
    /// contract (the union of capability and error forwarding). `overload`
    /// selects one overload of an overload set.
    pub fn callable_forward_param_indices(
        &self,
        ty: TypeId,
        overload: Option<usize>,
    ) -> Vec<usize> {
        crate::effects::callable_forward_params_in(
            &self.world.arena,
            &self.world.registry,
            ty,
            overload,
        )
    }

    /// Parameter indices forwarded through a callable type's `@Forward`
    /// contract. `overload` selects one overload of an overload set.
    pub fn callable_inject_param_indices(&self, ty: TypeId, overload: Option<usize>) -> Vec<usize> {
        crate::effects::callable_inject_params_in(
            &self.world.arena,
            &self.world.registry,
            ty,
            overload,
        )
    }

    /// Parameter indices forwarded through a callable type's `@Forward`
    /// contract. `overload` selects one overload of an overload set.
    pub fn callable_throws_param_indices(&self, ty: TypeId, overload: Option<usize>) -> Vec<usize> {
        crate::effects::callable_throws_params_in(
            &self.world.arena,
            &self.world.registry,
            ty,
            overload,
        )
    }

    /// Authored parameter names for the supplied `@Forward` indices.
    /// Callable type metadata stores indices so downstream surfaces use the
    /// declaration's spelling rather than a canonicalized type parameter name.
    pub fn inject_param_names(
        params: &[tsp_syntax::ast::Parameter],
        indices: &[usize],
    ) -> Vec<String> {
        indices
            .iter()
            .filter_map(|index| params.get(*index))
            .filter_map(|param| match &param.pattern {
                tsp_syntax::ast::BindingPattern::Ident { name, .. } => Some(name.name.clone()),
                _ => None,
            })
            .collect()
    }

    /// Canonical display lines for a callable's concrete `@Inject(...)`
    /// requirements. Forwarded callback parameters are rendered inline as
    /// `@Forward` in the parameter list instead.
    pub fn callable_inject_annotation_lines(&self, keys: &[CapabilityKey]) -> Vec<String> {
        self.inject_annotation_lines(keys)
    }

    /// Inferred `@Throws(...)` type for a body-bearing declaration that
    /// omitted the annotation. Returns `None` when the declaration cannot
    /// throw (`never`), when its error set is not concrete, or when the
    /// declaration spelled out an explicit contract.
    pub fn inferred_throws_type(&self, span: Span) -> Option<TypeId> {
        let ty = *self.flow.inferred_throws.get(&span)?;
        if matches!(ty, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            return None;
        }
        Some(ty)
    }

    /// Canonical, deduplicated, deterministically sorted `@Throws(...)`
    /// annotation line for a declaration that omitted the annotation.
    ///
    /// Shared by LSP hover/completion and the `.d.tsp` declaration generator
    /// so both surface the same derived failure contract.
    pub fn inferred_throws_annotation_lines(&self, span: Span) -> Vec<String> {
        let Some(ty) = self.inferred_throws_type(span) else {
            return Vec::new();
        };
        let mut displays: Vec<String> = match self.world.arena.get(ty) {
            Type::Union(members) => members
                .iter()
                .filter(|member| {
                    !matches!(**member, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN)
                })
                .map(|member| self.display_type(*member))
                .collect(),
            _ => vec![self.display_type(ty)],
        };
        displays.sort();
        displays.dedup();
        if displays.is_empty() {
            return Vec::new();
        }
        vec![format!("@Throws({})", displays.join(", "))]
    }

    /// Name analysis output (references, scopes, module scopes).
    pub fn analysis(&self) -> &NameAnalysis {
        &self.analysis
    }

    /// Whether `annotation` resolves to the standard-library `@name` macro.
    pub fn is_std_macro_annotation(
        &self,
        annotation: &tsp_syntax::ast::Annotation,
        name: &str,
    ) -> bool {
        crate::is_std_macro_annotation(&self.analysis, annotation, name)
    }

    /// Type world (arena, registry, diagnostics).
    pub fn world(&self) -> &TypeWorld {
        &self.world
    }

    /// Inferred type of an expression node in `module`.
    pub fn type_of_expr(&self, module: ModuleId, node: NodeId) -> Option<TypeId> {
        self.checked.expr_types.get(&(module, node)).copied()
    }

    /// Inferred type of a declared symbol.
    pub fn type_of_symbol(&self, symbol: SymbolId) -> Option<TypeId> {
        if let Some(ty) = self.checked.binding_types.get(&symbol) {
            return Some(*ty);
        }
        let kind = self.analysis.symbols.symbol(symbol).kind;
        let arena = &self.world.arena;
        match kind {
            SymbolKind::Class => arena.find(&Type::ConstructorOf(symbol)),
            SymbolKind::Enum | SymbolKind::Namespace => arena.find(&Type::Namespace(symbol)),
            SymbolKind::Interface | SymbolKind::TypeAlias | SymbolKind::TypeBlock => {
                arena.find(&Type::Nominal {
                    symbol,
                    args: Vec::new(),
                })
            }
            _ => None,
        }
    }

    /// Inferred return type recorded for a function-like declaration body.
    pub fn body_return_type(&self, span: Span) -> Option<TypeId> {
        self.world.body_returns.get(&span).copied()
    }

    /// Resolved call information for a call expression node in `module`.
    pub fn resolved_call(&self, module: ModuleId, node: NodeId) -> Option<&ResolvedCall> {
        self.checked.resolved_calls.get(&(module, node))
    }

    /// Call-site instantiated signature for a generic or overloaded call
    /// expression node in `module`.
    ///
    /// The signature keeps the declaration's parameter names and capability
    /// annotations while carrying the concrete parameter, return, and
    /// effect-row types selected by overload resolution and generic inference.
    /// Calls whose selected signature is neither generic nor overloaded are
    /// not recorded and yield `None`.
    pub fn call_signature(&self, module: ModuleId, node: NodeId) -> Option<&CallableType> {
        let ty = *self.checked.call_signatures.get(&(module, node))?;
        match self.world.arena.get(ty) {
            Type::Callable(callable) => Some(callable),
            _ => None,
        }
    }

    /// Parsed built-in capability annotation at its source span.
    pub fn capability_annotation(&self, span: Span) -> Option<&CapabilityAnnotation> {
        self.checked.capability_annotations.get(&span)
    }

    /// Method identity selected by overload resolution, including staticness.
    pub fn method_value_slots(&self, module: ModuleId, node: NodeId) -> &[MethodKey] {
        self.checked
            .method_values
            .get(&(module, node))
            .map_or(&[], Vec::as_slice)
    }

    /// Index selected when a complete overload value is used as a single callable.
    pub fn overload_projection(&self, module: ModuleId, node: NodeId) -> Option<usize> {
        self.checked
            .overload_projections
            .get(&(module, node))
            .copied()
    }

    pub fn resolved_method(&self, module: ModuleId, node: NodeId) -> Option<&MethodKey> {
        self.checked.resolved_methods.get(&(module, node))
    }

    /// Returns the method slots and their effective implementations for a class.
    pub fn method_aliases(&self, class: SymbolId) -> impl Iterator<Item = &MethodAlias> {
        self.checked
            .method_aliases
            .get(&class)
            .into_iter()
            .flatten()
    }

    /// Whether callers must preserve this overload's declaration identity.
    pub fn is_overloaded_slot(&self, key: &MethodKey) -> bool {
        self.checked.overloaded_slots.contains(key)
    }

    /// Human-readable spelling of `ty`.
    pub fn display_type(&self, ty: TypeId) -> String {
        self.world.arena.display(ty, &self.analysis.symbols)
    }

    /// Evaluates a non-generic `type` alias and returns its rendered resolved type.
    ///
    /// Returns `None` when `symbol` is not a `type` alias, when the alias
    /// declares type parameters, or when expansion does not produce a concrete
    /// type (unresolved or erroneous). Callers such as hover then fall back to
    /// the authored declaration text.
    pub fn resolve_type_alias_display(&self, symbol: SymbolId) -> Option<String> {
        let ty = *self.type_alias_displays.get(&symbol)?;
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR) {
            return None;
        }
        Some(self.world.arena.display(ty, &self.analysis.symbols))
    }

    /// Definition span of `symbol`.
    ///
    /// # Panics
    /// Panics if `symbol` does not belong to this model.
    pub fn definition_span(&self, symbol: SymbolId) -> Span {
        self.analysis.symbols.symbol(symbol).decl_span
    }

    /// Returns every value and type symbol visible from `module`, including
    /// module-level bindings and their enclosing scopes, sorted by id.
    pub fn visible_symbols_in_module(&self, module: ModuleId) -> Vec<SymbolId> {
        let Some(scope) = self.analysis.module_scopes.get(&module).copied() else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut current: Option<ScopeId> = Some(scope);
        while let Some(id) = current {
            let scope = self.analysis.symbols.scope(id);
            seen.extend(scope.value_bindings.values().copied());
            seen.extend(scope.type_bindings.values().copied());
            current = scope.parent;
        }
        seen.into_iter().collect()
    }
}

/// Expands every non-generic `type` alias once while the type world is still
/// mutable, recording only concrete results.
///
/// This is a speculative pre-pass: aliases that are never referenced in source
/// would otherwise go unexpanded, so expansion may record new diagnostics,
/// pending bounds, or type-node provenance. Those side effects are rolled back
/// afterwards so the model's diagnostics and queries stay identical to a model
/// that only expands aliases on demand.
fn precompute_type_alias_display_types(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
) -> HashMap<SymbolId, TypeId> {
    let aliases: Vec<SymbolId> = analysis
        .symbols
        .iter_symbols()
        .filter(|symbol| symbol.kind == SymbolKind::TypeAlias)
        .map(|symbol| symbol.id)
        .collect();
    let diagnostics = world.diagnostics.len();
    let pending_bounds = world.pending_bounds.len();
    let mut expanded = HashMap::new();
    let mut lowerer = TypeLowerer::new(analysis, world).without_type_node_recording();
    for symbol in aliases {
        let Some(crate::ty::lower::DeclRef::Alias(alias)) = lowerer.decl_ref(symbol) else {
            continue;
        };
        if !alias.type_params.is_empty() {
            continue;
        }
        let ty = lowerer.expand_alias(symbol, &[], analysis.symbols.symbol(symbol).decl_span);
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR) {
            continue;
        }
        expanded.insert(symbol, ty);
    }
    lowerer.world.diagnostics.truncate(diagnostics);
    lowerer.world.pending_bounds.truncate(pending_bounds);
    expanded
}

/// Interns the type-level representation of every nominal declaration.
///
/// The checker only interns `new C`, `typeof N`, and nominal types when they
/// appear in source. LSP queries such as `type_of_symbol` and `members_of_type`
/// may target a declaration that is never referenced, so the snapshot makes
/// those representations available up front without changing checker output.
fn ensure_declaration_types(analysis: &NameAnalysis, world: &mut TypeWorld) {
    for symbol in analysis.symbols.iter_symbols() {
        match symbol.kind {
            SymbolKind::Class => {
                world.arena.intern(Type::ConstructorOf(symbol.id));
                let args = world
                    .registry
                    .type_params(symbol.id)
                    .unwrap_or(&[])
                    .iter()
                    .map(|param| {
                        param.default.unwrap_or_else(|| {
                            world.arena.intern(Type::TypeParam {
                                symbol: param.symbol,
                                name: param.name.clone(),
                            })
                        })
                    })
                    .collect();
                world.arena.intern(Type::Nominal {
                    symbol: symbol.id,
                    args,
                });
            }
            SymbolKind::Enum | SymbolKind::Namespace => {
                world.arena.intern(Type::Namespace(symbol.id));
                if symbol.kind == SymbolKind::Enum {
                    let args = world
                        .registry
                        .type_params(symbol.id)
                        .unwrap_or(&[])
                        .iter()
                        .map(|param| {
                            param.default.unwrap_or_else(|| {
                                world.arena.intern(Type::TypeParam {
                                    symbol: param.symbol,
                                    name: param.name.clone(),
                                })
                            })
                        })
                        .collect();
                    world.arena.intern(Type::Nominal {
                        symbol: symbol.id,
                        args,
                    });
                }
            }
            SymbolKind::Interface | SymbolKind::TypeAlias | SymbolKind::TypeBlock => {
                world.arena.intern(Type::Nominal {
                    symbol: symbol.id,
                    args: Vec::new(),
                });
            }
            _ => {}
        }
        // An interface (or type alias/type block) can merge with a namespace
        // of the same name. In expression position that name denotes the
        // namespace value, even though `type_of_symbol` remains nominal for
        // type positions. Keep both views available for editor queries.
        if symbol.namespace_scope.is_some()
            && matches!(
                symbol.kind,
                SymbolKind::Interface | SymbolKind::TypeAlias | SymbolKind::TypeBlock
            )
        {
            world.arena.intern(Type::Namespace(symbol.id));
        }
    }
    for module in analysis.modules.iter() {
        if let Some(symbol) = analysis.module_namespace(module.id) {
            world.arena.intern(Type::Namespace(symbol));
        }
    }
}
