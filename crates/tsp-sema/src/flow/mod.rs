//! Control-flow semantic checks (Phase 2 Milestone 2C).
//!
//! [`check_flow`] consumes a finished [`NameAnalysis`], [`TypeWorld`], and
//! [`TypeCheckResult`], then runs three independent read-only post-passes over
//! every user `.tsp` module (`.d.tsp` declaration files are skipped):
//!
//! - `match_check` validates match exhaustiveness, reachability, and
//!   or-pattern binding consistency;
//! - `promise_flow` tracks rejection types flowing out of `await`, validates
//!   `try`/`catch` handling, and compares leftovers with declared `Promise`
//!   rejection types;
//! - `disposal` validates `using` / `await using` resources against the
//!   standard-library `Disposable` protocol.
//!
//! The pass never mutates the AST and reports diagnostics in module order.

mod disposal;
mod match_check;
mod promise_flow;
mod throws;

use std::collections::HashMap;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, Span};
use tsp_syntax::ast::{Expr, NodeId};

use crate::check::TypeCheckResult;
use crate::module_graph::ModuleId;
use crate::symbol::{SymbolId, SymbolTable};
use crate::ty::{NominalRegistry, Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

/// Result of the flow post-pass.
#[derive(Clone, Debug, Default)]
pub struct FlowCheckResult {
    /// Diagnostics produced by the match, promise, and disposal checks.
    pub diagnostics: DiagnosticBag,
    /// Unhandled rejection type left at each named function/method boundary.
    pub inferred_async_errors: HashMap<SymbolId, TypeId>,
    /// Inferred `@Throws` type for body-bearing declarations that omitted the
    /// annotation, keyed by declaration span.
    pub inferred_throws: HashMap<Span, TypeId>,
}

impl FlowCheckResult {
    /// Returns whether any flow diagnostic is an error.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.has_errors()
    }
}

/// Runs every control-flow check over user (non-declaration) modules.
///
/// This read-only entry point never allocates new types: unions that are not
/// already interned fall back to [`TypeId::UNKNOWN`]. [`crate::SemanticModel`]
/// uses the crate-private mutable variant so inferred unions are interned
/// exactly.
pub fn check_flow(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> FlowCheckResult {
    let raw = {
        let context = FlowContext::new(analysis, world, checked);
        run_checks(&context)
    };
    finalize_readonly(raw, &world.arena)
}

/// Mutable variant used by [`crate::SemanticModel`] so inferred rejection
/// unions are interned into the shared arena.
pub(crate) fn check_flow_mut(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) -> FlowCheckResult {
    let targets = throws::collect_targets(analysis, world, checked);
    if targets.iter().any(|target| target.infer) {
        for _ in 0..64 {
            let mut throw_bodies: HashMap<Span, Vec<TypeId>> = HashMap::new();
            for module in analysis.modules.iter() {
                if module.is_declaration_file {
                    continue;
                }
                let context = FlowContext::new(analysis, world, checked);
                promise_flow::infer_module(&context, &module.ast, &mut throw_bodies);
            }
            let signatures = throws::apply_round(analysis, world, checked, &targets, &throw_bodies);
            let calls = throws::refresh_call_throws(analysis, world, checked);
            if !signatures && !calls {
                break;
            }
        }
        throws::refresh_call_throws(analysis, world, checked);
    }
    let inferred_throws = throws::inferred_throws(analysis, world, checked, &targets);
    let inferred_spans: std::collections::HashSet<Span> = inferred_throws.keys().copied().collect();
    let contract_diagnostics =
        throws::check_contracts(analysis, world, checked, &targets, &inferred_spans);
    let raw = {
        let context = FlowContext::new(analysis, world, checked);
        run_checks(&context)
    };
    let mut result = finalize_mut(raw, &mut world.arena);
    result.inferred_throws = inferred_throws;
    result.diagnostics.extend(contract_diagnostics.into_vec());
    result
}

/// Raw per-function rejection member lists before union interning.
pub(crate) struct RawFlow {
    pub(crate) diagnostics: DiagnosticBag,
    pub(crate) pending_errors: HashMap<SymbolId, Vec<TypeId>>,
}

fn run_checks(context: &FlowContext<'_>) -> RawFlow {
    let mut raw = RawFlow {
        diagnostics: DiagnosticBag::new(),
        pending_errors: HashMap::new(),
    };
    for module in context.analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        match_check::check_module(context, &module.ast, &mut raw.diagnostics);
        promise_flow::check_module(
            context,
            &module.ast,
            &mut raw.diagnostics,
            &mut raw.pending_errors,
            &mut HashMap::new(),
        );
        disposal::check_module(context, &module.ast, &mut raw.diagnostics);
    }
    raw
}

fn finalize_mut(raw: RawFlow, arena: &mut TypeArena) -> FlowCheckResult {
    let inferred_async_errors = raw
        .pending_errors
        .into_iter()
        .map(|(symbol, mut members)| {
            members.sort_unstable();
            members.dedup();
            let ty = match members.len() {
                0 => TypeId::NEVER,
                1 => members[0],
                _ => arena.union(&members),
            };
            (symbol, ty)
        })
        .collect();
    FlowCheckResult {
        diagnostics: raw.diagnostics,
        inferred_async_errors,
        inferred_throws: HashMap::new(),
    }
}

fn finalize_readonly(raw: RawFlow, arena: &TypeArena) -> FlowCheckResult {
    let inferred_async_errors = raw
        .pending_errors
        .into_iter()
        .map(|(symbol, mut members)| {
            members.sort_unstable();
            members.dedup();
            let ty = match members.len() {
                0 => TypeId::NEVER,
                1 => members[0],
                _ => arena.lookup_union(&members).unwrap_or(TypeId::UNKNOWN),
            };
            (symbol, ty)
        })
        .collect();
    FlowCheckResult {
        diagnostics: raw.diagnostics,
        inferred_async_errors,
        inferred_throws: HashMap::new(),
    }
}

/// Shared read-only semantic lookups used by the three flow sub-passes.
pub(crate) struct FlowContext<'a> {
    pub(crate) analysis: &'a NameAnalysis,
    pub(crate) world: &'a TypeWorld,
    pub(crate) checked: &'a TypeCheckResult,
    span_symbols: HashMap<Span, SymbolId>,
    module_by_source: HashMap<SourceId, ModuleId>,
    throw_contracts: HashMap<Span, TypeId>,
}

impl<'a> FlowContext<'a> {
    fn new(analysis: &'a NameAnalysis, world: &'a TypeWorld, checked: &'a TypeCheckResult) -> Self {
        let mut span_symbols = HashMap::new();
        for symbol in analysis.symbols.iter_symbols() {
            span_symbols.entry(symbol.decl_span).or_insert(symbol.id);
        }
        let module_by_source = analysis
            .modules
            .iter()
            .map(|module| (module.source_id, module.id))
            .collect();
        let throw_contracts = throws::body_contracts(analysis, world, checked);
        Self {
            analysis,
            world,
            checked,
            span_symbols,
            module_by_source,
            throw_contracts,
        }
    }

    pub(crate) fn arena(&self) -> &'a TypeArena {
        &self.world.arena
    }

    pub(crate) fn symbols(&self) -> &'a SymbolTable {
        &self.analysis.symbols
    }

    pub(crate) fn registry(&self) -> &'a NominalRegistry {
        &self.world.registry
    }

    pub(crate) fn type_param_constraint(&self, symbol: SymbolId) -> Option<TypeId> {
        self.world
            .type_param_info(symbol)
            .and_then(|info| info.constraint)
    }

    /// Returns the inferred type of an expression, when recorded.
    pub(crate) fn expr_type(&self, expr: &Expr) -> Option<TypeId> {
        let module = self.module_by_source.get(&expr.span.source)?;
        self.checked.expr_types.get(&(*module, expr.id)).copied()
    }

    /// Returns the synchronous error union produced by a call expression.
    /// Effective declaration contract of a synchronous body, when the body
    /// belongs to a top-level function, method, constructor, or accessor.
    pub(crate) fn body_throw_contract(&self, span: Span) -> Option<TypeId> {
        self.throw_contracts.get(&span).copied()
    }

    pub(crate) fn closure_context_throws(&self, span: Span) -> Option<TypeId> {
        self.checked.closure_context_throws.get(&span).copied()
    }

    pub(crate) fn call_throws(&self, expr: &Expr) -> TypeId {
        self.expr_type_id(expr.span.source, expr.id)
            .and_then(|_| {
                let module = self.module_by_source.get(&expr.span.source)?;
                self.checked.call_throws.get(&(*module, expr.id)).copied()
            })
            .unwrap_or(TypeId::NEVER)
    }

    /// Whether a callable forwards a callback parameter's thrown errors.
    pub(crate) fn callable_has_throws_params(&self, ty: TypeId) -> bool {
        !crate::effects::callable_throws_params_in(
            &self.world.arena,
            &self.world.registry,
            ty,
            None,
        )
        .is_empty()
    }

    /// Returns the value type recorded for a declaration symbol.
    pub(crate) fn symbol_value_type(&self, symbol: SymbolId) -> Option<TypeId> {
        self.world.value_types.get(&symbol).copied()
    }

    /// Returns the inferred type stored for a node id, when recorded.
    pub(crate) fn expr_type_id(&self, source: SourceId, node: NodeId) -> Option<TypeId> {
        let module = self.module_by_source.get(&source)?;
        self.checked.expr_types.get(&(*module, node)).copied()
    }

    /// Returns the module that owns `source`, when it was loaded.
    pub(crate) fn module_for_source(&self, source: SourceId) -> Option<ModuleId> {
        self.module_by_source.get(&source).copied()
    }

    /// Returns the checked binding type of a symbol, when recorded.
    pub(crate) fn binding_type(&self, symbol: SymbolId) -> Option<TypeId> {
        self.checked.binding_types.get(&symbol).copied()
    }

    /// Finds the declaration symbol whose name spans `span`.
    pub(crate) fn symbol_at_span(&self, span: Span) -> Option<SymbolId> {
        self.span_symbols
            .get(&span)
            .or_else(|| self.analysis.span_refs.get(&span))
            .copied()
    }

    /// Returns the built-in `Error` type when the standard library is present.
    pub(crate) fn error_type(&self) -> Option<TypeId> {
        let symbol = self.world.well_known().error?;
        self.world.arena.find(&Type::Nominal {
            symbol,
            args: Vec::new(),
        })
    }

    /// Synchronous error union thrown by `value.dispose()` when the resource
    /// type carries an annotated disposer.
    pub(crate) fn dispose_throws(&self, ty: TypeId) -> TypeId {
        let arena = self.arena();
        let mut errors = Vec::new();
        for member in non_nullish_members(arena, ty) {
            crate::ty::query::visit_members(
                arena,
                self.registry(),
                member,
                crate::ty::query::MemberQuery {
                    filter: crate::ty::query::MemberFilter::All,
                    include_private: false,
                    ..crate::ty::query::MemberQuery::INSTANCE_PUBLIC_RAW
                },
                |found| {
                    if found.name == "dispose" {
                        collect_callable_throws(arena, found.ty, &mut errors, 0);
                        return false;
                    }
                    true
                },
            );
        }
        match errors.as_slice() {
            [] => TypeId::NEVER,
            [only] => *only,
            _ => arena.lookup_union(&errors).unwrap_or(TypeId::UNKNOWN),
        }
    }

    /// `@Throws` types declared by a getter and setter named `name` on `ty`.
    ///
    /// Returns `(read_throws, write_throws)`; a direction is
    /// [`TypeId::NEVER`] when there is no accessor for it or it declares no
    /// throws. Fields shadow inherited accessors and never throw.
    pub(crate) fn accessor_throws(&self, ty: TypeId, name: &str) -> (TypeId, TypeId) {
        let arena = self.arena();
        let mut reads = Vec::new();
        let mut writes = Vec::new();
        for member_ty in non_nullish_members(arena, ty) {
            let mut read = None;
            let mut write = None;
            crate::ty::query::visit_members(
                arena,
                self.registry(),
                member_ty,
                crate::ty::query::MemberQuery {
                    filter: crate::ty::query::MemberFilter::Receiver,
                    include_private: true,
                    ..crate::ty::query::MemberQuery::INSTANCE_PUBLIC_RAW
                },
                |found| {
                    if found.name != name {
                        return true;
                    }
                    if !found.signature.is_accessor {
                        return false;
                    }
                    if read.is_none() && found.signature.read_ty.is_some() {
                        read = Some(found.signature.read_throws);
                    }
                    if write.is_none() && found.signature.write_ty.is_some() {
                        write = Some(found.signature.write_throws);
                    }
                    read.is_none() || write.is_none()
                },
            );
            if let Some(ty) = read {
                reads.push(ty);
            }
            if let Some(ty) = write {
                writes.push(ty);
            }
        }
        (union_throws(arena, reads), union_throws(arena, writes))
    }

    /// Displays a type for diagnostics.
    pub(crate) fn display(&self, ty: TypeId) -> String {
        self.arena().display(ty, self.symbols())
    }

    /// Returns whether `source` is assignable to `target`.
    pub(crate) fn is_assignable(&self, source: TypeId, target: TypeId) -> bool {
        crate::ty::is_assignable(self.world, source, target)
    }

    /// Reports an error diagnostic with a code and primary label.
    pub(crate) fn error(
        &self,
        diagnostics: &mut DiagnosticBag,
        code: &'static str,
        message: String,
        span: Span,
        label: impl Into<String>,
    ) {
        diagnostics.push(
            Diagnostic::error(message)
                .with_code(code)
                .with_primary(span, label),
        );
    }
}

/// Extracts the rejection members produced by awaiting `ty`.
///
/// Promise members contribute their second type argument; non-promise union
/// members contribute nothing. `never`, `error`, and `unknown` are ignored.
pub(crate) fn promise_rejections(arena: &TypeArena, ty: TypeId) -> Vec<TypeId> {
    let mut out = Vec::new();
    collect_promise_rejections(arena, ty, &mut out, 0);
    out.sort_unstable();
    out.dedup();
    out
}

fn collect_promise_rejections(arena: &TypeArena, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    match arena.get(ty) {
        Type::Union(members) => {
            for &member in members {
                collect_promise_rejections(arena, member, out, depth + 1);
            }
        }
        Type::Nominal { symbol, args } if arena.well_known().is_promise(*symbol) => {
            let error = args.get(1).copied().unwrap_or(TypeId::NEVER);
            push_error_members(arena, error, out, depth + 1);
        }
        _ => {}
    }
}

fn push_error_members(arena: &TypeArena, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    match arena.get(ty) {
        Type::Never | Type::Error | Type::Unknown => {}
        Type::Union(members) => {
            for &member in members {
                push_error_members(arena, member, out, depth + 1);
            }
        }
        _ => out.push(ty),
    }
}

/// Returns the declared rejection type of a `Promise<T, E>` return type.
pub(crate) fn promise_error_type(arena: &TypeArena, ty: TypeId) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Nominal { symbol, args } if arena.well_known().is_promise(*symbol) => {
            Some(args.get(1).copied().unwrap_or(TypeId::NEVER))
        }
        Type::Union(members) => members
            .iter()
            .find_map(|member| promise_error_type(arena, *member)),
        _ => None,
    }
}

/// Returns the return type of a callable, looking through optional unions.
pub(crate) fn callable_return_type(arena: &TypeArena, ty: TypeId) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(callable) => Some(callable.return_type),
        Type::Union(members) => members
            .iter()
            .find_map(|member| callable_return_type(arena, *member)),
        _ => None,
    }
}

/// Returns whether a type is directly callable.
pub(crate) fn is_callable_type(arena: &TypeArena, ty: TypeId) -> bool {
    callable_return_type(arena, ty).is_some()
}

/// Flattens a union after stripping `null`, `undefined`, and `never`.
pub(crate) fn non_nullish_members(arena: &TypeArena, ty: TypeId) -> Vec<TypeId> {
    let mut out = Vec::new();
    collect_non_nullish(arena, ty, &mut out, 0);
    out.sort_unstable();
    out.dedup();
    out
}

fn union_throws(arena: &TypeArena, mut values: Vec<TypeId>) -> TypeId {
    values.retain(|&ty| !matches!(ty, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN));
    values.sort_unstable();
    values.dedup();
    match values.as_slice() {
        [] => TypeId::NEVER,
        [only] => *only,
        _ => arena.lookup_union(&values).unwrap_or(TypeId::UNKNOWN),
    }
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

/// Builds a type-parameter substitution map for a nominal instance.
pub(crate) fn type_param_subst(
    registry: &NominalRegistry,
    symbol: SymbolId,
    args: &[TypeId],
) -> HashMap<SymbolId, TypeId> {
    let mut subst = HashMap::new();
    let Some(params) = registry.type_params(symbol) else {
        return subst;
    };
    for (index, param) in params.iter().enumerate() {
        if let Some(arg) = args.get(index) {
            subst.insert(param.symbol, *arg);
        } else if let Some(default) = param.default {
            subst.insert(param.symbol, default);
        }
    }
    subst
}

fn collect_callable_throws(arena: &TypeArena, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    match arena.get(ty) {
        Type::Callable(callable) => {
            if callable.throws != TypeId::NEVER {
                out.push(callable.throws);
            }
        }
        Type::OverloadSet(signatures) => {
            for &signature in signatures {
                collect_callable_throws(arena, signature, out, depth + 1);
            }
        }
        Type::Union(members) => {
            for &member in members {
                collect_callable_throws(arena, member, out, depth + 1);
            }
        }
        _ => {}
    }
}
