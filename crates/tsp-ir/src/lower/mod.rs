//! The compiler's single desugaring pass: [`SemanticModel`] -> [`CoreProgram`].
//!
//! Input: a fully analyzed [`SemanticModel`].
//! Output: a [`CoreProgram`] containing only the ten core statements and the
//! typed expression forms declared in `crate::ir`.
//!
//! Responsibilities are split by topic:
//! - this file owns lowering state and drives the pass;
//! - `declarations`, `classes`, and `members` collect declarations and allocate
//!   stable integer handles;
//! - `function_bodies`, `class_bodies`, and `metadata` lower bodies and module
//!   metadata;
//! - `stmt`, `expr`, and `pattern` lower surface syntax into core forms;
//! - `helpers` and `support` hold shared type and parameter utilities.

mod capabilities;
mod class_bodies;
mod classes;
mod declarations;
mod expr;
mod function_bodies;
mod helpers;
mod hof;
mod links;
mod members;
mod metadata;
mod mut_visit;
mod pattern;
mod prelude;
mod stmt;
pub(crate) mod support;

use self::prelude::*;

/// Lexical loop frame used to resolve `break` and `continue`.
#[derive(Clone, Debug)]
pub(crate) struct LoopFrame {
    pub(crate) id: LoopId,
    pub(crate) label: Option<String>,
}

/// How the final expression statement of a lowered block delivers its value.
///
/// Ordinary statement blocks discard trailing values, arrow and trailing
/// closure bodies implicitly return them, and `match` arms deliver them into
/// the match result slot.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum TailMode {
    /// Discard the trailing value (ordinary statement position).
    Discard,
    /// Turn a trailing expression into `Return(Some(expr))`.
    Return,
    /// Store the trailing value into the given result local.
    Assign(LocalId),
}

/// Snapshot of outer locals available to a nested closure.
#[derive(Clone, Debug, Default)]
pub(crate) struct OuterContext {
    pub(crate) locals: HashMap<SymbolId, LocalId>,
    pub(crate) name_scopes: Vec<HashMap<String, SymbolId>>,
    pub(crate) class: Option<ClassId>,
}

/// Per-function or per-expression local lowering state.
pub(crate) struct FnCtx {
    pub(crate) module: ModuleId,
    pub(crate) class: Option<ClassId>,
    pub(crate) func: Option<FuncId>,
    pub(crate) is_static: bool,
    pub(crate) uses_receiver: bool,
    pub(crate) calls_super: bool,
    pub(crate) locals: HashMap<SymbolId, LocalId>,
    /// Local slots holding values received through the independent capability
    /// channel. This map is always keyed by exact capability type + tag.
    pub(crate) capability_locals: HashMap<CoreCapability, LocalId>,
    pub(crate) next_local: u32,
    pub(crate) name_scopes: Vec<HashMap<String, SymbolId>>,
    pub(crate) loops: Vec<LoopFrame>,
    pub(crate) loop_nodes: HashMap<NodeId, LoopId>,
    pub(crate) captures: Vec<CoreCapture>,
    pub(crate) capture_outer: Vec<LocalId>,
    pub(crate) outer: Option<OuterContext>,
    pub(crate) in_trailing_closure: bool,
    /// Result slot of the innermost `match` arm being lowered; a `yield`
    /// inside that arm delivers into this slot instead of suspending a
    /// generator.
    pub(crate) match_result: Option<LocalId>,
    /// Nesting depth of synthetic try-body functions. An explicit `return`
    /// while non-zero must return from the real enclosing function, so it is
    /// represented as a non-local control completion instead of returning from
    /// the synthetic stepper.
    pub(crate) effect_body_depth: usize,
    /// `resume` bindings currently in scope. The boolean records whether the
    /// enclosing try driver is asynchronous.
    pub(crate) effect_resumes: HashMap<SymbolId, bool>,
}

impl FnCtx {
    pub(crate) fn new(module: ModuleId, class: Option<ClassId>) -> Self {
        Self {
            module,
            class,
            func: None,
            is_static: false,
            uses_receiver: false,
            calls_super: false,
            locals: HashMap::new(),
            capability_locals: HashMap::new(),
            next_local: 0,
            name_scopes: vec![HashMap::new()],
            loops: Vec::new(),
            loop_nodes: HashMap::new(),
            captures: Vec::new(),
            capture_outer: Vec::new(),
            outer: None,
            in_trailing_closure: false,
            match_result: None,
            effect_body_depth: 0,
            effect_resumes: HashMap::new(),
        }
    }

    pub(crate) fn new_local(&mut self) -> LocalId {
        let id = LocalId(self.next_local);
        self.next_local += 1;
        id
    }

    pub(crate) fn alloc_symbol_local(&mut self, symbol: SymbolId) -> LocalId {
        if let Some(local) = self.locals.get(&symbol) {
            return *local;
        }
        let local = self.new_local();
        self.locals.insert(symbol, local);
        local
    }

    pub(crate) fn bind_name(&mut self, name: impl Into<String>, symbol: SymbolId) {
        if let Some(scope) = self.name_scopes.last_mut() {
            scope.insert(name.into(), symbol);
        }
    }

    pub(crate) fn push_scope(&mut self) {
        self.name_scopes.push(HashMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        if self.name_scopes.len() > 1 {
            self.name_scopes.pop();
        }
    }

    pub(crate) fn lookup_name(&self, name: &str) -> Option<SymbolId> {
        for scope in self.name_scopes.iter().rev() {
            if let Some(symbol) = scope.get(name) {
                return Some(*symbol);
            }
        }
        if let Some(outer) = &self.outer {
            for scope in outer.name_scopes.iter().rev() {
                if let Some(symbol) = scope.get(name) {
                    return Some(*symbol);
                }
            }
        }
        None
    }

    /// Returns the local slot already bound to `symbol`, if any.
    pub(crate) fn local_for_symbol(&self, symbol: SymbolId) -> Option<LocalId> {
        self.locals.get(&symbol).copied()
    }

    /// Looks up a symbol in the enclosing function's captured outer scope.
    pub(crate) fn outer_local_for_symbol(&self, symbol: SymbolId) -> Option<LocalId> {
        self.outer
            .as_ref()
            .and_then(|outer| outer.locals.get(&symbol).copied())
    }

    pub(crate) fn snapshot_outer(&self) -> OuterContext {
        let mut name_scopes = self.name_scopes.clone();
        if let Some(outer) = &self.outer {
            name_scopes.extend(outer.name_scopes.iter().cloned());
        }
        OuterContext {
            locals: self.locals.clone(),
            name_scopes,
            class: self
                .class
                .or_else(|| self.outer.as_ref().and_then(|outer| outer.class)),
        }
    }
}

/// Stateful lowering pass.
pub(crate) struct Lowerer<'a> {
    pub(crate) model: &'a SemanticModel,
    pub(crate) program: CoreProgram,
    pub(crate) module_index: HashMap<ModuleId, usize>,
    pub(crate) class_ids: HashMap<SymbolId, ClassId>,
    pub(crate) enum_ids: HashMap<SymbolId, EnumId>,
    pub(crate) enum_parents: HashMap<SymbolId, SymbolId>,
    pub(crate) enum_variant_ids: HashMap<SymbolId, (EnumId, usize)>,
    pub(crate) global_ids: HashMap<SymbolId, GlobalId>,
    namespace_values: HashMap<SymbolId, GlobalId>,
    overload_values: HashMap<SymbolId, FuncId>,
    pub(crate) global_by_name: HashMap<String, GlobalId>,
    pub(crate) func_overloads: HashMap<(SymbolId, usize), FuncId>,
    pub(crate) node_funcs: HashMap<(ModuleId, NodeId), FuncId>,
    pub(crate) ctor_funcs: HashMap<(SymbolId, usize), FuncId>,
    pub(crate) method_funcs: HashMap<MethodKey, FuncId>,
    pub(crate) default_methods: HashMap<(SymbolId, String, usize), FuncId>,
    pub(crate) interface_accessors: HashMap<SymbolId, Vec<(String, FuncId)>>,
    pub(crate) interface_extends: HashMap<SymbolId, Vec<SymbolId>>,
    for_expansion: bool,
    pub(crate) span_symbols: HashMap<Span, SymbolId>,
    pub(crate) node_overloads: HashMap<(ModuleId, NodeId), (SymbolId, usize)>,
    pub(crate) next_func: u32,
    pub(crate) next_class: u32,
    pub(crate) next_enum: u32,
    pub(crate) next_global: u32,
    pub(crate) next_loop: u32,
    pub(crate) next_lambda: u32,
    /// Declaration-file symbols resolved to their `.tsp` implementation.
    ///
    /// Layer 1 intentionally keeps the declaration symbol on every reference
    /// from a consumer. Runtime lowering must instead address the backing
    /// declaration so that declaration files do not become runtime modules.
    pub(crate) implementation_symbols: HashMap<SymbolId, SymbolId>,
    /// Exact overload mapping from declaration `(symbol, overload_index)` to
    /// the implementation `(symbol, overload_index)`.
    pub(crate) implementation_functions: HashMap<(SymbolId, usize), (SymbolId, usize)>,
    /// Class/interface method-slot mapping, including the owning symbol so
    /// overloaded dispatch names never retain a `.d.tsp` identity.
    pub(crate) implementation_methods: HashMap<MethodKey, MethodKey>,
    /// On-demand effectful specializations, keyed by origin function and the
    /// bitmask of parameters that receive an effectful callback.
    pub(crate) effect_specs: HashMap<(FuncId, u64), FuncId>,
    /// Reverse index for every specialization clone: `(origin, mask)`.
    pub(crate) effect_spec_info: HashMap<FuncId, (FuncId, u64)>,
}

/// Lowers a complete semantic snapshot into shared Core IR.
pub fn lower_program(model: &SemanticModel) -> CoreProgram {
    let mut lowerer = Lowerer::new(model);
    lowerer.run();
    lowerer.program
}

/// Lowers standalone expressions using the same expansion-only lowering state
/// as the macro evaluator.
///
/// This narrow bridge keeps [`Lowerer`] private to the IR crate while allowing
/// the macro crate to prepare annotation arguments without duplicating
/// lowering semantics.
#[doc(hidden)]
pub fn lower_standalone_exprs(
    model: &SemanticModel,
    expressions: &[(ModuleId, &Expr)],
) -> (CoreProgram, Vec<CoreExpr>) {
    let mut lowerer = Lowerer::for_expansion(model);
    let lowered = expressions
        .iter()
        .map(|(module, expr)| lowerer.lower_standalone_expr(*module, expr))
        .collect();
    (lowerer.into_program(), lowered)
}

impl<'a> Lowerer<'a> {
    pub(crate) fn new(model: &'a SemanticModel) -> Self {
        let graph = model.modules();
        let entry = graph.entry;
        Self {
            model,
            program: CoreProgram {
                entry,
                modules: Vec::new(),
                functions: Vec::new(),
                classes: Vec::new(),
                enums: Vec::new(),
                globals: Vec::new(),
                diagnostics: model.world().diagnostics.clone(),
            },
            module_index: HashMap::new(),
            class_ids: HashMap::new(),
            enum_ids: HashMap::new(),
            enum_parents: HashMap::new(),
            enum_variant_ids: HashMap::new(),
            global_ids: HashMap::new(),
            namespace_values: HashMap::new(),
            overload_values: HashMap::new(),
            global_by_name: HashMap::new(),
            func_overloads: HashMap::new(),
            node_funcs: HashMap::new(),
            ctor_funcs: HashMap::new(),
            method_funcs: HashMap::new(),
            default_methods: HashMap::new(),
            interface_accessors: HashMap::new(),
            interface_extends: HashMap::new(),
            for_expansion: false,
            span_symbols: HashMap::new(),
            node_overloads: HashMap::new(),
            next_func: 0,
            next_class: 0,
            next_enum: 0,
            next_global: 0,
            next_loop: 0,
            next_lambda: 0,
            implementation_symbols: HashMap::new(),
            implementation_functions: HashMap::new(),
            implementation_methods: HashMap::new(),
            effect_specs: HashMap::new(),
            effect_spec_info: HashMap::new(),
        }
    }

    /// Creates a lowering state prepared for compile-time macro expansion.
    ///
    /// Macro bodies only read declarations and lazily initialized globals, so
    /// module initialization statements are discarded to keep compile-time
    /// evaluation from running top-level program code.
    pub(crate) fn for_expansion(model: &'a SemanticModel) -> Self {
        let mut lowerer = Self::new(model);
        lowerer.for_expansion = true;
        lowerer.run();
        for module in &mut lowerer.program.modules {
            module.init_stmts.clear();
            module.globals.clear();
        }
        lowerer
    }

    /// Lowers one standalone expression in a module scope without attaching it
    /// to a function body. Used to evaluate macro annotation arguments through
    /// the unified evaluator.
    pub(crate) fn lower_standalone_expr(&mut self, module: ModuleId, expr: &Expr) -> CoreExpr {
        let mut ctx = FnCtx::new(module, None);
        self.lower_expr(&mut ctx, expr)
    }

    /// Consumes the lowering state and returns the finished Core program.
    pub(crate) fn into_program(self) -> CoreProgram {
        self.program
    }

    /// Looks up the canonical runtime dispatch name for an overloaded method
    /// declaration key. Non-overloaded declarations intentionally return `None`.
    pub(crate) fn dispatch_slot_for(&self, key: &MethodKey) -> Option<String> {
        let mapped = self.implementation_method_key(key);
        (self.model.is_overloaded_slot(key) || self.model.is_overloaded_slot(&mapped)).then(|| {
            let kind = if mapped.is_static { 's' } else { 'i' };
            // ':' cannot occur in a source method name.
            format!(
                "{}:{kind}:{}:{}",
                mapped.name, mapped.owner.0, mapped.overload_index
            )
        })
    }

    /// Propagates the on-demand effectful bit over the lowered call graph and
    /// specializes user-defined higher-order functions on demand.
    ///
    /// Pure functions whose bodies neither perform operations nor call an
    /// effectful callee stay untouched (`effectful == false`) and pay zero
    /// state-machine overhead. When a user-defined function is called with an
    /// effectful callback, a `func$effect` clone is generated whose calls
    /// through that callback parameter use the effect stepper protocol; only
    /// that clone (and its callers) become effectful.
    fn color_effectful(&mut self) {
        loop {
            let mut changed = self.color_effectful_step();
            changed |= self.specialize_effectful_callbacks();
            if !changed {
                break;
            }
        }
        // The first colouring pass may have marked functions containing an
        // eager array HOF with an effectful callback effectful. Rewrite those
        // calls into inline suspendable loops, then colour again so the new
        // `CallEffect` nodes propagate through the call graph.
        self.inline_effectful_hofs();
        loop {
            let mut changed = self.color_effectful_step();
            changed |= self.specialize_effectful_callbacks();
            if !changed {
                break;
            }
        }
    }

    /// One colouring pass: marks every function that directly performs an
    /// operation, calls an effectful callee, or runs an eager array HOF with an
    /// effectful callback as effectful.
    fn color_effectful_step(&mut self) -> bool {
        let effectful_names: HashSet<String> = self
            .program
            .functions
            .iter()
            .filter(|function| function.effectful)
            .map(|function| function.name.clone())
            .collect();
        let mut changed = false;
        for index in 0..self.program.functions.len() {
            if self.program.functions[index].is_macro || self.program.functions[index].effectful {
                continue;
            }
            let function_id = self.program.functions[index].id;
            let effectful_locals = self.effectful_param_locals(function_id);
            let exprs = crate::ir::reachable_exprs(&self.program.functions[index].body);
            let mut calls_effectful = false;
            for expr in &exprs {
                match &expr.kind {
                    crate::ir::CoreExprKind::PerformEffect { .. }
                    | crate::ir::CoreExprKind::CallEffect { .. } => {
                        calls_effectful = true;
                        break;
                    }
                    crate::ir::CoreExprKind::CallMethod { method, args, .. }
                    | crate::ir::CoreExprKind::CallMethodCap { method, args, .. } => {
                        if crate::lower::hof::is_eager_hof(method)
                            && args.first().is_some_and(|arg| {
                                self.effectful_callback_arg(arg, &effectful_locals)
                            })
                        {
                            calls_effectful = true;
                            break;
                        }
                        // Method values are dispatched dynamically in Core IR,
                        // so the call edge is recovered by method name. A
                        // conservative match is safe: it can only give an
                        // additional caller the lightweight stepper protocol,
                        // never change pure method implementations themselves.
                        if effectful_names.contains(method) {
                            calls_effectful = true;
                            break;
                        }
                    }
                    crate::ir::CoreExprKind::Call { callee, .. }
                    | crate::ir::CoreExprKind::CallCap { callee, .. } => {
                        if let crate::ir::CoreExprKind::FuncRef(target) = &callee.kind {
                            if self
                                .program
                                .function(*target)
                                .is_some_and(|function| function.effectful)
                            {
                                calls_effectful = true;
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if calls_effectful {
                self.program.functions[index].effectful = true;
                changed = true;
            }
        }
        changed
    }

    /// Patches call sites that pass an effectful callback into a user-defined
    /// function so they target an on-demand effectful specialization instead
    /// of the original pure function.
    fn specialize_effectful_callbacks(&mut self) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < self.program.functions.len() {
            if !self.program.functions[index].is_macro {
                let function_id = self.program.functions[index].id;
                let effectful_locals = self.effectful_param_locals(function_id);
                let mut body = std::mem::take(&mut self.program.functions[index].body);
                changed |= self.specialize_call_sites(&mut body, &effectful_locals);
                self.program.functions[index].body = body;
            }
            index += 1;
        }
        changed
    }

    fn specialize_call_sites(
        &mut self,
        stmts: &mut [CoreStmt],
        effectful_locals: &HashSet<LocalId>,
    ) -> bool {
        let mut changed = false;
        let mut callback = |expr: &mut CoreExpr| {
            changed |= self.specialize_call_expr(expr, effectful_locals);
        };
        crate::lower::mut_visit::walk_stmts_mut(stmts, &mut callback);
        changed
    }

    fn specialize_call_expr(
        &mut self,
        expr: &mut CoreExpr,
        effectful_locals: &HashSet<LocalId>,
    ) -> bool {
        let (target, mask) = match &expr.kind {
            CoreExprKind::Call { callee, args } | CoreExprKind::CallCap { callee, args, .. } => {
                let CoreExprKind::FuncRef(target) = &callee.kind else {
                    return false;
                };
                let mut mask = 0u64;
                for (position, arg) in args.iter().enumerate() {
                    if position < 64 && self.effectful_callback_arg(arg, effectful_locals) {
                        mask |= 1u64 << position;
                    }
                }
                if mask == 0 {
                    return false;
                }
                (*target, mask)
            }
            _ => return false,
        };
        let (origin, base_mask) = match self.effect_spec_info.get(&target) {
            Some((origin, existing)) => (*origin, *existing),
            None => (target, 0),
        };
        let full_mask = base_mask | mask;
        if self.effect_spec_info.get(&target).map(|(_, m)| *m) == Some(full_mask) {
            return false;
        }
        let spec = self.ensure_effect_specialization(origin, full_mask);
        if spec == target {
            return false;
        }
        match &mut expr.kind {
            CoreExprKind::Call { callee, .. } | CoreExprKind::CallCap { callee, .. } => {
                **callee = CoreExpr {
                    kind: CoreExprKind::FuncRef(spec),
                    ty: callee.ty,
                    span: callee.span,
                };
            }
            _ => unreachable!("matched a call expression above"),
        }
        true
    }

    /// Returns (creating and caching on first use) the effectful clone of
    /// `origin` whose parameter positions set in `mask` are called through the
    /// effect stepper protocol.
    fn ensure_effect_specialization(&mut self, origin: FuncId, mask: u64) -> FuncId {
        if let Some(&existing) = self.effect_specs.get(&(origin, mask)) {
            return existing;
        }
        let Some(source) = self.program.function(origin).cloned() else {
            return origin;
        };
        if source.is_generator {
            // Generator callbacks are driven through the ordinary generator
            // protocol; only plain functions clone into steppers.
            return origin;
        }
        let id = FuncId(self.program.functions.len() as u32);
        let mut clone = source.clone();
        clone.id = id;
        clone.effectful = true;
        clone.name = format!("{}${mask:016x}$effect", source.name);
        clone.mangled_name = format!("{}_effect{mask:016x}", source.mangled_name);
        let param_locals: HashSet<LocalId> = source
            .params
            .iter()
            .enumerate()
            .filter(|(position, _)| *position < 64 && mask & (1u64 << position) != 0)
            .map(|(_, param)| param.local)
            .collect();
        let mut body = std::mem::take(&mut clone.body);
        let mut rewrite = |expr: &mut CoreExpr| {
            let is_param_call = matches!(
                &expr.kind,
                CoreExprKind::Call { callee, .. } if matches!(&callee.kind, CoreExprKind::Local(local) if param_locals.contains(local))
            );
            if is_param_call {
                let old =
                    std::mem::replace(&mut expr.kind, CoreExprKind::Const(CoreConst::Undefined));
                if let CoreExprKind::Call { callee, args } = old {
                    expr.kind = CoreExprKind::CallEffect {
                        callee,
                        args,
                        capabilities: Vec::new(),
                    };
                }
            }
        };
        crate::lower::mut_visit::walk_stmts_mut(&mut body, &mut rewrite);
        clone.body = body;
        self.program.functions.push(clone);
        self.effect_specs.insert((origin, mask), id);
        self.effect_spec_info.insert(id, (origin, mask));
        id
    }

    /// The parameter locals of `function` that receive an effectful callback
    /// because it is an on-demand specialization.
    pub(crate) fn effectful_param_locals(&self, function: FuncId) -> HashSet<LocalId> {
        let Some((_, mask)) = self.effect_spec_info.get(&function) else {
            return HashSet::new();
        };
        if *mask == 0 {
            return HashSet::new();
        }
        let Some(source) = self.program.function(function) else {
            return HashSet::new();
        };
        source
            .params
            .iter()
            .enumerate()
            .filter(|(position, _)| *position < 64 && mask & (1u64 << position) != 0)
            .map(|(_, param)| param.local)
            .collect()
    }

    pub(crate) fn run(&mut self) {
        self.index_symbols();
        self.index_implementation_links();
        self.create_modules();
        self.collect_enums();
        self.collect_classes();
        self.collect_interfaces();
        self.collect_functions();
        self.collect_globals();
        self.link_classes();

        let model = self.model;
        let modules: Vec<&LoadedModule> = model
            .modules()
            .iter()
            .filter(|module| !module.is_declaration_file)
            .collect();
        for &module in &modules {
            self.lower_function_bodies(module);
            self.lower_class_bodies(module);
            self.lower_module_globals_and_init(module);
        }
        self.link_virtual_methods();
        self.color_effectful();
        self.fill_module_metadata(&modules);
    }
}
