//! Type core engine (Phase 2 Milestone 2B-1).
//!
//! [`build_type_world`] turns a read-only [`NameAnalysis`] into a [`TypeWorld`]
//! holding the interning [`TypeArena`], the standard-library
//! [`WellKnownTypes`], the [`NominalRegistry`] of class/interface/enum
//! declarations, and diagnostics. [`TypeLowerer`] lowers AST `TypeNode`s to
//! interned [`TypeId`]s, running compile-time type computation for `type`
//! blocks and `match`; [`subtype`] implements assignability for the
//! bidirectional expression checker that follows in Milestone 2B-2.

pub mod arena;
pub mod compute;
pub mod lower;
pub mod nominal;
pub mod query;
pub mod subtype;

pub use arena::{
    CallableParam, CallableType, CapabilityKey, LiteralTypeValue, TupleElementType, Type,
    TypeArena, TypeId, WellKnownTypes,
};
pub use lower::{substitute, TypeEnv, TypeLowerer};
pub use nominal::{
    ClassInfo, EnumInfo, EnumVariantInfo, InterfaceInfo, MemberSig, NominalRegistry, TypeParamInfo,
};
pub use subtype::{is_assignable, is_equivalent};

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, Span};
use tsp_syntax::ast::{ClassMember, TypeNode};

use crate::{ModuleId, NameAnalysis, ScopeId, ScopeKind, SymbolId, SymbolKind};

/// Deferred `: Bound` obligation recorded while a type block is instantiated.
#[derive(Clone, Debug)]
pub(crate) struct PendingBound {
    pub(crate) symbol: SymbolId,
    pub(crate) result: TypeId,
    pub(crate) bound: TypeId,
    pub(crate) span: Span,
}

/// Read-only type context produced by [`build_type_world`].
///
/// The world owns every interned type and the nominal registry; it is built
/// once from a [`NameAnalysis`] and then consumed by reference by the subtype
/// checker and, in Milestone 2B-2, by the expression checker.
#[derive(Clone)]
pub struct TypeWorld {
    pub arena: TypeArena,
    pub registry: NominalRegistry,
    pub diagnostics: DiagnosticBag,
    /// Declaration types learned during checking, also visible to static type queries.
    pub(crate) value_types: HashMap<SymbolId, TypeId>,
    pub(crate) body_returns: HashMap<Span, TypeId>,
    pub(crate) alias_cache: HashMap<(SymbolId, Vec<TypeId>), TypeId>,
    pub(crate) block_cache: HashMap<(SymbolId, Vec<TypeId>), TypeId>,
    pub(crate) pending_bounds: Vec<PendingBound>,
    pub(crate) symbol_scopes: HashMap<SymbolId, ScopeId>,
    pub(crate) type_param_scopes: HashMap<SymbolId, ScopeId>,
    pub(crate) span_symbols: HashMap<Span, SymbolId>,
    /// Semantic type lowered for each authored type-node span.
    pub(crate) type_nodes: HashMap<Span, TypeId>,
    pub(crate) source_modules: HashMap<SourceId, ModuleId>,
    pub(crate) type_params_in_progress: HashSet<SymbolId>,
    /// Lowered bounds and defaults for type parameters that can occur inside
    /// callable types. `CallableType` carries the parameter identities but not
    /// their bounds/defaults, which structural compatibility still needs.
    pub(crate) type_param_infos: HashMap<SymbolId, TypeParamInfo>,
}

impl TypeWorld {
    /// Builds an empty world and precomputes the symbol/scope lookup tables
    /// derived from `analysis`.
    pub fn new(arena: TypeArena, analysis: &NameAnalysis) -> Self {
        let (symbol_scopes, type_param_scopes) = collect_scopes(analysis);
        let mut span_symbols = HashMap::new();
        for symbol in analysis.symbols.iter_symbols() {
            if symbol.kind == SymbolKind::TypeParameter {
                span_symbols.entry(symbol.decl_span).or_insert(symbol.id);
            }
        }
        let source_modules = analysis
            .modules
            .iter()
            .map(|module| (module.source_id, module.id))
            .collect();
        Self {
            arena,
            registry: NominalRegistry::new(),
            diagnostics: DiagnosticBag::new(),
            value_types: HashMap::new(),
            body_returns: HashMap::new(),
            alias_cache: HashMap::new(),
            block_cache: HashMap::new(),
            pending_bounds: Vec::new(),
            symbol_scopes,
            type_param_scopes,
            span_symbols,
            type_nodes: HashMap::new(),
            source_modules,
            type_params_in_progress: HashSet::new(),
            type_param_infos: HashMap::new(),
        }
    }

    pub fn well_known(&self) -> &WellKnownTypes {
        self.arena.well_known()
    }

    pub(crate) fn type_param_info(&self, symbol: SymbolId) -> Option<&TypeParamInfo> {
        self.type_param_infos.get(&symbol)
    }

    pub(crate) fn inferred_getter_type(
        &self,
        members: &[ClassMember],
        name: &str,
        is_static: bool,
    ) -> Option<TypeId> {
        let getter = members.iter().find_map(|member| match member {
            ClassMember::Getter {
                is_static: member_static,
                name: member_name,
                return_type: None,
                span,
                ..
            } if *member_static == is_static && member_name.name == name => Some(span),
            _ => None,
        })?;
        self.body_returns.get(getter).copied()
    }

    /// Returns the module that owns `source`, when it was loaded.
    pub(crate) fn module_for_source(&self, source: SourceId) -> Option<ModuleId> {
        self.source_modules.get(&source).copied()
    }

    /// Lowers one `TypeNode` using a fresh [`TypeLowerer`].
    pub fn lower(&mut self, analysis: &NameAnalysis, ty: &TypeNode, env: &TypeEnv) -> TypeId {
        let lowered = TypeLowerer::new(analysis, self).lower(ty, env);
        self.check_pending_bounds(analysis);
        lowered
    }

    pub(crate) fn lower_type_blocks(&mut self, analysis: &NameAnalysis) {
        TypeLowerer::new(analysis, self).lower_type_blocks();
    }

    pub(crate) fn lower_throws(
        &mut self,
        analysis: &NameAnalysis,
        annotations: &[tsp_syntax::ast::Annotation],
        env: &TypeEnv,
        is_async: bool,
    ) -> TypeId {
        TypeLowerer::new(analysis, self).throws_from_annotations(annotations, env, is_async)
    }

    /// Lowers the value type of a symbol that was not visited by the body
    /// checker, such as a declaration-file namespace member.
    pub(crate) fn lower_symbol_value_type(
        &mut self,
        analysis: &NameAnalysis,
        symbol: crate::symbol::SymbolId,
    ) -> Option<TypeId> {
        TypeLowerer::new(analysis, self).symbol_value_type(symbol)
    }

    /// Runs the deferred `: Bound` checks recorded by type block instances.
    ///
    /// [`build_type_world`] calls this once after the nominal registry is
    /// complete; call it again after lowering user code that instantiates
    /// type blocks with bounds.
    pub fn check_pending_bounds(&mut self, analysis: &NameAnalysis) {
        let pending = std::mem::take(&mut self.pending_bounds);
        for check in pending {
            if subtype::is_assignable(self, check.result, check.bound) {
                continue;
            }
            let name = analysis.symbols.symbol(check.symbol).name.clone();
            let result = self.arena.display(check.result, &analysis.symbols);
            let bound = self.arena.display(check.bound, &analysis.symbols);
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "type `{name}` returns `{result}`, which does not satisfy bound `{bound}`"
                ))
                .with_code("E2101")
                .with_primary(check.span, "return type violates the declared bound"),
            );
        }
    }

    pub(crate) fn decl_scope(&self, symbol: SymbolId) -> ScopeId {
        self.symbol_scopes
            .get(&symbol)
            .copied()
            .unwrap_or(ScopeId(0))
    }
}

/// Builds the complete type world for `analysis`.
pub fn build_type_world(analysis: &NameAnalysis) -> TypeWorld {
    let well_known = WellKnownTypes::from_analysis(analysis);
    let arena = TypeArena::new(well_known);
    let mut world = TypeWorld::new(arena, analysis);
    world.build_registry(analysis);
    world.lower_type_blocks(analysis);
    world.check_pending_bounds(analysis);
    world
}

/// Maps every bound symbol to its declaring scope and every type parameter to
/// its `TypeParams` scope. Prelude re-bindings are ignored so declarations
/// keep their defining module scope.
fn collect_scopes(
    analysis: &NameAnalysis,
) -> (HashMap<SymbolId, ScopeId>, HashMap<SymbolId, ScopeId>) {
    let symbols = &analysis.symbols;
    let mut symbol_scopes = HashMap::new();
    let mut type_param_scopes = HashMap::new();
    for scope in symbols.iter_scopes() {
        let module = scope_module(analysis, scope.id);
        for symbol in scope.type_bindings.values() {
            if scope.kind == ScopeKind::TypeParams {
                type_param_scopes.entry(*symbol).or_insert(scope.id);
            }
            if module == Some(symbols.symbol(*symbol).module) {
                symbol_scopes.entry(*symbol).or_insert(scope.id);
            }
        }
        for symbol in scope.value_bindings.values() {
            if module == Some(symbols.symbol(*symbol).module) {
                symbol_scopes.entry(*symbol).or_insert(scope.id);
            }
        }
    }
    (symbol_scopes, type_param_scopes)
}

fn scope_module(analysis: &NameAnalysis, scope: ScopeId) -> Option<ModuleId> {
    let symbols = &analysis.symbols;
    let mut current = Some(scope);
    while let Some(id) = current {
        let scope = symbols.scope(id);
        match scope.kind {
            ScopeKind::Prelude => return None,
            ScopeKind::Module(module) => return Some(module),
            ScopeKind::Namespace(symbol) => return Some(symbols.symbol(symbol).module),
            _ => current = scope.parent,
        }
    }
    None
}
