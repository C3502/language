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
mod contracts;
mod expr;
mod operators;
mod stmt;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    BlockStmt, ClassDeclaration, Declaration, Expr, FunctionDeclaration, InterfaceDeclaration,
    ModuleItem, NamespaceItem, Statement, StmtKind, TypeNode, TypeParameter,
};

use crate::module_graph::{DiskFs, MemoryFs, ModuleGraph, ModuleId, ModuleSource};
use crate::symbol::{ScopeId, SymbolId, SymbolKind};
use crate::target::CompilationTarget;
use crate::ty::arena::TypeArena;
use crate::ty::lower::{substitute, TypeEnv};
use crate::ty::{
    build_type_world, is_assignable, is_equivalent, CallableType, MemberSig, Type, TypeId,
    TypeWorld, WellKnownTypes,
};
use crate::{ModuleNodeId, NameAnalysis};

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
    /// A fixed `std/operator` protocol method supplied the operation.
    OperatorProtocol { protocol: SymbolId, method: String },
    /// A callable value (function type or callable interface) was invoked.
    CallableValue,
}

/// Output of the bidirectional type-checking pass.
#[derive(Clone, Debug, Default)]
pub struct TypeCheckResult {
    /// Inferred type of each expression, keyed by module and node id.
    pub expr_types: HashMap<ModuleNodeId, TypeId>,
    /// Inferred type of each declared parameter, variable, and field.
    pub binding_types: HashMap<SymbolId, TypeId>,
    /// How each call expression was resolved.
    pub resolved_calls: HashMap<ModuleNodeId, ResolvedCall>,
    /// Diagnostics produced during type checking.
    pub diagnostics: DiagnosticBag,
}

/// Complete output of a type-checking run.
pub struct TypeCheckOutput {
    pub analysis: NameAnalysis,
    pub world: TypeWorld,
    pub checked: TypeCheckResult,
}

impl TypeCheckOutput {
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

/// Loads `entry` and every referenced module through `fs`, then type-checks
/// for the host compilation target.
pub fn check_project(entry: &str, fs: &dyn ModuleSource) -> TypeCheckOutput {
    check_project_with_target(entry, fs, CompilationTarget::host())
}

/// Loads `entry` and every referenced module through `fs`, then type-checks
/// for an explicit compilation target.
pub fn check_project_with_target(
    entry: &str,
    fs: &dyn ModuleSource,
    target: CompilationTarget,
) -> TypeCheckOutput {
    let analysis = crate::analyze_project_with_target(entry, fs, target);
    check_analysis(analysis)
}

/// Type-checks one in-memory source file; the embedded standard library is
/// always available.
pub fn check_file(path: &str, text: &str) -> TypeCheckOutput {
    check_file_with_target(path, text, CompilationTarget::host())
}

/// Type-checks one in-memory source file for an explicit compilation target.
pub fn check_file_with_target(
    path: &str,
    text: &str,
    target: CompilationTarget,
) -> TypeCheckOutput {
    let fs = MemoryFs::new().with(path, text);
    check_project_with_target(path, &fs, target)
}

/// Reads `path` from disk and type-checks it together with its dependencies.
pub fn check_disk_file(path: &Path) -> Result<TypeCheckOutput, std::io::Error> {
    check_disk_file_with_target(path, CompilationTarget::host())
}

/// Reads `path` from disk and type-checks it for an explicit compilation target.
pub fn check_disk_file_with_target(
    path: &Path,
    target: CompilationTarget,
) -> Result<TypeCheckOutput, std::io::Error> {
    let _ = std::fs::read_to_string(path)?;
    let entry = path.to_string_lossy().into_owned();
    let analysis = crate::analyze_project_with_target(&entry, &DiskFs::new(), target);
    Ok(check_analysis(analysis))
}

/// Runs type lowering and bidirectional checking over a finished name analysis.
pub(crate) fn check_analysis(analysis: NameAnalysis) -> TypeCheckOutput {
    let mut world = build_type_world(&analysis);
    let checked = TypeChecker::new(&analysis, &mut world).check_modules();
    TypeCheckOutput {
        analysis,
        world,
        checked,
    }
}

/// Lexical binding tracked by the checker for a parameter, local, or field.
#[derive(Clone, Debug)]
pub(crate) struct LocalBinding {
    pub(crate) symbol: Option<SymbolId>,
    pub(crate) ty: TypeId,
    pub(crate) mutable: bool,
}

/// Return-checking context for the innermost function, method, or arrow body.
#[derive(Clone, Debug)]
pub(crate) struct ReturnContext {
    /// Type accepted by `return` statements and implicit tail expressions.
    pub(crate) body_return: TypeId,
    /// Whether the callable is a constructor (no value returns).
    pub(crate) is_constructor: bool,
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

/// Indexed declaration references used when resolving calls and contracts.
#[derive(Copy, Clone, Debug)]
pub(crate) enum DeclRef<'a> {
    Function(&'a FunctionDeclaration),
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
}

/// Operator and iterable protocol symbols resolved once from the standard
/// library.
#[derive(Clone, Debug, Default)]
pub(crate) struct Protocols {
    pub(crate) interfaces: HashMap<&'static str, SymbolId>,
    pub(crate) iterable: Option<SymbolId>,
    pub(crate) generator: Option<SymbolId>,
    pub(crate) iterator_result: Option<SymbolId>,
    pub(crate) quote_expression: Option<SymbolId>,
}

impl Protocols {
    pub(crate) fn get(&self, name: &str) -> Option<SymbolId> {
        self.interfaces.get(name).copied()
    }
}

/// One member found by [`TypeChecker::lookup_member`].
#[derive(Clone, Debug)]
pub(crate) struct MemberLookup {
    /// Declaring class or interface.
    pub(crate) owner: SymbolId,
    /// Signature as declared on the owner.
    pub(crate) sig: MemberSig,
    /// Member type with receiver type arguments and `this` substituted.
    pub(crate) ty: TypeId,
}

/// Stateful checker borrowing a read-only name analysis and mutable type world.
pub(crate) struct TypeChecker<'a> {
    pub(crate) analysis: &'a NameAnalysis,
    pub(crate) world: &'a mut TypeWorld,
    pub(crate) result: TypeCheckResult,
    pub(crate) decls: HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
    pub(crate) span_symbols: HashMap<Span, SymbolId>,
    pub(crate) protocols: Protocols,
    pub(crate) module: ModuleId,
    pub(crate) module_scope: ScopeId,
    pub(crate) type_envs: Vec<TypeEnv>,
    pub(crate) locals: Vec<HashMap<String, LocalBinding>>,
    pub(crate) returns: Vec<ReturnContext>,
    pub(crate) classes: Vec<ClassContext>,
    pub(crate) in_trailing_closure: bool,
    pub(crate) match_arm_depth: usize,
    pub(crate) generator_return_types: HashMap<(ModuleId, Span), TypeId>,
}

impl<'a> TypeChecker<'a> {
    pub(crate) fn new(analysis: &'a NameAnalysis, world: &'a mut TypeWorld) -> Self {
        let decls = build_decl_index(analysis);
        let mut span_symbols = HashMap::new();
        for symbol in analysis.symbols.iter_symbols() {
            span_symbols.entry(symbol.decl_span).or_insert(symbol.id);
        }
        let protocols = resolve_protocols(analysis);
        let entry = analysis.modules.entry;
        let module_scope = analysis.module_scopes[&entry];
        Self {
            analysis,
            world,
            result: TypeCheckResult::default(),
            decls,
            span_symbols,
            protocols,
            module: entry,
            module_scope,
            type_envs: vec![TypeEnv::new(module_scope)],
            locals: Vec::new(),
            returns: Vec::new(),
            classes: Vec::new(),
            in_trailing_closure: false,
            match_arm_depth: 0,
            generator_return_types: HashMap::new(),
        }
    }

    /// Checks every module: declaration contracts for all modules and runtime
    /// bodies for user `.tsp` modules.
    pub(crate) fn check_modules(mut self) -> TypeCheckResult {
        for module in module_check_order(&self.analysis.modules) {
            self.check_module(module);
        }
        self.result
    }

    fn check_module(&mut self, module: ModuleId) {
        let analysis = self.analysis;
        let loaded = analysis.modules.module(module);
        self.module = module;
        self.module_scope = self.analysis.module_scopes[&module];
        self.type_envs = vec![TypeEnv::new(self.module_scope)];
        self.locals.clear();
        self.returns.clear();
        self.classes.clear();
        self.in_trailing_closure = false;
        self.match_arm_depth = 0;

        self.check_module_contracts(module);
        if loaded.is_declaration_file {
            return;
        }
        for item in &loaded.ast.items {
            match item {
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
                ModuleItem::ExportDefault(default) => {
                    self.check_expr(&default.expr, None);
                }
                ModuleItem::Statement(statement) => self.check_statement(statement),
            }
        }
    }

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

    pub(crate) fn symbol_at(&self, span: Span) -> Option<SymbolId> {
        self.span_symbols.get(&span).copied()
    }

    pub(crate) fn record_binding(&mut self, symbol: Option<SymbolId>, ty: TypeId) {
        if let Some(symbol) = symbol {
            self.result.binding_types.insert(symbol, ty);
        }
    }

    pub(crate) fn record_expr(&mut self, expr: &Expr, ty: TypeId) {
        self.result.expr_types.insert((self.module, expr.id), ty);
    }

    pub(crate) fn record_call(&mut self, expr: &Expr, call: ResolvedCall) {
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

    pub(crate) fn display(&self, ty: TypeId) -> String {
        self.world.arena.display(ty, &self.analysis.symbols)
    }

    pub(crate) fn is_assignable(&self, source: TypeId, target: TypeId) -> bool {
        is_assignable(self.world, source, target)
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

    /// Computes the type-parameter scope introduced by `params`, falling back
    /// to `fallback` when there are none.
    pub(crate) fn type_scope_for_params(
        &self,
        params: &[TypeParameter],
        fallback: ScopeId,
    ) -> ScopeId {
        params
            .iter()
            .find_map(|param| {
                let symbol = self.world.span_symbols.get(&param.name.span)?;
                self.world.type_param_scopes.get(symbol).copied()
            })
            .unwrap_or(fallback)
    }

    /// Returns the lexical scope that should resolve types for `symbol`.
    pub(crate) fn symbol_type_scope(&self, symbol: SymbolId) -> ScopeId {
        let info = self.analysis.symbols.symbol(symbol);
        if let Some(decl_node) = info.decl_node {
            if let Some(decl) = self.decls.get(&(info.module, decl_node)) {
                return match decl {
                    DeclRef::Class(class) => {
                        let snapshot = self.symbol_binding_scope(symbol);
                        self.type_scope_for_params(&class.type_params, snapshot)
                    }
                    DeclRef::Interface(interface) => {
                        let snapshot = self.symbol_binding_scope(symbol);
                        self.type_scope_for_params(&interface.type_params, snapshot)
                    }
                    _ => self.symbol_binding_scope(symbol),
                };
            }
        }
        self.symbol_binding_scope(symbol)
    }

    pub(crate) fn symbol_binding_scope(&self, symbol: SymbolId) -> ScopeId {
        self.world
            .symbol_scopes
            .get(&symbol)
            .copied()
            .unwrap_or_else(|| {
                let module = self.analysis.symbols.symbol(symbol).module;
                self.analysis.module_scopes[&module]
            })
    }

    /// Builds an instance type for a class/interface symbol with type-parameter
    /// arguments.
    pub(crate) fn instance_nominal(&mut self, symbol: SymbolId, args: Vec<TypeId>) -> TypeId {
        self.arena_mut().nominal(symbol, args)
    }

    /// Returns the class/interface type arguments of a nominal receiver after
    /// evaluating its declared type-parameter defaults.
    pub(crate) fn declared_nominal(&mut self, symbol: SymbolId) -> TypeId {
        let params = self
            .world
            .registry
            .type_params(symbol)
            .unwrap_or(&[])
            .to_vec();
        let mut subst = HashMap::new();
        let mut args = Vec::new();
        for param in &params {
            let mut arg = param.default.unwrap_or_else(|| {
                self.arena_mut().intern(Type::TypeParam {
                    symbol: param.symbol,
                    name: param.name.clone(),
                })
            });
            if !subst.is_empty() {
                arg = self.substitute_type(arg, &subst);
            }
            subst.insert(param.symbol, arg);
            args.push(arg);
        }
        self.arena_mut().nominal(symbol, args)
    }

    /// Checks whether `symbol` is a class or interface; returns `true` for
    /// classes.
    pub(crate) fn is_class_symbol(&self, symbol: SymbolId) -> bool {
        matches!(self.analysis.symbols.symbol(symbol).kind, SymbolKind::Class)
    }

    /// Returns a class and its ancestors with type arguments substituted at
    /// each step.
    pub(crate) fn class_chain_with_args(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
    ) -> Vec<(SymbolId, Vec<TypeId>)> {
        let mut out = Vec::new();
        let mut current = Some((symbol, args));
        let mut seen = HashSet::new();
        while let Some((current_symbol, current_args)) = current {
            if !seen.insert(current_symbol) {
                break;
            }
            out.push((current_symbol, current_args.clone()));
            let Some(info) = self.world.registry.class(current_symbol).cloned() else {
                break;
            };
            current = info.base_class.and_then(|base| {
                let subst = self.nominal_subst(current_symbol, &current_args);
                let substituted = self.substitute_type(base, &subst);
                match self.arena().get(substituted).clone() {
                    Type::Nominal { symbol, args } => Some((symbol, args)),
                    _ => None,
                }
            });
        }
        out
    }

    /// Returns an interface and every transitively extended interface with
    /// substituted type arguments.
    pub(crate) fn interface_closure_with_args(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
    ) -> Vec<(SymbolId, Vec<TypeId>)> {
        let mut out = Vec::new();
        let mut stack = vec![(symbol, args)];
        let mut seen = HashSet::new();
        while let Some((current_symbol, current_args)) = stack.pop() {
            let key = self
                .arena_mut()
                .nominal(current_symbol, current_args.clone());
            if !seen.insert(key) {
                continue;
            }
            out.push((current_symbol, current_args.clone()));
            let Some(info) = self.world.registry.interface(current_symbol).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(current_symbol, &current_args);
            for extended in info.extends.iter().rev() {
                let substituted = self.substitute_type(*extended, &subst);
                if let Some((next_symbol, next_args)) = self.nominal_parts(substituted) {
                    stack.push((next_symbol, next_args));
                }
            }
        }
        out
    }

    /// Finds the type arguments supplied for `protocol` by an implementation
    /// on `receiver_ty`, searching classes, base classes, interfaces, and
    /// intersections.
    pub(crate) fn find_protocol_implementation(
        &mut self,
        receiver_ty: TypeId,
        protocol: SymbolId,
    ) -> Option<Vec<TypeId>> {
        let mut visited = HashSet::new();
        self.find_protocol_implementation_inner(receiver_ty, protocol, &mut visited)
    }

    fn find_protocol_implementation_inner(
        &mut self,
        receiver_ty: TypeId,
        protocol: SymbolId,
        visited: &mut HashSet<TypeId>,
    ) -> Option<Vec<TypeId>> {
        if !visited.insert(receiver_ty) {
            return None;
        }
        let (symbol, args) = match self.arena().get(receiver_ty).clone() {
            Type::Nominal { symbol, args } => (symbol, args),
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) =
                        self.find_protocol_implementation_inner(member, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                return None;
            }
            _ => return None,
        };
        if symbol == protocol {
            return Some(args);
        }
        if let Some(class) = self.world.registry.class(symbol).cloned() {
            let subst = self.nominal_subst(symbol, &args);
            for implemented in &class.implements {
                let substituted = self.substitute_type(*implemented, &subst);
                if let Some(found) = self.protocol_args_in_type(substituted, protocol, visited) {
                    return Some(found);
                }
            }
            if let Some(base) = class.base_class {
                let substituted = self.substitute_type(base, &subst);
                if let Some(found) =
                    self.find_protocol_implementation_inner(substituted, protocol, visited)
                {
                    return Some(found);
                }
            }
            return None;
        }
        let nominal = self.arena_mut().nominal(symbol, args);
        // `nominal` is interned and therefore usually the same `TypeId` that
        // was just inserted into `visited` above. `protocol_args_in_type`
        // tracks cycles of its own, so continue with a fresh set instead of
        // immediately short-circuiting on the receiver itself.
        let mut interface_visited = HashSet::new();
        self.protocol_args_in_type(nominal, protocol, &mut interface_visited)
    }

    fn protocol_args_in_type(
        &mut self,
        ty: TypeId,
        protocol: SymbolId,
        visited: &mut HashSet<TypeId>,
    ) -> Option<Vec<TypeId>> {
        if !visited.insert(ty) {
            return None;
        }
        match self.arena().get(ty).clone() {
            Type::Nominal { symbol, args } => {
                if symbol == protocol {
                    return Some(args);
                }
                let info = self.world.registry.interface(symbol).cloned()?;
                let subst = self.nominal_subst(symbol, &args);
                for extended in info.extends {
                    let substituted = self.substitute_type(extended, &subst);
                    if let Some(found) = self.protocol_args_in_type(substituted, protocol, visited)
                    {
                        return Some(found);
                    }
                }
                None
            }
            Type::Intersection(members) => {
                for member in members {
                    if let Some(found) = self.protocol_args_in_type(member, protocol, visited) {
                        return Some(found);
                    }
                }
                None
            }
            Type::TypeParam { symbol, .. } => {
                let constraint = self
                    .world
                    .registry
                    .type_params(symbol)?
                    .iter()
                    .find(|param| param.symbol == symbol)
                    .and_then(|param| param.constraint)?;
                self.protocol_args_in_type(constraint, protocol, visited)
            }
            _ => None,
        }
    }

    /// Looks up instance or static member `name` on a receiver type. Returned
    /// member types have receiver type arguments and `this` substituted.
    pub(crate) fn lookup_member(
        &mut self,
        receiver_ty: TypeId,
        name: &str,
        static_access: bool,
    ) -> Option<MemberLookup> {
        match self.arena().get(receiver_ty).clone() {
            Type::ConstructorOf(symbol) | Type::Namespace(symbol)
                if self.world.registry.class(symbol).is_some() && static_access =>
            {
                let params = self
                    .world
                    .registry
                    .type_params(symbol)
                    .unwrap_or(&[])
                    .to_vec();
                let args = params
                    .iter()
                    .map(|param| {
                        self.arena_mut().intern(Type::TypeParam {
                            symbol: param.symbol,
                            name: param.name.clone(),
                        })
                    })
                    .collect::<Vec<_>>();
                let receiver = self.arena_mut().nominal(symbol, args.clone());
                for (class_symbol, class_args) in self.class_chain_with_args(symbol, args) {
                    let info = self.world.registry.class(class_symbol)?.clone();
                    if let Some(sig) = info.members.get(name) {
                        if sig.is_static {
                            let ty = self.specialize_member_type(
                                sig.ty,
                                class_symbol,
                                &class_args,
                                receiver,
                            );
                            return Some(MemberLookup {
                                owner: class_symbol,
                                sig: sig.clone(),
                                ty,
                            });
                        }
                    }
                }
                None
            }
            // Module namespaces and namespace aliases expose their exports as
            // readonly members whose types come from the exported symbols.
            Type::Namespace(symbol) if self.world.registry.class(symbol).is_none() => {
                self.lookup_namespace_export(symbol, name)
            }
            Type::Nominal { symbol, args } => {
                if self.world.registry.class(symbol).is_some() {
                    let receiver = receiver_ty;
                    for (class_symbol, class_args) in self.class_chain_with_args(symbol, args) {
                        let info = self.world.registry.class(class_symbol)?.clone();
                        if let Some(sig) = info.members.get(name) {
                            if sig.is_static == static_access {
                                let ty = self.specialize_member_type(
                                    sig.ty,
                                    class_symbol,
                                    &class_args,
                                    receiver,
                                );
                                return Some(MemberLookup {
                                    owner: class_symbol,
                                    sig: sig.clone(),
                                    ty,
                                });
                            }
                        }
                    }
                    // Fall back to interface default methods.
                    let class_info = self.world.registry.class(symbol)?.clone();
                    let class_subst = self.nominal_subst(symbol, &self.nominal_args(receiver_ty));
                    for implemented in class_info.implements {
                        let substituted = self.substitute_type(implemented, &class_subst);
                        let Some((interface, interface_args)) = self.nominal_parts(substituted)
                        else {
                            continue;
                        };
                        if let Some(found) =
                            self.lookup_interface_member(interface, interface_args, name, receiver)
                        {
                            return Some(found);
                        }
                    }
                    None
                } else if self.world.registry.interface(symbol).is_some() {
                    self.lookup_interface_member(symbol, args, name, receiver_ty)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Looks up `name` among the exports mirrored by a namespace symbol.
    fn lookup_namespace_export(&mut self, symbol: SymbolId, name: &str) -> Option<MemberLookup> {
        let member = self
            .analysis
            .symbols
            .lookup_member_in_namespace(symbol, name)?;
        let ty = self.symbol_value_type(member);
        if ty == TypeId::UNKNOWN {
            return None;
        }
        Some(MemberLookup {
            owner: symbol,
            sig: MemberSig {
                ty,
                is_readonly: true,
                is_optional: false,
                is_static: true,
                access: tsp_syntax::ast::AccessModifier::Public,
                is_abstract: false,
                has_default: false,
            },
            ty,
        })
    }

    fn nominal_args(&self, ty: TypeId) -> Vec<TypeId> {
        match self.arena().get(ty) {
            Type::Nominal { args, .. } => args.clone(),
            _ => Vec::new(),
        }
    }

    fn lookup_interface_member(
        &mut self,
        symbol: SymbolId,
        args: Vec<TypeId>,
        name: &str,
        receiver: TypeId,
    ) -> Option<MemberLookup> {
        for (interface_symbol, interface_args) in self.interface_closure_with_args(symbol, args) {
            let info = self.world.registry.interface(interface_symbol)?.clone();
            if let Some(sig) = info.members.get(name) {
                if !sig.is_static {
                    let ty = self.specialize_member_type(
                        sig.ty,
                        interface_symbol,
                        &interface_args,
                        receiver,
                    );
                    return Some(MemberLookup {
                        owner: interface_symbol,
                        sig: sig.clone(),
                        ty,
                    });
                }
            }
        }
        None
    }

    fn specialize_member_type(
        &mut self,
        ty: TypeId,
        owner: SymbolId,
        args: &[TypeId],
        receiver: TypeId,
    ) -> TypeId {
        let subst = self.nominal_subst(owner, args);
        let substituted = self.substitute_type(ty, &subst);
        self.replace_this(substituted, receiver)
    }
}

/// Orders modules so dependencies are checked before their importers.
///
/// Imported values record binding types while their defining module is
/// checked, so importers must come later to observe those types (for example
/// when typing a member access on a module namespace). Cycles fall back to a
/// deterministic first-visit order.
fn module_check_order(graph: &ModuleGraph) -> Vec<ModuleId> {
    fn visit(graph: &ModuleGraph, module: ModuleId, state: &mut [u8], order: &mut Vec<ModuleId>) {
        let index = module.0 as usize;
        if state[index] != 0 {
            return;
        }
        state[index] = 1;
        for &dependency in graph.dependencies(module) {
            if state[dependency.0 as usize] == 0 {
                visit(graph, dependency, state, order);
            }
        }
        state[index] = 2;
        order.push(module);
    }

    let mut state = vec![0u8; graph.len()];
    let mut order = Vec::with_capacity(graph.len());
    visit(graph, graph.entry, &mut state, &mut order);
    for module in graph.iter() {
        visit(graph, module.id, &mut state, &mut order);
    }
    order
}

/// Builds an index from `(module, statement node)` to its declaration.
fn build_decl_index(
    analysis: &NameAnalysis,
) -> HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'_>> {
    let mut out = HashMap::new();
    for module in analysis.modules.iter() {
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                index_statement(statement, module.id, &mut out);
            }
        }
    }
    out
}

fn index_statement<'a>(
    statement: &'a Statement,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    match &statement.kind {
        StmtKind::Block(block) => index_block(block, module, out),
        StmtKind::If(if_stmt) => {
            index_statement(&if_stmt.then_branch, module, out);
            if let Some(branch) = &if_stmt.else_branch {
                index_statement(branch, module, out);
            }
        }
        StmtKind::While(while_stmt) => index_statement(&while_stmt.body, module, out),
        StmtKind::DoWhile(do_while) => index_statement(&do_while.body, module, out),
        StmtKind::For(for_stmt) => index_statement(&for_stmt.body, module, out),
        StmtKind::ForIn(for_in) => index_statement(&for_in.body, module, out),
        StmtKind::ForOf(for_of) => index_statement(&for_of.body, module, out),
        StmtKind::Try(try_stmt) => {
            index_block(&try_stmt.body, module, out);
            for catch in &try_stmt.catches {
                index_block(&catch.body, module, out);
            }
            if let Some(finally) = &try_stmt.finally {
                index_block(finally, module, out);
            }
        }
        StmtKind::Decl(declaration) => index_declaration(declaration, statement.id, module, out),
        _ => {}
    }
}

fn index_block<'a>(
    block: &'a BlockStmt,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    for statement in &block.statements {
        index_statement(statement, module, out);
    }
}

fn index_declaration<'a>(
    declaration: &'a Declaration,
    node: tsp_syntax::ast::NodeId,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, tsp_syntax::ast::NodeId), DeclRef<'a>>,
) {
    match declaration {
        Declaration::Function(function) => {
            out.insert((module, node), DeclRef::Function(function));
            if let Some(body) = &function.body {
                index_block(body, module, out);
            }
        }
        Declaration::Class(class) => {
            out.insert((module, node), DeclRef::Class(class));
        }
        Declaration::Interface(interface) => {
            out.insert((module, node), DeclRef::Interface(interface));
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    index_statement(statement, module, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                index_statement(statement, module, out);
            }
        }
        Declaration::Enum(_)
        | Declaration::TypeBlock(_)
        | Declaration::Annotation(_)
        | Declaration::Macro(_) => {}
    }
}

fn resolve_protocols(analysis: &NameAnalysis) -> Protocols {
    let mut protocols = Protocols::default();
    let operator_names = [
        "Addition",
        "Subtraction",
        "Multiplication",
        "Division",
        "Remainder",
        "Exponentiation",
        "BitwiseAnd",
        "BitwiseOr",
        "BitwiseXor",
        "LeftShift",
        "RightShift",
        "UnsignedRightShift",
        "Positive",
        "Negation",
        "LogicalNot",
        "BitwiseNot",
        "Equatable",
        "Comparable",
        "IndexReadable",
        "IndexWritable",
        "Ordering",
    ];
    if let Some(module) = module_by_specifier(analysis, "std/operator") {
        for name in operator_names {
            if let Some(symbol) = exported_symbol(analysis, module, name) {
                protocols.interfaces.insert(name, symbol);
            }
        }
    }
    if let Some(module) = module_by_specifier(analysis, "std/collections") {
        protocols.iterable = exported_symbol(analysis, module, "Iterable");
        protocols.generator = exported_symbol(analysis, module, "Generator");
        protocols.iterator_result = exported_symbol(analysis, module, "IteratorResult");
    }
    if let Some(module) = module_by_specifier(analysis, "std/ast") {
        protocols.quote_expression = exported_symbol(analysis, module, "QuoteExpression");
    }
    protocols
}

fn module_by_specifier(analysis: &NameAnalysis, specifier: &str) -> Option<ModuleId> {
    analysis
        .modules
        .iter()
        .find(|module| module.specifier == specifier)
        .map(|module| module.id)
}

fn exported_symbol(analysis: &NameAnalysis, module: ModuleId, name: &str) -> Option<SymbolId> {
    let target = analysis.symbols.module_exports(module)?.named.get(name)?;
    target.ty.or(target.value)
}
