//! Backend-independent ordering and fact analysis for [`CoreProgram`].
//!
//! Lowering deliberately keeps a few source-order-sensitive collections
//! separate: class fields and static blocks are stored in different vectors,
//! while module globals, class initializers, and executable top-level
//! statements all share one initialization sequence.  This module recovers
//! those sequences once and computes the local/closure facts consumed by every
//! runtime backend.

use std::collections::{HashMap, HashSet};

use super::{
    ClassId, CoreClass, CoreExpr, CoreExprKind, CoreFunction, CoreProgram, CoreStmt, CoreTarget,
    EffectCatchClause, FuncId, GlobalId, LocalId,
};

/// One static field or static block in recovered source order.
#[derive(Clone, Debug)]
pub enum StaticInitItem {
    /// A static field initializer. `index` is the index among static fields,
    /// matching the C runtime's static storage layout.
    Field {
        /// Index among the owning class's static fields.
        index: u32,
        /// Source-level field name.
        name: String,
        /// Default expression to evaluate.
        default: CoreExpr,
        /// Source byte offset used for ordering.
        start: u32,
    },
    /// A non-empty static initialization block.
    Block {
        /// Statements in the original static block.
        stmts: Vec<CoreStmt>,
        /// Source byte offset used for ordering.
        start: u32,
    },
}

impl StaticInitItem {
    /// Returns the recovered source start used for ordering.
    pub fn start(&self) -> u32 {
        match self {
            Self::Field { start, .. } | Self::Block { start, .. } => *start,
        }
    }
}

/// One executable item in a module initializer.
#[derive(Clone, Debug)]
pub enum ModuleInitItem {
    /// A module-level global initializer.
    Global {
        /// Global to initialize.
        global: GlobalId,
        /// Source byte offset used for ordering.
        start: u32,
    },
    /// One recovered class static initializer.
    Class {
        /// Owning class.
        class_id: ClassId,
        /// Ordinal in the owning class's recovered static initializer list.
        ordinal: usize,
        /// Source byte offset used for ordering.
        start: u32,
    },
    /// An executable top-level statement.
    Stmt {
        /// Statement to emit.
        stmt: Box<CoreStmt>,
        /// Source byte offset used for ordering.
        start: u32,
    },
}

impl ModuleInitItem {
    /// Returns the recovered source start used for ordering.
    pub fn start(&self) -> u32 {
        match self {
            Self::Global { start, .. } | Self::Class { start, .. } | Self::Stmt { start, .. } => {
                *start
            }
        }
    }
}

/// Facts needed when emitting one function or executable IR body.
///
/// `locals` is the highest referenced local slot plus one. `boxed_locals`
/// includes mutable capture slots and outer locals captured mutably by inline
/// closures. `assigned_locals` follows inline closure bodies and resolves their
/// capture slots back to the enclosing body; this is the set used by the
/// JavaScript backend to choose `let` over `const`.
#[derive(Clone, Debug, Default)]
pub struct FunctionFacts {
    /// Number of local slots required by the body.
    pub locals: usize,
    /// Local slots that must use mutable boxes in the native backend.
    pub boxed_locals: HashSet<LocalId>,
    /// Local slots assigned by this body or an inline closure in it.
    pub assigned_locals: HashSet<LocalId>,
    /// Closure function IDs created directly in this body's reachable
    /// expressions. Closure bodies are analyzed as their own functions.
    pub closure_functions: HashSet<FuncId>,
    /// Whether an `Await` occurs outside an inline closure body.
    pub contains_await: bool,
    /// Whether an algebraic-effect `try ... catch` occurs outside an inline
    /// closure body and therefore needs an effect-capable execution frame.
    pub contains_effect_try: bool,
    /// Whether a `Yield` occurs outside an inline closure body.
    pub contains_yield: bool,
    /// Whether `this` occurs outside an inline closure body.
    pub contains_this: bool,
    /// Whether `super` occurs outside an inline closure body.
    pub contains_super: bool,
    /// Function declaration flag, when these facts describe a
    /// [`CoreFunction`].
    pub is_async: bool,
    /// Function declaration flag, when these facts describe a
    /// [`CoreFunction`].
    pub is_generator: bool,
    /// Whether a constructor explicitly invokes `super`.
    pub calls_super: bool,
}

/// Per-class backend plan.
#[derive(Clone, Debug, Default)]
pub struct ClassPlan {
    /// Whether the source contained at least one static block, including an
    /// empty block. JavaScript preserves this when deciding whether to emit an
    /// otherwise-empty module initializer.
    pub has_static_blocks: bool,
    /// Static fields and blocks in source order.
    pub static_initializers: Vec<StaticInitItem>,
    /// Facts aligned with [`Self::static_initializers`].
    pub static_initializer_facts: Vec<FunctionFacts>,
}

/// Per-module backend plan.
#[derive(Clone, Debug, Default)]
pub struct ModulePlan {
    /// Globals, class static initializers, and top-level statements in source
    /// order. Equal source starts retain insertion order.
    pub init_items: Vec<ModuleInitItem>,
    /// Facts for the complete module initializer body, including global and
    /// class initializer expressions.
    pub facts: FunctionFacts,
    /// Facts for only the module's top-level statement list.
    pub body_facts: FunctionFacts,
}

/// Complete backend-facing plan for one [`CoreProgram`].
#[derive(Clone, Debug)]
pub struct BackendPlan {
    /// Imported-module DFS order, with dependencies before importers.
    pub module_order: Vec<usize>,
    /// Base-before-derived class order.
    pub class_order: Vec<ClassId>,
    /// Plans aligned with `program.classes` by class handle.
    pub classes: Vec<ClassPlan>,
    /// Plans aligned with `program.modules` by module-vector index.
    pub modules: Vec<ModulePlan>,
    /// Function facts aligned with `program.functions` by function handle.
    pub functions: Vec<FunctionFacts>,
    /// Runtime closure functions discovered without entering closure bodies.
    pub closure_functions: HashSet<FuncId>,
}

impl BackendPlan {
    /// Builds all ordering and fact data from a lowered program.
    pub fn build(program: &CoreProgram) -> Self {
        let class_order = class_init_order(program);
        let module_order = module_init_order(program);

        let mut classes = Vec::with_capacity(program.classes.len());
        for class in &program.classes {
            let static_initializers = ordered_static_initializers(class);
            let static_facts = static_initializers
                .iter()
                .map(|item| facts_for_static_item(program, item))
                .collect::<Vec<_>>();
            classes.push(ClassPlan {
                has_static_blocks: !class.static_blocks.is_empty(),
                static_initializers,
                static_initializer_facts: static_facts,
            });
        }

        let functions = program
            .functions
            .iter()
            .map(|function| facts_for_function(program, function))
            .collect::<Vec<_>>();

        let mut closure_functions = HashSet::new();
        for (function, facts) in program.functions.iter().zip(&functions) {
            if !function.is_macro {
                closure_functions.extend(&facts.closure_functions);
            }
            if !function.is_macro && !function.captures.is_empty() {
                closure_functions.insert(function.id);
            }
        }
        for module in &program.modules {
            closure_functions
                .extend(facts_for_stmts(program, &module.init_stmts).closure_functions);
        }
        for global in &program.globals {
            if let Some(init) = &global.init {
                closure_functions.extend(facts_for_expr(program, init).closure_functions);
            }
        }
        for class in &program.classes {
            if let Some(class_plan) = classes.get(class.id.0 as usize) {
                for item in &class_plan.static_initializers {
                    match item {
                        StaticInitItem::Field { default, .. } => {
                            closure_functions
                                .extend(facts_for_expr(program, default).closure_functions);
                        }
                        StaticInitItem::Block { stmts, .. } => {
                            closure_functions
                                .extend(facts_for_stmts(program, stmts).closure_functions);
                        }
                    }
                }
            }
            // Instance-field defaults execute from the generated instance
            // initializer rather than a module initializer, but they still
            // contain inline closures that must be treated as closure
            // functions by both emitters.
            for field in &class.fields {
                if let Some(default) = &field.default {
                    closure_functions.extend(facts_for_expr(program, default).closure_functions);
                }
            }
        }

        let mut modules = Vec::with_capacity(program.modules.len());
        for module in &program.modules {
            let body_facts = facts_for_stmts(program, &module.init_stmts);
            let mut facts = body_facts.clone();
            let mut sequence = Vec::new();

            for global_id in &module.globals {
                let Some(global) = program.global(*global_id) else {
                    continue;
                };
                let Some(init) = &global.init else {
                    continue;
                };
                facts.merge(facts_for_expr(program, init));
                sequence.push(ModuleInitItem::Global {
                    global: global.id,
                    start: init.span.start,
                });
            }

            for class_id in &module.classes {
                let Some(class) = program.class(*class_id) else {
                    continue;
                };
                let Some(class_plan) = classes.get(class.id.0 as usize) else {
                    continue;
                };
                for (ordinal, item) in class_plan.static_initializers.iter().enumerate() {
                    facts.merge(
                        class_plan
                            .static_initializer_facts
                            .get(ordinal)
                            .cloned()
                            .unwrap_or_default(),
                    );
                    sequence.push(ModuleInitItem::Class {
                        class_id: class.id,
                        ordinal,
                        start: item.start(),
                    });
                }
            }

            for stmt in &module.init_stmts {
                sequence.push(ModuleInitItem::Stmt {
                    stmt: Box::new(stmt.clone()),
                    start: stmt_start(stmt).unwrap_or(u32::MAX),
                });
            }
            sequence.sort_by_key(ModuleInitItem::start);

            modules.push(ModulePlan {
                init_items: sequence,
                facts,
                body_facts,
            });
        }

        Self {
            module_order,
            class_order,
            classes,
            modules,
            functions,
            closure_functions,
        }
    }

    /// Returns facts for a function handle.
    pub fn function(&self, id: FuncId) -> Option<&FunctionFacts> {
        self.functions.get(id.0 as usize)
    }

    /// Returns the plan for a class handle.
    pub fn class(&self, id: ClassId) -> Option<&ClassPlan> {
        self.classes.get(id.0 as usize)
    }

    /// Returns the plan for a module-vector index.
    pub fn module(&self, index: usize) -> Option<&ModulePlan> {
        self.modules.get(index)
    }
}

impl FunctionFacts {
    fn merge(&mut self, other: Self) {
        self.locals = self.locals.max(other.locals);
        self.boxed_locals.extend(other.boxed_locals);
        self.assigned_locals.extend(other.assigned_locals);
        self.closure_functions.extend(other.closure_functions);
        self.contains_await |= other.contains_await;
        self.contains_effect_try |= other.contains_effect_try;
        self.contains_yield |= other.contains_yield;
        self.contains_this |= other.contains_this;
        self.contains_super |= other.contains_super;
        self.is_async |= other.is_async;
        self.is_generator |= other.is_generator;
        self.calls_super |= other.calls_super;
    }
}

fn ordered_static_initializers(class: &CoreClass) -> Vec<StaticInitItem> {
    let mut result = Vec::new();
    for (index, field) in class
        .fields
        .iter()
        .filter(|field| field.is_static)
        .enumerate()
    {
        if let Some(default) = &field.default {
            result.push(StaticInitItem::Field {
                index: index as u32,
                name: field.name.clone(),
                start: default.span.start,
                default: default.clone(),
            });
        }
    }
    for block in &class.static_blocks {
        if let Some(start) = block_start(block) {
            result.push(StaticInitItem::Block {
                start,
                stmts: block.clone(),
            });
        }
    }
    result.sort_by_key(StaticInitItem::start);
    result
}

fn class_init_order(program: &CoreProgram) -> Vec<ClassId> {
    fn visit(
        program: &CoreProgram,
        id: ClassId,
        visiting: &mut HashSet<ClassId>,
        visited: &mut HashSet<ClassId>,
        ordered: &mut Vec<ClassId>,
    ) {
        if visited.contains(&id) || !visiting.insert(id) {
            return;
        }
        if let Some(class) = program.class(id) {
            if let Some(base) = class.base {
                visit(program, base, visiting, visited, ordered);
            }
        }
        visiting.remove(&id);
        visited.insert(id);
        ordered.push(id);
    }

    let mut ordered = Vec::with_capacity(program.classes.len());
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for class in &program.classes {
        visit(program, class.id, &mut visiting, &mut visited, &mut ordered);
    }
    ordered
}

fn module_init_order(program: &CoreProgram) -> Vec<usize> {
    fn visit(program: &CoreProgram, index: usize, visited: &mut [bool], ordered: &mut Vec<usize>) {
        if visited[index] {
            return;
        }
        visited[index] = true;
        let module = &program.modules[index];
        if !module.is_stdlib {
            for import in &module.imports {
                if import.is_type_only {
                    continue;
                }
                let Some(dependency) = &import.module else {
                    continue;
                };
                if let Some(dependency_index) = program
                    .modules
                    .iter()
                    .position(|candidate| &candidate.id == dependency)
                {
                    visit(program, dependency_index, visited, ordered);
                }
            }
        }
        ordered.push(index);
    }

    let mut ordered = Vec::with_capacity(program.modules.len());
    let mut visited = vec![false; program.modules.len()];
    if let Some(entry) = program
        .modules
        .iter()
        .position(|module| module.id == program.entry)
    {
        visit(program, entry, &mut visited, &mut ordered);
    }
    ordered
}

fn block_start(block: &[CoreStmt]) -> Option<u32> {
    block.iter().filter_map(stmt_start).min()
}

fn stmt_start(stmt: &CoreStmt) -> Option<u32> {
    match stmt {
        CoreStmt::Let { init, .. } => init.as_ref().map(|expr| expr.span.start),
        CoreStmt::Assign { value, .. } | CoreStmt::Expr(value) => Some(value.span.start),
        CoreStmt::Block(stmts) => block_start(stmts),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => [
            Some(cond.span.start),
            block_start(then_branch),
            block_start(else_branch),
        ]
        .into_iter()
        .flatten()
        .min(),
        CoreStmt::Loop {
            cond, body, step, ..
        } => cond
            .as_ref()
            .map(|expr| expr.span.start)
            .into_iter()
            .chain(block_start(body))
            .chain(block_start(step))
            .min(),
        CoreStmt::Break(_) | CoreStmt::Continue(_) => None,
        CoreStmt::Try {
            body,
            catch_body,
            finally_body,
            effect,
            ..
        } => {
            let mut start = [
                block_start(body),
                block_start(catch_body),
                block_start(finally_body),
            ]
            .into_iter()
            .flatten()
            .min();
            if let Some(effect) = effect {
                let mut candidate = effect.body.span.start;
                for clause in &effect.clauses {
                    let block = match clause {
                        EffectCatchClause::Effect { body, .. }
                        | EffectCatchClause::Error { body, .. } => body,
                    };
                    if let Some(block_start) = block_start(block) {
                        candidate = candidate.min(block_start);
                    }
                }
                start = Some(start.map_or(candidate, |value| value.min(candidate)));
            }
            start
        }
        CoreStmt::Return(value) => value.as_ref().map(|expr| expr.span.start),
        CoreStmt::Throw(value) => Some(value.span.start),
        CoreStmt::Trap { span, .. } => Some(span.start),
    }
}

fn facts_for_static_item(program: &CoreProgram, item: &StaticInitItem) -> FunctionFacts {
    match item {
        StaticInitItem::Field { default, .. } => facts_for_expr(program, default),
        StaticInitItem::Block { stmts, .. } => facts_for_stmts(program, stmts),
    }
}

fn facts_for_function(program: &CoreProgram, function: &CoreFunction) -> FunctionFacts {
    let mut facts = FunctionFacts {
        is_async: function.is_async,
        is_generator: function.is_generator,
        calls_super: function.calls_super,
        ..FunctionFacts::default()
    };
    let mut local_collector = LocalCollector {
        max: &mut facts.locals,
    };
    for param in &function.params {
        local_collector.on_local(param.local);
        if let Some(default) = &param.default {
            visit_expr(default, &mut local_collector);
        }
    }
    for capture in &function.captures {
        local_collector.on_local(capture.local);
        if capture.mutable {
            facts.boxed_locals.insert(capture.local);
        }
    }
    visit_stmts(&function.body, &mut local_collector);

    let mut mutable_captures = MutableCaptureCollector {
        program,
        boxed: &mut facts.boxed_locals,
    };
    for param in &function.params {
        if let Some(default) = &param.default {
            visit_expr(default, &mut mutable_captures);
        }
    }
    visit_stmts(&function.body, &mut mutable_captures);

    let mut closure_collector = ClosureCollector {
        found: &mut facts.closure_functions,
    };
    for param in &function.params {
        if let Some(default) = &param.default {
            visit_expr(default, &mut closure_collector);
        }
    }
    visit_stmts(&function.body, &mut closure_collector);

    for param in &function.params {
        if let Some(default) = &param.default {
            scan_features(default, &mut facts);
        }
    }
    scan_features_in_stmts(&function.body, &mut facts);

    facts.assigned_locals = collect_assigned_locals_in_stmts(program, &function.body);
    facts
}

/// Highest local slot referenced by `function` plus one, across its params,
/// captures, default expressions, and body.
///
/// Post-lowering rewrite passes that append synthetic locals use this bound as
/// their first fresh slot so generated bindings never alias existing ones.
pub fn function_local_bound(function: &CoreFunction) -> usize {
    let mut facts = FunctionFacts::default();
    let mut collector = LocalCollector {
        max: &mut facts.locals,
    };
    for param in &function.params {
        collector.on_local(param.local);
        if let Some(default) = &param.default {
            visit_expr(default, &mut collector);
        }
    }
    for capture in &function.captures {
        collector.on_local(capture.local);
    }
    visit_stmts(&function.body, &mut collector);
    facts.locals
}

fn facts_for_expr(program: &CoreProgram, expr: &CoreExpr) -> FunctionFacts {
    let mut facts = FunctionFacts::default();
    let mut local_collector = LocalCollector {
        max: &mut facts.locals,
    };
    visit_expr(expr, &mut local_collector);
    visit_expr(
        expr,
        &mut MutableCaptureCollector {
            program,
            boxed: &mut facts.boxed_locals,
        },
    );
    visit_expr(
        expr,
        &mut ClosureCollector {
            found: &mut facts.closure_functions,
        },
    );
    scan_features(expr, &mut facts);
    facts.assigned_locals = collect_assigned_locals_in_expr(program, expr);
    facts
}

fn facts_for_stmts(program: &CoreProgram, stmts: &[CoreStmt]) -> FunctionFacts {
    let mut facts = FunctionFacts::default();
    let mut local_collector = LocalCollector {
        max: &mut facts.locals,
    };
    visit_stmts(stmts, &mut local_collector);
    visit_stmts(
        stmts,
        &mut MutableCaptureCollector {
            program,
            boxed: &mut facts.boxed_locals,
        },
    );
    visit_stmts(
        stmts,
        &mut ClosureCollector {
            found: &mut facts.closure_functions,
        },
    );
    scan_features_in_stmts(stmts, &mut facts);
    facts.assigned_locals = collect_assigned_locals_in_stmts(program, stmts);
    facts
}

trait FactVisitor {
    fn on_local(&mut self, _local: LocalId) {}
    fn on_closure(&mut self, _func: FuncId, _captures: &[LocalId]) {}
}

struct LocalCollector<'a> {
    max: &'a mut usize,
}

impl FactVisitor for LocalCollector<'_> {
    fn on_local(&mut self, local: LocalId) {
        *self.max = (*self.max).max(local.0 as usize + 1);
    }
}

struct ClosureCollector<'a> {
    found: &'a mut HashSet<FuncId>,
}

impl FactVisitor for ClosureCollector<'_> {
    fn on_closure(&mut self, func: FuncId, _captures: &[LocalId]) {
        self.found.insert(func);
    }
}

struct MutableCaptureCollector<'a> {
    program: &'a CoreProgram,
    boxed: &'a mut HashSet<LocalId>,
}

impl FactVisitor for MutableCaptureCollector<'_> {
    fn on_closure(&mut self, func: FuncId, captures: &[LocalId]) {
        let Some(target) = self.program.function(func) else {
            return;
        };
        for (index, local) in captures.iter().enumerate() {
            if target
                .captures
                .get(index)
                .is_some_and(|capture| capture.mutable)
            {
                self.boxed.insert(*local);
            }
        }
    }
}

fn visit_stmts(stmts: &[CoreStmt], visitor: &mut dyn FactVisitor) {
    for stmt in stmts {
        visit_stmt(stmt, visitor);
    }
}

fn visit_stmt(stmt: &CoreStmt, visitor: &mut dyn FactVisitor) {
    match stmt {
        CoreStmt::Let { local, init, .. } => {
            visitor.on_local(*local);
            if let Some(init) = init {
                visit_expr(init, visitor);
            }
        }
        CoreStmt::Assign { target, value } => {
            match target {
                CoreTarget::Local(local) => visitor.on_local(*local),
                CoreTarget::Global(_) => {}
                CoreTarget::Member { object, .. } => visit_expr(object, visitor),
                CoreTarget::Index { object, index } => {
                    visit_expr(object, visitor);
                    visit_expr(index, visitor);
                }
            }
            visit_expr(value, visitor);
        }
        CoreStmt::Expr(expr) => visit_expr(expr, visitor),
        CoreStmt::Block(stmts) => visit_stmts(stmts, visitor),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            visit_expr(cond, visitor);
            visit_stmts(then_branch, visitor);
            visit_stmts(else_branch, visitor);
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if let Some(cond) = cond {
                visit_expr(cond, visitor);
            }
            visit_stmts(body, visitor);
            visit_stmts(step, visitor);
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
        CoreStmt::Try {
            body,
            catch_local,
            catch_body,
            finally_body,
            effect,
            disposal: _,
        } => {
            visit_stmts(body, visitor);
            if let Some((local, _)) = catch_local {
                visitor.on_local(*local);
            }
            visit_stmts(catch_body, visitor);
            visit_stmts(finally_body, visitor);
            if let Some(effect) = effect {
                visit_expr(&effect.body, visitor);
                if let Some(error_local) = effect.error_local {
                    visitor.on_local(error_local);
                }
                for clause in &effect.clauses {
                    let (bindings, test, body) = match clause {
                        EffectCatchClause::Effect {
                            arg_locals,
                            bindings,
                            test,
                            body,
                            ..
                        } => {
                            for local in arg_locals {
                                visitor.on_local(*local);
                            }
                            (bindings, test, body)
                        }
                        EffectCatchClause::Error {
                            bindings,
                            test,
                            body,
                        } => (bindings, test, body),
                    };
                    visit_stmts(bindings, visitor);
                    visit_expr(test, visitor);
                    visit_stmts(body, visitor);
                }
            }
        }
        CoreStmt::Return(value) => {
            if let Some(value) = value {
                visit_expr(value, visitor);
            }
        }
        CoreStmt::Throw(value) => visit_expr(value, visitor),
        CoreStmt::Trap { .. } => {}
    }
}

fn visit_expr(expr: &CoreExpr, visitor: &mut dyn FactVisitor) {
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. } => {}
        CoreExprKind::Local(local) => visitor.on_local(*local),
        CoreExprKind::Unary { operand, .. } => visit_expr(operand, visitor),
        CoreExprKind::Binary { left, right, .. } => {
            visit_expr(left, visitor);
            visit_expr(right, visitor);
        }
        CoreExprKind::Call { callee, args } | CoreExprKind::NewValue { callee, args, .. } => {
            visit_expr(callee, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::CallCap {
            callee,
            args,
            capabilities,
        }
        | CoreExprKind::NewValueCap {
            callee,
            args,
            capabilities,
            ..
        } => {
            visit_expr(callee, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
            for capability in capabilities {
                visit_expr(&capability.value, visitor);
            }
        }
        CoreExprKind::CallEffect {
            callee,
            args,
            capabilities,
        } => {
            visit_expr(callee, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
            for capability in capabilities {
                visit_expr(&capability.value, visitor);
            }
        }
        CoreExprKind::PerformEffect { args, .. } => {
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::ResumeEffect { value, .. } => visit_expr(value, visitor),
        CoreExprKind::EffectControlValue { value } => {
            if let Some(value) = value {
                visit_expr(value, visitor);
            }
        }
        CoreExprKind::IsArray(value) => visit_expr(value, visitor),
        CoreExprKind::Spread { value, .. } => visit_expr(value, visitor),
        CoreExprKind::CallMethod { object, args, .. } => {
            visit_expr(object, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::CallMethodCap {
            object,
            args,
            capabilities,
            ..
        } => {
            visit_expr(object, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
            for capability in capabilities {
                visit_expr(&capability.value, visitor);
            }
        }
        CoreExprKind::New { args, .. } => {
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::NewCap {
            args, capabilities, ..
        } => {
            for arg in args {
                visit_expr(arg, visitor);
            }
            for capability in capabilities {
                visit_expr(&capability.value, visitor);
            }
        }
        CoreExprKind::Capability { .. } => {}
        CoreExprKind::MethodGroup { object, .. } | CoreExprKind::MemberGet { object, .. } => {
            visit_expr(object, visitor)
        }
        CoreExprKind::IndexGet { object, index, .. } => {
            visit_expr(object, visitor);
            visit_expr(index, visitor);
        }
        CoreExprKind::MakeArray(items) => {
            for item in items {
                visit_expr(item, visitor);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                visit_expr(element, visitor);
            }
        }
        CoreExprKind::MakeClosure { func, captures } => {
            visitor.on_closure(*func, captures);
            for capture in captures {
                visitor.on_local(*capture);
            }
        }
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                visit_expr(item, visitor);
            }
        }
        CoreExprKind::EnumTag(value)
        | CoreExprKind::EnumField { value, .. }
        | CoreExprKind::InstanceOf { value, .. }
        | CoreExprKind::CheckedCast { value, .. }
        | CoreExprKind::Await(value) => visit_expr(value, visitor),
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                visit_expr(value, visitor);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            visit_expr(cond, visitor);
            visit_expr(then_expr, visitor);
            visit_expr(else_expr, visitor);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            visit_stmts(stmts, visitor);
            visit_expr(tail, visitor);
        }
    }
}

fn visit_reachable_expr(expr: &CoreExpr, visit: &mut dyn FnMut(&CoreExpr)) {
    visit(expr);
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Local(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. } => {}
        CoreExprKind::Unary { operand, .. } => visit_reachable_expr(operand, visit),
        CoreExprKind::Binary { left, right, .. } => {
            visit_reachable_expr(left, visit);
            visit_reachable_expr(right, visit);
        }
        CoreExprKind::Call { callee, args } | CoreExprKind::NewValue { callee, args, .. } => {
            visit_reachable_expr(callee, visit);
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::CallCap {
            callee,
            args,
            capabilities,
        }
        | CoreExprKind::NewValueCap {
            callee,
            args,
            capabilities,
            ..
        } => {
            visit_reachable_expr(callee, visit);
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
            for capability in capabilities {
                visit_reachable_expr(&capability.value, visit);
            }
        }
        CoreExprKind::CallEffect {
            callee,
            args,
            capabilities,
        } => {
            visit_reachable_expr(callee, visit);
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
            for capability in capabilities {
                visit_reachable_expr(&capability.value, visit);
            }
        }
        CoreExprKind::PerformEffect { args, .. } => {
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::ResumeEffect { value, .. } => visit_reachable_expr(value, visit),
        CoreExprKind::EffectControlValue { value } => {
            if let Some(value) = value {
                visit_reachable_expr(value, visit);
            }
        }
        CoreExprKind::IsArray(value) => visit_reachable_expr(value, visit),
        CoreExprKind::Spread { value, .. } => visit_reachable_expr(value, visit),
        CoreExprKind::CallMethod { object, args, .. } => {
            visit_reachable_expr(object, visit);
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::CallMethodCap {
            object,
            args,
            capabilities,
            ..
        } => {
            visit_reachable_expr(object, visit);
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
            for capability in capabilities {
                visit_reachable_expr(&capability.value, visit);
            }
        }
        CoreExprKind::New { args, .. } => {
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::NewCap {
            args, capabilities, ..
        } => {
            for arg in args {
                visit_reachable_expr(arg, visit);
            }
            for capability in capabilities {
                visit_reachable_expr(&capability.value, visit);
            }
        }
        CoreExprKind::Capability { .. } => {}
        CoreExprKind::MethodGroup { object, .. } | CoreExprKind::MemberGet { object, .. } => {
            visit_reachable_expr(object, visit)
        }
        CoreExprKind::IndexGet { object, index, .. } => {
            visit_reachable_expr(object, visit);
            visit_reachable_expr(index, visit);
        }
        CoreExprKind::MakeArray(elements) => {
            for element in elements {
                visit_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                visit_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeClosure { .. } => {}
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                visit_reachable_expr(item, visit);
            }
        }
        CoreExprKind::EnumTag(value)
        | CoreExprKind::EnumField { value, .. }
        | CoreExprKind::InstanceOf { value, .. }
        | CoreExprKind::CheckedCast { value, .. }
        | CoreExprKind::Await(value) => visit_reachable_expr(value, visit),
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                visit_reachable_expr(value, visit);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            visit_reachable_expr(cond, visit);
            visit_reachable_expr(then_expr, visit);
            visit_reachable_expr(else_expr, visit);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            visit_reachable_stmts(stmts, visit);
            visit_reachable_expr(tail, visit);
        }
    }
}

fn visit_reachable_stmts(stmts: &[CoreStmt], visit: &mut dyn FnMut(&CoreExpr)) {
    for stmt in stmts {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    visit_reachable_expr(init, visit);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(_) | CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => visit_reachable_expr(object, visit),
                    CoreTarget::Index { object, index } => {
                        visit_reachable_expr(object, visit);
                        visit_reachable_expr(index, visit);
                    }
                }
                visit_reachable_expr(value, visit);
            }
            CoreStmt::Expr(expr) => visit_reachable_expr(expr, visit),
            CoreStmt::Block(inner) => visit_reachable_stmts(inner, visit),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                visit_reachable_expr(cond, visit);
                visit_reachable_stmts(then_branch, visit);
                visit_reachable_stmts(else_branch, visit);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    visit_reachable_expr(cond, visit);
                }
                visit_reachable_stmts(body, visit);
                visit_reachable_stmts(step, visit);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                effect,
                ..
            } => {
                visit_reachable_stmts(body, visit);
                visit_reachable_stmts(catch_body, visit);
                visit_reachable_stmts(finally_body, visit);
                if let Some(effect) = effect {
                    visit_reachable_expr(&effect.body, visit);
                    for clause in &effect.clauses {
                        let (bindings, test, body) = match clause {
                            EffectCatchClause::Effect {
                                bindings,
                                test,
                                body,
                                ..
                            }
                            | EffectCatchClause::Error {
                                bindings,
                                test,
                                body,
                            } => (bindings, test, body),
                        };
                        visit_reachable_stmts(bindings, visit);
                        visit_reachable_expr(test, visit);
                        visit_reachable_stmts(body, visit);
                    }
                }
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    visit_reachable_expr(value, visit);
                }
            }
            CoreStmt::Throw(value) => visit_reachable_expr(value, visit),
            CoreStmt::Trap { .. } => {}
        }
    }
}

fn scan_features(expr: &CoreExpr, facts: &mut FunctionFacts) {
    facts.contains_effect_try |= expr_contains_effect_try(expr);
    visit_reachable_expr(expr, &mut |candidate| match candidate.kind {
        CoreExprKind::Await(_) => facts.contains_await = true,
        CoreExprKind::Yield { .. } => facts.contains_yield = true,
        CoreExprKind::This => facts.contains_this = true,
        CoreExprKind::Super => facts.contains_super = true,
        _ => {}
    });
}

fn scan_features_in_stmts(stmts: &[CoreStmt], facts: &mut FunctionFacts) {
    facts.contains_effect_try |= stmts_contain_effect_try(stmts);
    visit_reachable_stmts(stmts, &mut |candidate| match candidate.kind {
        CoreExprKind::Await(_) => facts.contains_await = true,
        CoreExprKind::Yield { .. } => facts.contains_yield = true,
        CoreExprKind::This => facts.contains_this = true,
        CoreExprKind::Super => facts.contains_super = true,
        _ => {}
    });
}

fn collect_assigned_locals_in_expr(program: &CoreProgram, expr: &CoreExpr) -> HashSet<LocalId> {
    let mut assigned = HashSet::new();
    let aliases = HashMap::new();
    let mut scan = AssignmentScan {
        program,
        assigned: &mut assigned,
    };
    scan.expr(expr, &aliases);
    assigned
}

/// Collects locals assigned by a statement list, following inline closure
/// captures back to the enclosing binding.
pub fn collect_assigned_locals(program: &CoreProgram, stmts: &[CoreStmt]) -> HashSet<LocalId> {
    collect_assigned_locals_in_stmts(program, stmts)
}

fn collect_assigned_locals_in_stmts(program: &CoreProgram, stmts: &[CoreStmt]) -> HashSet<LocalId> {
    let mut assigned = HashSet::new();
    let aliases = HashMap::new();
    let mut scan = AssignmentScan {
        program,
        assigned: &mut assigned,
    };
    scan.stmts(stmts, &aliases);
    assigned
}

struct AssignmentScan<'a> {
    program: &'a CoreProgram,
    assigned: &'a mut HashSet<LocalId>,
}

impl AssignmentScan<'_> {
    fn stmts(&mut self, stmts: &[CoreStmt], aliases: &HashMap<LocalId, LocalId>) {
        for stmt in stmts {
            self.stmt(stmt, aliases);
        }
    }

    fn stmt(&mut self, stmt: &CoreStmt, aliases: &HashMap<LocalId, LocalId>) {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    self.expr(init, aliases);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(local) => {
                        let resolved = aliases.get(local).copied().unwrap_or(*local);
                        self.assigned.insert(resolved);
                    }
                    CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => self.expr(object, aliases),
                    CoreTarget::Index { object, index } => {
                        self.expr(object, aliases);
                        self.expr(index, aliases);
                    }
                }
                self.expr(value, aliases);
            }
            CoreStmt::Expr(expr) => self.expr(expr, aliases),
            CoreStmt::Block(inner) => self.stmts(inner, aliases),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond, aliases);
                self.stmts(then_branch, aliases);
                self.stmts(else_branch, aliases);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    self.expr(cond, aliases);
                }
                self.stmts(body, aliases);
                self.stmts(step, aliases);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                effect,
                ..
            } => {
                self.stmts(body, aliases);
                self.stmts(catch_body, aliases);
                self.stmts(finally_body, aliases);
                if let Some(effect) = effect {
                    self.expr(&effect.body, aliases);
                    for clause in &effect.clauses {
                        let (bindings, test, body) = match clause {
                            EffectCatchClause::Effect {
                                bindings,
                                test,
                                body,
                                ..
                            }
                            | EffectCatchClause::Error {
                                bindings,
                                test,
                                body,
                            } => (bindings, test, body),
                        };
                        self.stmts(bindings, aliases);
                        self.expr(test, aliases);
                        self.stmts(body, aliases);
                    }
                }
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreStmt::Throw(value) => self.expr(value, aliases),
            CoreStmt::Trap { .. } => {}
        }
    }

    fn expr(&mut self, expr: &CoreExpr, aliases: &HashMap<LocalId, LocalId>) {
        match &expr.kind {
            CoreExprKind::Const(_)
            | CoreExprKind::Local(_)
            | CoreExprKind::Global(_)
            | CoreExprKind::FuncRef(_)
            | CoreExprKind::ClassRef(_)
            | CoreExprKind::This
            | CoreExprKind::Super
            | CoreExprKind::StdBuiltin { .. } => {}
            CoreExprKind::Unary { operand, .. } => self.expr(operand, aliases),
            CoreExprKind::Binary { left, right, .. } => {
                self.expr(left, aliases);
                self.expr(right, aliases);
            }
            CoreExprKind::Call { callee, args } | CoreExprKind::NewValue { callee, args, .. } => {
                self.expr(callee, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::CallCap {
                callee,
                args,
                capabilities,
            }
            | CoreExprKind::NewValueCap {
                callee,
                args,
                capabilities,
                ..
            } => {
                self.expr(callee, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
                for capability in capabilities {
                    self.expr(&capability.value, aliases);
                }
            }
            CoreExprKind::CallEffect {
                callee,
                args,
                capabilities,
            } => {
                self.expr(callee, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
                for capability in capabilities {
                    self.expr(&capability.value, aliases);
                }
            }
            CoreExprKind::PerformEffect { args, .. } => {
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::ResumeEffect { value, .. } => self.expr(value, aliases),
            CoreExprKind::EffectControlValue { value } => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreExprKind::IsArray(value) => self.expr(value, aliases),
            CoreExprKind::Spread { value, .. } => self.expr(value, aliases),
            CoreExprKind::CallMethod { object, args, .. } => {
                self.expr(object, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::CallMethodCap {
                object,
                args,
                capabilities,
                ..
            } => {
                self.expr(object, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
                for capability in capabilities {
                    self.expr(&capability.value, aliases);
                }
            }
            CoreExprKind::New { args, .. } => {
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::NewCap {
                args, capabilities, ..
            } => {
                for arg in args {
                    self.expr(arg, aliases);
                }
                for capability in capabilities {
                    self.expr(&capability.value, aliases);
                }
            }
            CoreExprKind::Capability { .. } => {}
            CoreExprKind::MethodGroup { object, .. } | CoreExprKind::MemberGet { object, .. } => {
                self.expr(object, aliases)
            }
            CoreExprKind::IndexGet { object, index, .. } => {
                self.expr(object, aliases);
                self.expr(index, aliases);
            }
            CoreExprKind::MakeArray(elements) => {
                for element in elements {
                    self.expr(element, aliases);
                }
            }
            CoreExprKind::MakeTuple { elements, .. } => {
                for element in elements {
                    self.expr(element, aliases);
                }
            }
            CoreExprKind::MakeClosure { func, captures } => {
                if let Some(function) = self.program.function(*func) {
                    let mut inner_aliases = HashMap::new();
                    for (capture, outer) in function.captures.iter().zip(captures.iter()) {
                        let resolved = aliases.get(outer).copied().unwrap_or(*outer);
                        inner_aliases.insert(capture.local, resolved);
                    }
                    self.stmts(&function.body, &inner_aliases);
                }
            }
            CoreExprKind::MakeEnum { payload, .. } => {
                for item in payload {
                    self.expr(item, aliases);
                }
            }
            CoreExprKind::EnumTag(value)
            | CoreExprKind::EnumField { value, .. }
            | CoreExprKind::InstanceOf { value, .. }
            | CoreExprKind::CheckedCast { value, .. }
            | CoreExprKind::Await(value) => self.expr(value, aliases),
            CoreExprKind::Yield { value, .. } => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                self.expr(cond, aliases);
                self.expr(then_expr, aliases);
                self.expr(else_expr, aliases);
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.stmts(stmts, aliases);
                self.expr(tail, aliases);
            }
        }
    }
}

/// Visits expressions in a program without entering inline closure bodies.
///
/// Closure bodies are separate [`CoreFunction`] entries and are visited when
/// their own function entry is reached.
pub fn visit_program_exprs(program: &CoreProgram, visit: &mut dyn FnMut(&CoreExpr)) {
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        for param in &function.params {
            if let Some(default) = &param.default {
                visit_reachable_expr(default, visit);
            }
        }
        visit_reachable_stmts(&function.body, visit);
    }
    for module in &program.modules {
        visit_reachable_stmts(&module.init_stmts, visit);
    }
    for global in &program.globals {
        if let Some(init) = &global.init {
            visit_reachable_expr(init, visit);
        }
    }
    for class in &program.classes {
        for field in &class.fields {
            if let Some(default) = &field.default {
                visit_reachable_expr(default, visit);
            }
        }
        for block in &class.static_blocks {
            visit_reachable_stmts(block, visit);
        }
    }
}

/// Returns whether an expression contains `Await` outside inline closures.
pub fn expr_contains_await(expr: &CoreExpr) -> bool {
    let mut found = false;
    visit_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether a statement list contains `Await` outside inline closures.
pub fn stmts_contain_await(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    visit_reachable_stmts(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether an expression contains `Yield` outside inline closures.
pub fn expr_contains_yield(expr: &CoreExpr) -> bool {
    let mut found = false;
    visit_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Returns whether a statement list contains `Yield` outside inline closures.
pub fn stmts_contain_yield(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    visit_reachable_stmts(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Collects every expression reachable from `stmts` without descending into
/// inline closure bodies. Used by the on-demand effect-coloring pass.
pub fn reachable_exprs(stmts: &[CoreStmt]) -> Vec<CoreExpr> {
    let mut out = Vec::new();
    visit_reachable_stmts(stmts, &mut |expr| out.push(expr.clone()));
    out
}

/// Returns whether a statement list directly contains an effect operation or
/// handler resume (closure bodies are intentionally excluded).
pub fn stmts_have_effect_constructs(stmts: &[CoreStmt]) -> bool {
    reachable_exprs(stmts).iter().any(|expr| {
        matches!(
            expr.kind,
            CoreExprKind::PerformEffect { .. } | CoreExprKind::ResumeEffect { .. }
        )
    })
}

/// Returns whether an expression contains a `ResumeEffect` outside inline
/// closure bodies.
pub fn expr_contains_resume(expr: &CoreExpr) -> bool {
    let mut found = false;
    visit_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::ResumeEffect { .. }) {
            found = true;
        }
    });
    found
}

/// Returns whether a statement list contains a `ResumeEffect` outside inline
/// closure bodies.
pub fn stmts_contain_resume(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    visit_reachable_stmts(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::ResumeEffect { .. }) {
            found = true;
        }
    });
    found
}

/// Returns whether an expression contains an algebraic-effect `try` handler.
pub fn expr_contains_effect_try(expr: &CoreExpr) -> bool {
    let mut found = false;
    visit_reachable_expr(expr, &mut |candidate| {
        if let CoreExprKind::BlockExpr { stmts, .. } = &candidate.kind {
            if stmts_contain_effect_try(stmts) {
                found = true;
            }
        }
    });
    found
}

/// Returns whether a statement list contains an algebraic-effect `try` handler.
pub fn stmts_contain_effect_try(stmts: &[CoreStmt]) -> bool {
    for stmt in stmts {
        let contains = match stmt {
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                effect,
                ..
            } => {
                effect.is_some()
                    || stmts_contain_effect_try(body)
                    || stmts_contain_effect_try(catch_body)
                    || stmts_contain_effect_try(finally_body)
            }
            CoreStmt::Block(inner) => stmts_contain_effect_try(inner),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                expr_contains_effect_try(cond)
                    || stmts_contain_effect_try(then_branch)
                    || stmts_contain_effect_try(else_branch)
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                cond.as_ref().is_some_and(expr_contains_effect_try)
                    || stmts_contain_effect_try(body)
                    || stmts_contain_effect_try(step)
            }
            CoreStmt::Let {
                init: Some(init), ..
            } => expr_contains_effect_try(init),
            CoreStmt::Assign { target, value } => {
                let target_contains = match target {
                    CoreTarget::Member { object, .. } => expr_contains_effect_try(object),
                    CoreTarget::Index { object, index } => {
                        expr_contains_effect_try(object) || expr_contains_effect_try(index)
                    }
                    CoreTarget::Local(_) | CoreTarget::Global(_) => false,
                };
                target_contains || expr_contains_effect_try(value)
            }
            CoreStmt::Expr(expr) | CoreStmt::Throw(expr) => expr_contains_effect_try(expr),
            CoreStmt::Return(Some(expr)) => expr_contains_effect_try(expr),
            _ => false,
        };
        if contains {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TailResumeKind {
    NoResume,
    TailResume,
    NonTail,
}

fn classify_tail_stmts(stmts: &[CoreStmt], result: LocalId) -> TailResumeKind {
    let Some((last, prefix)) = stmts.split_last() else {
        return TailResumeKind::NoResume;
    };
    if stmts_contain_resume(prefix) {
        return TailResumeKind::NonTail;
    }
    classify_tail_stmt(last, result)
}

fn classify_tail_stmt(stmt: &CoreStmt, result: LocalId) -> TailResumeKind {
    match stmt {
        CoreStmt::Block(inner) => classify_tail_stmts(inner, result),
        CoreStmt::Expr(expr) => classify_tail_expr(expr),
        CoreStmt::Assign {
            target: CoreTarget::Local(local),
            value,
        } if *local == result => classify_tail_expr(value),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            if expr_contains_resume(cond) {
                return TailResumeKind::NonTail;
            }
            let then_kind = classify_tail_stmts(then_branch, result);
            let else_kind = classify_tail_stmts(else_branch, result);
            match (then_kind, else_kind) {
                (TailResumeKind::NonTail, _) | (_, TailResumeKind::NonTail) => {
                    TailResumeKind::NonTail
                }
                (TailResumeKind::TailResume, _) | (_, TailResumeKind::TailResume) => {
                    TailResumeKind::TailResume
                }
                _ => TailResumeKind::NoResume,
            }
        }
        other => {
            if stmts_contain_resume(std::slice::from_ref(other)) {
                TailResumeKind::NonTail
            } else {
                TailResumeKind::NoResume
            }
        }
    }
}

fn classify_tail_expr(expr: &CoreExpr) -> TailResumeKind {
    match &expr.kind {
        CoreExprKind::ResumeEffect {
            value,
            is_throw: false,
            ..
        } => {
            // A resume argument that itself resumes is evaluated before the
            // tail resume and must not be flattened into the driver loop.
            if expr_contains_resume(value) {
                TailResumeKind::NonTail
            } else {
                TailResumeKind::TailResume
            }
        }
        _ if expr_contains_resume(expr) => TailResumeKind::NonTail,
        _ => TailResumeKind::NoResume,
    }
}

/// Returns whether an effect clause resumes its continuation directly in
/// tail position on every path that resumes.
///
/// Such a clause can be run by looping the suspended body frame directly instead
/// of recursively re-entering the handler driver: the handler body either ends
/// in a tail `ctx.resume(arg)` or completes (or raises) without resuming, and
/// never post-processes a resume result.
pub fn effect_clause_is_tail_resumptive(clause: &EffectCatchClause, result: LocalId) -> bool {
    let EffectCatchClause::Effect { body, .. } = clause else {
        return false;
    };
    classify_tail_stmts(body, result) == TailResumeKind::TailResume
}
