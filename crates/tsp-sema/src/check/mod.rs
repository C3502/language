//! Bidirectional type checker for TSP (Phase 2 Milestone 2B-2).
//!
//! [`check_modules`] consumes a completed [`NameAnalysis`] and its
//! [`TypeWorld`], walks every loaded module, checks declaration contracts and
//! the bodies of non-declaration `.tsp` modules, and returns a
//! [`TypeCheckResult`] with expression types, binding types, resolved calls,
//! and diagnostics.
//!
//! The checker is split by responsibility:
//! - `contracts` validates inheritance, interfaces, abstract members, default
//!   method conflicts, and duplicate callable signatures;
//! - `operators` implements unary/binary/update operators and fixed operator
//!   protocols from `std/operator`;
//! - `calls` resolves functions, methods, constructors, callable values,
//!   generics, overloads, and trailing closures;
//! - `expr` synthesizes and checks expressions;
//! - `stmt` checks statements and declaration bodies.

mod calls;
mod capability;
mod contracts;
mod expr;
mod narrowing;
mod operators;
mod stmt;

mod decl_index;
mod effect_safety;
mod members;
mod overloads;
mod param_effects;
mod setup;

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{Annotation, Expr, Parameter, TypeNode, TypeParameter};

use crate::model::MemberSummary;
use crate::module_graph::ModuleId;
use crate::symbol::{ScopeId, SymbolId};
use crate::ty::arena::{CallableParam, TypeArena};
use crate::ty::lower::{substitute, TypeEnv, TypeLowerer};
use crate::ty::{
    is_assignable, is_equivalent, CallableType, MemberSig, Type, TypeId, TypeWorld, WellKnownTypes,
};
use crate::{ModuleNodeId, NameAnalysis};
pub(crate) use decl_index::DeclRef;
pub(crate) use setup::check_analysis;
use setup::Protocols;
pub use setup::{
    check_disk_file, check_disk_file_with_target, check_file, check_file_with_target,
    check_project, check_project_with_options, check_project_with_target,
};

/// How one call expression was resolved.
///
/// Later IR lowering consumes this map directly instead of re-running overload
/// resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedCall {
    /// A free function selected an overload at `overload_index`.
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    /// An instance or static method selected an overload at `overload_index`.
    Method {
        owner: SymbolId,
        name: String,
        overload_index: usize,
    },
    /// A constructor selected an overload at `overload_index`.
    Constructor {
        class_symbol: SymbolId,
        overload_index: usize,
    },
    /// Construction through a widened value. Each possible runtime class has
    /// its own overload index (not the index in the exposed signature set).
    ConstructValue { targets: Vec<(SymbolId, usize)> },
    /// A fixed `std/operator` protocol method supplied the operation.
    OperatorProtocol { protocol: SymbolId, method: String },
    /// A callable value (function type or callable interface) was invoked.
    CallableValue,
    /// Project this signature from a first-class overload set before calling.
    OverloadValue { index: usize },
}

/// Parsed form of one built-in `@Inject` / `@Provide` binding annotation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityAnnotation {
    /// `@Inject` / `@Inject("tag")` on an uninitialized `const x: T` or readonly
    /// class field: requests `(declared type, tag?)`.
    InjectBinding {
        /// Optional compile-time tag.
        tag: Option<String>,
    },
    /// `@Provide` on a `const` / `using` / `await using` variable declaration.
    Provide {
        /// Exact keys exported by this declaration.
        keys: Vec<crate::ty::CapabilityKey>,
    },
}

/// Stable declaration identity for one method overload.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MethodKey {
    pub owner: SymbolId,
    pub name: String,
    pub is_static: bool,
    pub overload_index: usize,
}

/// Virtual slot and the implementation chosen for a class.
#[derive(Clone, Debug)]
pub struct MethodAlias {
    pub slot: MethodKey,
    pub implementation: MethodKey,
}

/// One actual argument bound to a callable parameter slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallArgumentSlot {
    pub(crate) param_index: usize,
    pub(crate) argument: CallArgument,
}

/// Source identity of an argument selected for a callable parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallArgument {
    Expr(tsp_syntax::ast::NodeId),
    TrailingClosure(Span),
}

/// Output of the bidirectional type-checking pass.
#[derive(Clone, Debug, Default)]
pub struct TypeCheckResult {
    /// Inferred type of each expression, keyed by module and node id.
    pub expr_types: HashMap<ModuleNodeId, TypeId>,
    /// Source span of each checked expression, used to attach post-pass
    /// aggregation to closure expression types.
    pub expr_spans: HashMap<ModuleNodeId, Span>,
    /// Inferred type of each declared parameter, variable, and field.
    pub binding_types: HashMap<SymbolId, TypeId>,
    /// How each call expression was resolved.
    pub resolved_calls: HashMap<ModuleNodeId, ResolvedCall>,
    /// Synchronous error union produced by each call expression.
    pub call_throws: HashMap<ModuleNodeId, TypeId>,
    /// Type of the callee expression for each call expression. Throws
    /// inference uses this to re-evaluate callable-value calls after inferred
    /// contracts grow.
    pub(crate) call_callee_types: HashMap<ModuleNodeId, TypeId>,
    /// Type-parameter substitutions selected for each call expression.
    ///
    /// The throws-inference pass re-evaluates call errors after inferred
    /// contracts grow, without re-running overload resolution.
    pub(crate) call_substitutions: HashMap<ModuleNodeId, HashMap<SymbolId, TypeId>>,
    /// Call-site instantiated signature for generic or overloaded calls,
    /// keyed by module and call expression node id. Editor hovers use this to
    /// display concrete parameter and return types for the selected overload.
    pub(crate) call_signatures: HashMap<ModuleNodeId, TypeId>,
    /// Contextual `@Throws` contract of arrow functions and trailing closures,
    /// keyed by their source span. A missing entry means the body contract is
    /// inferred rather than constrained by an expected callable type.
    pub(crate) closure_context_throws: HashMap<Span, TypeId>,
    /// Capability keys explicitly declared by an arrow's trailing `with`
    /// clause. Closure types also carry eager inference-only keys, so the
    /// effects pass reads the authored contract from here.
    pub(crate) closure_declared_injects: HashMap<Span, Vec<crate::ty::CapabilityKey>>,
    /// Callable type produced for each trailing closure, keyed by block span.
    /// Throws inference updates this entry together with expression types.
    pub(crate) closure_types: HashMap<Span, TypeId>,
    /// Eagerly scanned effect row of an inline closure body, keyed by the
    /// arrow/block span. Used only as an inference aid for generic callbacks
    /// (`Action<T with E>`); the post-check effects pass remains authoritative.
    pub(crate) closure_rows: HashMap<Span, TypeId>,
    /// Parameter-to-argument slots selected for each successful call. Effect
    /// analysis uses these mappings to instantiate parameter-level `@Throws`
    /// and `@Inject` polymorphism without re-running overload resolution.
    pub(crate) call_argument_slots: HashMap<ModuleNodeId, Vec<CallArgumentSlot>>,
    /// Parsed `@Inject` / `@Provide` binding annotations keyed by annotation span.
    pub(crate) capability_annotations: HashMap<Span, CapabilityAnnotation>,
    pub(crate) method_values: HashMap<ModuleNodeId, Vec<MethodKey>>,
    pub(crate) overload_projections: HashMap<ModuleNodeId, usize>,
    pub(crate) resolved_methods: HashMap<ModuleNodeId, MethodKey>,
    pub(crate) method_aliases: HashMap<SymbolId, Vec<MethodAlias>>,
    pub(crate) overloaded_slots: HashSet<MethodKey>,
    pub(crate) invalid_macro_bodies: HashSet<SymbolId>,
    /// Declaration ↔ implementation links built from `@Implementation` and
    /// same-directory same-stem `.d.tsp` / `.tsp` pairs.
    pub implementation_links: Vec<crate::impl_links::ImplementationLink>,
    /// Type-checking facts recorded for each `catch (Eff.op(...), resume)`
    /// handler, keyed by the span of the effect catch pattern.
    pub effect_catches: HashMap<Span, EffectCatchInfo>,
    /// Resolved effect operation symbols for `Eff.op` references in handlers.
    pub effect_catch_operations: HashMap<Span, SymbolId>,
    /// Diagnostics produced during type checking.
    pub diagnostics: DiagnosticBag,
}

/// Facts recorded for one `catch (Eff.op(...), resume)` clause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectCatchInfo {
    /// The `effect` declaration symbol named by the handler.
    pub effect_symbol: SymbolId,
    /// Instantiated effect type (`State<Int>`), including inferred type
    /// arguments when the source omitted them.
    pub effect_type: TypeId,
    /// Operation name caught by the handler.
    pub operation: String,
    /// Whether the handler carried an `if (...)` guard.
    pub guarded: bool,
    /// Return type of the caught operation.
    pub operation_return: TypeId,
    /// Recoverable errors declared by the caught operation (`@Throws(E)`),
    /// or `never` when the operation has no `@Throws`.
    pub operation_throws: TypeId,
    /// Unhandled recoverable errors that resuming may carry (`never` for an
    /// async handler, where they flow into `Promise` rejection instead).
    pub resume_error: TypeId,
    /// Whether the enclosing `try` group required an async `Result`.
    pub is_async: bool,
    /// Inferred type of the `ctx` (`CatchContext<...>`) binding.
    pub resume_type: TypeId,
}

/// Complete output of a type-checking run.
pub struct TypeCheckOutput {
    pub analysis: NameAnalysis,
    pub world: TypeWorld,
    pub checked: TypeCheckResult,
}

impl TypeCheckOutput {
    /// Declaration ↔ implementation links resolved for this run.
    pub fn implementation_links(&self) -> &[crate::impl_links::ImplementationLink] {
        &self.checked.implementation_links
    }

    /// Returns whether name resolution, type lowering, or type checking produced
    /// any errors.
    pub fn has_errors(&self) -> bool {
        self.analysis.diagnostics.has_errors()
            || self.world.diagnostics.has_errors()
            || self.checked.diagnostics.has_errors()
    }

    /// Returns every diagnostic in deterministic pass order.
    pub fn all_diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = self.analysis.diagnostics.clone().into_vec();
        diagnostics.extend(self.world.diagnostics.iter().cloned());
        diagnostics.extend(self.checked.diagnostics.iter().cloned());
        diagnostics
    }
}

/// Lexical binding tracked by the checker for a parameter, local, or field.
#[derive(Clone, Debug)]
pub(crate) struct LocalBinding {
    pub(crate) symbol: Option<SymbolId>,
    pub(crate) ty: TypeId,
    pub(crate) mutable: bool,
    pub(crate) initialized: bool,
}

/// Return-checking context for the innermost function, method, or arrow body.
#[derive(Clone, Debug)]
pub(crate) struct ReturnContext {
    /// Type accepted by `return` statements and implicit tail expressions.
    pub(crate) body_return: TypeId,
    /// Whether the callable is a constructor (no value returns).
    pub(crate) is_constructor: bool,
    /// Whether the callable is async and therefore permits `await`.
    pub(crate) is_async: bool,
    /// Types collected from `return` statements when no return annotation is
    /// present. Arrow functions and functions use these for return inference.
    pub(crate) inferred_returns: Vec<TypeId>,
    pub(crate) generator: Option<GeneratorContext>,
}

#[derive(Clone, Debug)]
pub(crate) struct GeneratorContext {
    pub(crate) yield_type: TypeId,
    pub(crate) infer_yield: bool,
    pub(crate) inferred_yields: Vec<TypeId>,
}

/// Class or interface context for `this`, `super`, and access control.
#[derive(Clone, Debug)]
pub(crate) struct ClassContext {
    /// Symbol of the enclosing class or interface.
    pub(crate) symbol: SymbolId,
    /// Type of `this` in instance context, or `ConstructorOf` in static context.
    pub(crate) this_type: TypeId,
    /// Base class instance type for `super`, if any.
    pub(crate) super_type: Option<TypeId>,
}

/// One member found by [`TypeChecker::lookup_member`].
#[derive(Clone, Debug)]
pub(crate) struct MemberLookup {
    /// Declaring class or interface.
    pub(crate) owner: SymbolId,
    pub(crate) read_owner: SymbolId,
    pub(crate) write_owner: SymbolId,
    /// Signature as declared on the owner.
    pub(crate) sig: MemberSig,
    /// Shared semantic identity and editor metadata for this lookup.
    ///
    /// Type-checking still needs the access-control details above, while LSP
    /// consumers use the same descriptor contract for declaration identity,
    /// static policy, and enum payload metadata.
    pub(crate) summary: MemberSummary,
}

/// Stateful checker borrowing a read-only name analysis and mutable type world.
pub(crate) struct TypeChecker<'a> {
    pub(crate) analysis: &'a NameAnalysis,
    pub(crate) world: &'a mut TypeWorld,
    pub(crate) result: TypeCheckResult,
    pub(crate) decls: HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
    pub(crate) type_param_decls: HashMap<SymbolId, TypeParameter>,
    pub(crate) span_symbols: HashMap<Span, SymbolId>,
    pub(crate) protocols: Protocols,
    pub(crate) module: ModuleId,
    pub(crate) module_scope: ScopeId,
    pub(crate) type_envs: Vec<TypeEnv>,
    pub(crate) locals: Vec<HashMap<String, LocalBinding>>,
    pub(crate) returns: Vec<ReturnContext>,
    pub(crate) classes: Vec<ClassContext>,
    pub(crate) in_trailing_closure: bool,
    /// Non-zero while checking a macro body. `useMacroContext()` is a
    /// compile-time builtin and is only valid in that context.
    pub(crate) macro_body_depth: usize,
    pub(crate) match_yields: Vec<(Option<TypeId>, Vec<TypeId>)>,
    pub(crate) generator_return_types: HashMap<(ModuleId, Span), TypeId>,
    pub(crate) in_progress_bodies: HashSet<Span>,
    pub(crate) checked_bodies: HashSet<Span>,
    /// Flow-sensitive overlays for local bindings.  The declared type remains
    /// in `LocalBinding`; this map is only consulted for reads and is cleared
    /// whenever a mutable binding is assigned.
    pub(crate) narrowed_types: HashMap<SymbolId, TypeId>,
    pub(crate) narrowing_mutations: HashSet<SymbolId>,
    /// Stack of flags, one per `try` group currently being checked. `await`
    /// encountered while a flag is active marks the whole group asynchronous,
    /// which decides the `resume` signature of its effect handlers.
    pub(crate) try_await_stack: Vec<bool>,
    /// Effect-row variables declared by the callable whose body is currently
    /// being checked. A call that still requires an uninstantiated row
    /// variable is only legal when that variable is declared here.
    pub(crate) current_row_vars: Vec<SymbolId>,
}

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Shared helpers used by child modules
    // ------------------------------------------------------------------

    pub(crate) fn arena(&self) -> &TypeArena {
        &self.world.arena
    }

    pub(crate) fn arena_mut(&mut self) -> &mut TypeArena {
        &mut self.world.arena
    }

    pub(crate) fn well_known(&self) -> &WellKnownTypes {
        self.world.arena.well_known()
    }

    /// Returns the top of the type-environment stack, if one is present.
    pub(crate) fn current_env(&self) -> Option<&TypeEnv> {
        self.type_envs.last()
    }

    /// Clones the active type environment, falling back to an empty
    /// module-scoped environment if the stack is unexpectedly empty.
    pub(crate) fn current_env_cloned(&self) -> TypeEnv {
        self.current_env()
            .cloned()
            .unwrap_or_else(|| TypeEnv::new(self.module_scope))
    }

    /// Returns the active type scope, falling back to the module scope.
    pub(crate) fn current_env_scope(&self) -> crate::symbol::ScopeId {
        self.current_env()
            .map_or(self.module_scope, |env| env.scope)
    }

    pub(crate) fn lower_type(&mut self, ty: &TypeNode) -> TypeId {
        match self.type_envs.last() {
            Some(env) => self.world.lower(self.analysis, ty, env),
            None => TypeId::UNKNOWN,
        }
    }

    /// Lowers `@Throws(...)` while also recognizing references to callable
    /// parameters of the annotated declaration.
    pub(crate) fn annotation_throws_and_params(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
        is_async: bool,
        params: &[CallableParam],
    ) -> (TypeId, Vec<usize>) {
        TypeLowerer::new(self.analysis, self.world).throws_and_params_from_annotations(
            annotations,
            env,
            is_async,
            params,
        )
    }

    /// Lowers `@Inject(...)` while preserving references to callable
    /// parameters for parameter-level capability polymorphism.
    pub(crate) fn annotation_injects_and_params(
        &mut self,
        annotations: &[Annotation],
        env: &TypeEnv,
        params: &[CallableParam],
    ) -> (Vec<crate::ty::CapabilityKey>, Vec<usize>) {
        TypeLowerer::new(self.analysis, self.world).injects_and_params_from_annotations(
            annotations,
            env,
            params,
        )
    }

    /// Lowers parameter-level `@Forward` annotations on an authored parameter
    /// list against the corresponding lowered callable parameters.
    pub(crate) fn annotation_forward_params(
        &mut self,
        ast_params: &[Parameter],
        params: &[CallableParam],
    ) -> Vec<usize> {
        TypeLowerer::new(self.analysis, self.world).forward_params_from_params(ast_params, params)
    }

    pub(crate) fn lower_type_in(&mut self, ty: &TypeNode, env: &TypeEnv) -> TypeId {
        self.world.lower(self.analysis, ty, env)
    }

    pub(crate) fn push_env(&mut self, env: TypeEnv) {
        self.type_envs.push(env);
    }

    pub(crate) fn pop_env(&mut self) {
        self.type_envs.pop();
    }

    pub(crate) fn push_locals(&mut self) {
        self.locals.push(HashMap::new());
    }

    pub(crate) fn pop_locals(&mut self) {
        self.locals.pop();
    }

    pub(crate) fn narrowed_snapshot(&self) -> HashMap<SymbolId, TypeId> {
        self.narrowed_types.clone()
    }

    pub(crate) fn restore_narrowed(&mut self, snapshot: &HashMap<SymbolId, TypeId>) {
        self.narrowed_types = snapshot.clone();
    }

    pub(crate) fn clear_narrowed(&mut self, symbol: SymbolId) {
        self.narrowed_types.remove(&symbol);
        self.narrowing_mutations.insert(symbol);
    }

    pub(crate) fn apply_narrowed(&mut self, facts: &HashMap<SymbolId, TypeId>) {
        for (symbol, ty) in facts {
            self.narrowed_types.insert(*symbol, *ty);
        }
    }

    /// Isolates flow changes in a nested callable. Facts about bindings that
    /// are never reassigned can be read in the body. Other captures may have
    /// changed by the time the closure executes.
    pub(crate) fn begin_nested_narrowing(
        &mut self,
    ) -> (HashMap<SymbolId, TypeId>, HashSet<SymbolId>) {
        let narrowed = self.narrowed_snapshot();
        self.narrowed_types
            .retain(|symbol, _| !self.analysis.written_bindings.contains(symbol));
        (narrowed, std::mem::take(&mut self.narrowing_mutations))
    }

    /// Restore the enclosing flow, invalidating only symbols written by the
    /// body that are still in scope after its local bindings have been popped.
    pub(crate) fn finish_nested_narrowing(
        &mut self,
        narrowed: HashMap<SymbolId, TypeId>,
        outer_mutations: HashSet<SymbolId>,
    ) {
        let inner_mutations = std::mem::replace(&mut self.narrowing_mutations, outer_mutations);
        self.narrowed_types = narrowed;
        for symbol in inner_mutations {
            if self.local_by_symbol(symbol).is_some() {
                self.clear_narrowed(symbol);
            }
        }
    }

    pub(crate) fn bind_local(&mut self, name: &str, binding: LocalBinding) {
        if let Some(frame) = self.locals.last_mut() {
            frame.insert(name.to_string(), binding);
        }
    }

    pub(crate) fn lookup_local(&self, name: &str) -> Option<LocalBinding> {
        self.locals
            .iter()
            .rev()
            .find_map(|frame| frame.get(name).cloned())
    }

    pub(crate) fn set_local_initialized(&mut self, name: &str, initialized: bool) {
        for frame in self.locals.iter_mut().rev() {
            if let Some(binding) = frame.get_mut(name) {
                binding.initialized = initialized;
                return;
            }
        }
    }

    pub(crate) fn initialized_snapshot(&self) -> HashMap<SymbolId, bool> {
        self.locals
            .iter()
            .flat_map(|frame| frame.values())
            .filter_map(|binding| binding.symbol.map(|s| (s, binding.initialized)))
            .collect()
    }

    pub(crate) fn restore_initialized(&mut self, snapshot: &HashMap<SymbolId, bool>) {
        for frame in &mut self.locals {
            for binding in frame.values_mut() {
                if let Some(symbol) = binding.symbol {
                    if let Some(value) = snapshot.get(&symbol) {
                        binding.initialized = *value;
                    }
                }
            }
        }
    }

    pub(crate) fn merge_initialized(
        &mut self,
        left: &HashMap<SymbolId, bool>,
        right: &HashMap<SymbolId, bool>,
    ) {
        for frame in &mut self.locals {
            for binding in frame.values_mut() {
                if let Some(symbol) = binding.symbol {
                    binding.initialized = left.get(&symbol).copied().unwrap_or(false)
                        && right.get(&symbol).copied().unwrap_or(false);
                }
            }
        }
    }

    pub(crate) fn symbol_at(&self, span: Span) -> Option<SymbolId> {
        self.span_symbols.get(&span).copied()
    }

    pub(crate) fn record_binding(&mut self, symbol: Option<SymbolId>, ty: TypeId) {
        if let Some(symbol) = symbol {
            self.world.value_types.insert(symbol, ty);
            self.result.binding_types.insert(symbol, ty);
        }
    }

    pub(crate) fn record_expr(&mut self, expr: &Expr, ty: TypeId) {
        self.result.expr_types.insert((self.module, expr.id), ty);
        self.result
            .expr_spans
            .insert((self.module, expr.id), expr.span);
    }

    pub(crate) fn record_call(&mut self, expr: &Expr, call: ResolvedCall) {
        self.result.resolved_methods.remove(&(self.module, expr.id));
        self.result
            .resolved_calls
            .insert((self.module, expr.id), call);
    }

    pub(crate) fn error(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: Span,
    ) -> TypeId {
        let message = message.into();
        self.result.diagnostics.push(
            Diagnostic::error(message.clone())
                .with_code(code)
                .with_primary(span, message),
        );
        TypeId::ERROR
    }

    /// Returns whether the current lexical context permits `await`.
    ///
    /// An empty return stack means module top level, where top-level `await`
    /// is allowed. Nested class initializers and trailing closures install a
    /// synchronous context even when their enclosing context is async.
    pub(crate) fn await_allowed(&self) -> bool {
        self.returns.last().is_none_or(|context| context.is_async)
    }

    /// Runs `check` in a synchronous context without changing the enclosing
    /// return-inference state.
    pub(crate) fn with_sync_await_context<T>(&mut self, check: impl FnOnce(&mut Self) -> T) -> T {
        self.returns.push(ReturnContext {
            body_return: TypeId::UNKNOWN,
            is_constructor: false,
            is_async: false,
            inferred_returns: Vec::new(),
            generator: None,
        });
        let result = check(self);
        self.returns.pop();
        result
    }

    /// Rejects references to the compile-time macro-context builtin outside a
    /// macro body. Checking this at every value reference also catches aliases
    /// such as `const access = useMacroContext`, not just direct calls.
    pub(crate) fn check_macro_context_use(&mut self, symbol: SymbolId, span: Span) {
        if self.macro_body_depth == 0 && self.protocols.use_macro_context == Some(symbol) {
            self.error(
                "E3072",
                "`useMacroContext()` is only available inside a macro body",
                span,
            );
        }
    }

    pub(crate) fn display(&self, ty: TypeId) -> String {
        self.world.arena.display(ty, &self.analysis.symbols)
    }

    pub(crate) fn is_assignable(&self, source: TypeId, target: TypeId) -> bool {
        is_assignable(self.world, source, target)
    }

    pub(crate) fn is_assignable_allowing_capabilities(
        &self,
        source: TypeId,
        target: TypeId,
    ) -> bool {
        crate::ty::subtype::is_assignable_allowing_capabilities(self.world, source, target)
    }

    pub(crate) fn is_equivalent(&self, left: TypeId, right: TypeId) -> bool {
        is_equivalent(&self.world.arena, left, right)
    }

    /// Returns the nominal symbol and type arguments if `ty` is nominal.
    pub(crate) fn nominal_parts(&self, ty: TypeId) -> Option<(SymbolId, Vec<TypeId>)> {
        match self.arena().get(ty) {
            Type::Nominal { symbol, args } => Some((*symbol, args.clone())),
            _ => None,
        }
    }

    pub(crate) fn generator_parts(&self, ty: TypeId) -> Option<(TypeId, TypeId)> {
        let (symbol, args) = self.nominal_parts(ty)?;
        if self.protocols.generator == Some(symbol) && args.len() >= 2 {
            Some((args[0], args[1]))
        } else {
            None
        }
    }

    pub(crate) fn generator_type(&mut self, yielded: TypeId, returned: TypeId) -> TypeId {
        let Some(symbol) = self.protocols.generator else {
            return TypeId::UNKNOWN;
        };
        let output = self
            .protocols
            .iterator_result
            .map(|result| self.arena_mut().nominal(result, vec![yielded, returned]))
            .unwrap_or(TypeId::UNKNOWN);
        self.arena_mut()
            .nominal(symbol, vec![yielded, returned, output])
    }

    /// Builds a substitution map from a nominal declaration's type parameters.
    pub(crate) fn nominal_subst(
        &self,
        symbol: SymbolId,
        args: &[TypeId],
    ) -> HashMap<SymbolId, TypeId> {
        let mut subst = HashMap::new();
        if let Some(params) = self.world.registry.type_params(symbol) {
            for (param, arg) in params.iter().zip(args) {
                subst.insert(param.symbol, *arg);
            }
        }
        subst
    }

    pub(crate) fn substitute_type(
        &mut self,
        ty: TypeId,
        subst: &HashMap<SymbolId, TypeId>,
    ) -> TypeId {
        if subst.is_empty() {
            return ty;
        }
        substitute(&mut self.world.arena, ty, subst)
    }

    /// Replaces `this` inside `ty` with `receiver`, recursively.
    pub(crate) fn replace_this(&mut self, ty: TypeId, receiver: TypeId) -> TypeId {
        if ty == TypeId::THIS {
            return receiver;
        }
        if !self.contains_this(ty, &mut HashSet::new()) {
            return ty;
        }
        let lowered = match self.arena().get(ty).clone() {
            Type::Nominal { symbol, args } => {
                let args = args
                    .into_iter()
                    .map(|arg| self.replace_this(arg, receiver))
                    .collect();
                self.arena_mut().nominal(symbol, args)
            }
            Type::Union(members) => {
                let members: Vec<_> = members
                    .into_iter()
                    .map(|member| self.replace_this(member, receiver))
                    .collect();
                self.arena_mut().union(&members)
            }
            Type::Intersection(members) => {
                let members: Vec<_> = members
                    .into_iter()
                    .map(|member| self.replace_this(member, receiver))
                    .collect();
                self.arena_mut().intersection(&members)
            }
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let elements = elements
                    .into_iter()
                    .map(|mut element| {
                        element.ty = self.replace_this(element.ty, receiver);
                        element
                    })
                    .collect();
                self.arena_mut().intern(Type::Tuple {
                    is_readonly,
                    elements,
                })
            }
            Type::Callable(callable) => {
                let params = callable
                    .params
                    .into_iter()
                    .map(|mut param| {
                        param.ty = self.replace_this(param.ty, receiver);
                        param
                    })
                    .collect();
                let return_type = self.replace_this(callable.return_type, receiver);
                self.arena_mut().intern(Type::Callable(CallableType {
                    params,
                    return_type,
                    ..callable
                }))
            }
            _ => ty,
        };
        lowered
    }

    fn contains_this(&self, ty: TypeId, seen: &mut HashSet<TypeId>) -> bool {
        if ty == TypeId::THIS {
            return true;
        }
        if !seen.insert(ty) {
            return false;
        }
        match self.arena().get(ty) {
            Type::Nominal { args, .. } => args.iter().any(|arg| self.contains_this(*arg, seen)),
            Type::Union(members) | Type::Intersection(members) => members
                .iter()
                .any(|member| self.contains_this(*member, seen)),
            Type::Tuple { elements, .. } => elements
                .iter()
                .any(|element| self.contains_this(element.ty, seen)),
            Type::Callable(callable) => {
                callable
                    .params
                    .iter()
                    .any(|param| self.contains_this(param.ty, seen))
                    || self.contains_this(callable.return_type, seen)
            }
            _ => false,
        }
    }

    /// Widens literal types to their enclosing primitive nominal.
    ///
    /// Unions are widened member by member so that a common type such as
    /// `1 | 2` collapses to `Int` rather than keeping both literal members.
    pub(crate) fn widen_literal(&mut self, ty: TypeId) -> TypeId {
        match self.arena().get(ty).clone() {
            Type::Literal(value) => match value {
                crate::ty::LiteralTypeValue::Int(_) => self
                    .well_known()
                    .int
                    .map(|symbol| self.arena_mut().nominal(symbol, Vec::new()))
                    .unwrap_or(ty),
                crate::ty::LiteralTypeValue::FloatBits(_) => self
                    .well_known()
                    .float
                    .map(|symbol| self.arena_mut().nominal(symbol, Vec::new()))
                    .unwrap_or(ty),
                crate::ty::LiteralTypeValue::String(_) => self
                    .well_known()
                    .string
                    .map(|symbol| self.arena_mut().nominal(symbol, Vec::new()))
                    .unwrap_or(ty),
                crate::ty::LiteralTypeValue::Bool(_) => self
                    .well_known()
                    .boolean
                    .map(|symbol| self.arena_mut().nominal(symbol, Vec::new()))
                    .unwrap_or(ty),
            },
            Type::Union(members) => {
                let widened: Vec<_> = members
                    .into_iter()
                    .map(|member| self.widen_literal(member))
                    .collect();
                self.arena_mut().union(&widened)
            }
            _ => ty,
        }
    }
}
