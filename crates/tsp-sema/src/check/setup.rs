//! Checker entry points, per-module state and standard protocol resolution.

use super::decl_index::build_decl_index;
use super::{TypeCheckOutput, TypeCheckResult, TypeChecker};
use crate::module_graph::{DiskFs, LinkMode, MemoryFs, ModuleGraph, ModuleId, ModuleSource};
use crate::symbol::{SymbolId, SymbolKind};
use crate::target::CompilationTarget;
use crate::ty::lower::TypeEnv;
use crate::ty::{build_type_world, TypeId, TypeWorld};
use crate::NameAnalysis;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tsp_syntax::ast::{ExprKind, ModuleItem};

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
    check_project_with_options(entry, fs, target, LinkMode::FullImplementation)
}

/// Loads `entry` and every referenced module through `fs`, then type-checks
/// for an explicit compilation target and declaration/implementation link
/// mode.
pub fn check_project_with_options(
    entry: &str,
    fs: &dyn ModuleSource,
    target: CompilationTarget,
    link_mode: LinkMode,
) -> TypeCheckOutput {
    let analysis = crate::analyze_project_with_options(entry, fs, target, link_mode);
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
    let mut checked = super::param_effects::infer(&analysis, &mut world)
        .unwrap_or_else(|| TypeChecker::new(&analysis, &mut world).check_modules());
    checked
        .diagnostics
        .extend(super::param_effects::check_non_escaping(&analysis, &world, &checked).into_vec());
    crate::impl_links::check_implementation_links(&analysis, &mut world, &mut checked);
    TypeCheckOutput {
        analysis,
        world,
        checked,
    }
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
    pub(crate) use_macro_context: Option<SymbolId>,
}

impl Protocols {
    pub(crate) fn get(&self, name: &str) -> Option<SymbolId> {
        self.interfaces.get(name).copied()
    }
}

impl<'a> TypeChecker<'a> {
    pub(crate) fn new(analysis: &'a NameAnalysis, world: &'a mut TypeWorld) -> Self {
        let decls = build_decl_index(analysis);
        let mut type_param_decls = HashMap::new();
        for decl in decls.values() {
            let mut add = |params: &[tsp_syntax::ast::TypeParameter]| {
                for param in params {
                    if let Some(symbol) = world.span_symbols.get(&param.name.span).copied() {
                        type_param_decls.insert(symbol, param.clone());
                    }
                }
            };
            match decl {
                super::DeclRef::Function(function) => add(&function.type_params),
                super::DeclRef::Macro(macro_declaration) => add(&macro_declaration.type_params),
                super::DeclRef::Class(class) => {
                    add(&class.type_params);
                    for member in &class.members {
                        match member {
                            tsp_syntax::ast::ClassMember::Method { type_params, .. }
                            | tsp_syntax::ast::ClassMember::Constructor { type_params, .. } => {
                                add(type_params)
                            }
                            _ => {}
                        }
                    }
                }
                super::DeclRef::Interface(interface) => {
                    add(&interface.type_params);
                    for member in &interface.members {
                        match member {
                            tsp_syntax::ast::InterfaceMember::Method { type_params, .. }
                            | tsp_syntax::ast::InterfaceMember::CallSignature {
                                type_params, ..
                            }
                            | tsp_syntax::ast::InterfaceMember::ConstructSignature {
                                type_params,
                                ..
                            } => add(type_params),
                            _ => {}
                        }
                    }
                }
                super::DeclRef::Effect(effect) => {
                    add(&effect.type_params);
                    for operation in &effect.operations {
                        add(&operation.type_params);
                    }
                }
            }
        }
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
            type_param_decls,
            span_symbols,
            protocols,
            module: entry,
            module_scope,
            type_envs: vec![TypeEnv::new(module_scope)],
            locals: Vec::new(),
            returns: Vec::new(),
            classes: Vec::new(),
            in_trailing_closure: false,
            macro_body_depth: 0,
            match_yields: Vec::new(),
            generator_return_types: HashMap::new(),
            in_progress_bodies: HashSet::new(),
            checked_bodies: HashSet::new(),
            narrowed_types: HashMap::new(),
            narrowing_mutations: HashSet::new(),
            try_await_stack: Vec::new(),
            current_row_vars: Vec::new(),
        }
    }

    /// Checks declaration contracts and both runtime and macro bodies.
    pub(crate) fn check_modules(mut self) -> TypeCheckResult {
        for module in module_check_order(&self.analysis.modules) {
            self.check_module(module);
        }
        // Macro bodies may refer to inferred bindings declared later. Check them
        // after all ordinary bodies, in the same arena and diagnostic channel.
        self.check_macro_bodies();
        self.lower_bodyless_function_bindings();
        let safety =
            super::effect_safety::check_effect_safety(self.analysis, self.world, &self.result);
        self.result.diagnostics.extend(safety);
        self.result
    }

    /// Lowers and records value types for function declarations that have no
    /// body (for example every function in a `.d.tsp` file). The regular
    /// statement checker skips them, but the effects pass needs their declared
    /// capability contract (`@Inject(...)`) even when no consumer reads them.
    fn lower_bodyless_function_bindings(&mut self) {
        let symbols: Vec<SymbolId> = self
            .analysis
            .symbols
            .iter_symbols()
            .filter(|symbol| {
                symbol.kind == SymbolKind::Function
                    && !self.result.binding_types.contains_key(&symbol.id)
                    && !self.world.value_types.contains_key(&symbol.id)
            })
            .map(|symbol| symbol.id)
            .collect();
        for symbol in symbols {
            let ty = self.function_value_type(symbol);
            if ty != TypeId::UNKNOWN {
                self.record_binding(Some(symbol), ty);
            }
        }
    }

    fn check_module(&mut self, module: ModuleId) {
        let analysis = self.analysis;
        let loaded = analysis.modules.module(module);
        self.enter_module(module);
        self.check_module_contracts(module);
        if loaded.is_declaration_file {
            self.check_declaration_bindings(module);
            return;
        }
        for item in &loaded.ast.items {
            match item {
                ModuleItem::Import(import) => {
                    self.check_forward_placement(&import.annotations);
                    self.check_macro_annotations("ImportDeclaration", &import.annotations);
                }
                ModuleItem::Export(export) => {
                    self.check_forward_placement(&export.annotations);
                    self.check_macro_annotations("ExportDeclaration", &export.annotations);
                }
                ModuleItem::ExportDefault(default) => {
                    self.check_forward_placement(&default.annotations);
                    self.check_macro_annotations("ExportDefaultDeclaration", &default.annotations);
                    let ty = self.synth_expr(&default.expr);
                    self.record_binding(self.symbol_at(default.span), ty);
                }
                ModuleItem::Statement(statement) => self.check_statement(statement),
            }
        }
    }

    /// Declaration files are not executed, so the regular statement checker
    /// does not visit their declarations. Ordinary variable types are lowered
    /// lazily when a consumer reads the binding (see
    /// [`Self::symbol_value_type`]); this pass only resolves `export default
    /// name` aliases, whose synthetic default symbol must mirror the local
    /// declaration's value type.
    fn check_declaration_bindings(&mut self, module: ModuleId) {
        let ast = self.analysis.modules.module(module).ast.clone();
        for item in &ast.items {
            let ModuleItem::ExportDefault(default) = item else {
                continue;
            };
            let Some(symbol) = self.symbol_at(default.span) else {
                continue;
            };
            let mut expression = &default.expr;
            while let ExprKind::Paren(inner) = &expression.kind {
                expression = inner;
            }
            let ExprKind::Ident(ident) = &expression.kind else {
                continue;
            };
            let local = self
                .analysis
                .span_refs
                .get(&ident.span)
                .copied()
                .or_else(|| {
                    let scope = self.analysis.module_scopes[&module];
                    self.analysis
                        .symbols
                        .lookup_value_in_scope(scope, &ident.name)
                });
            let Some(local) = local else {
                continue;
            };
            let mut ty = self.symbol_value_type(local);
            if ty == TypeId::UNKNOWN {
                ty = self
                    .world
                    .lower_symbol_value_type(self.analysis, local)
                    .unwrap_or(TypeId::UNKNOWN);
            }
            if ty != TypeId::UNKNOWN {
                self.record_binding(Some(symbol), ty);
            }
        }
    }

    fn enter_module(&mut self, module: ModuleId) {
        self.module = module;
        self.module_scope = self.analysis.module_scopes[&module];
        self.type_envs = vec![TypeEnv::new(self.module_scope)];
        self.locals.clear();
        self.returns.clear();
        self.classes.clear();
        self.in_trailing_closure = false;
        self.match_yields.clear();
        self.narrowing_mutations.clear();
        self.in_progress_bodies.clear();
        self.checked_bodies.clear();
    }

    fn check_macro_bodies(&mut self) {
        for module in self.analysis.modules.iter() {
            if module.is_declaration_file {
                continue;
            }
            self.enter_module(module.id);
            self.narrowed_types.clear();
            for item in &module.ast.items {
                if let ModuleItem::Statement(statement) = item {
                    self.check_macro_statement(statement);
                }
            }
        }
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
        protocols.use_macro_context = exported_symbol(analysis, module, "useMacroContext");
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

#[cfg(test)]
mod regression_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn depth_24_nested_calls_check_in_under_50_ms() {
        for signature in [
            "function id(x: Int): Int { return x; }",
            "function id<T>(x: T): T { return x; }",
            "function id(x: Int): Int { return x; } function id(x: String): String { return x; }",
        ] {
            let path = "/nested.tsp";
            let source = format!(
                "{signature}\nconst result: Int = {}1{};",
                "id(".repeat(24),
                ")".repeat(24)
            );
            let fs = MemoryFs::new().with(path, source);
            let analysis = crate::analyze_project_with_target(path, &fs, CompilationTarget::host());
            assert!(!analysis.diagnostics.has_errors());
            let mut world = build_type_world(&analysis);
            let mut checker = TypeChecker::new(&analysis, &mut world);
            // Time the entry checker, not parsing/indexing the embedded stdlib.
            let start = Instant::now();
            checker.check_module(analysis.modules.entry);
            let elapsed = start.elapsed();
            assert!(
                !checker.result.diagnostics.has_errors(),
                "{:?}",
                checker.result.diagnostics
            );
            assert!(
                elapsed < Duration::from_millis(50),
                "{signature}: {elapsed:?}"
            );
        }
    }
}
