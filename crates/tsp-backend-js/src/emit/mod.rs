//! Orchestration for emitting one lowered `CoreProgram` as an ES module.
//!
//! [`JsEmitter`] owns the shared state (output buffer, indentation, name
//! tables, scope stack) and exposes small helpers used by the declaration,
//! statement, and expression emitters in the sibling modules.

use std::collections::{HashMap, HashSet};

use tsp_ir::{BackendPlan, ClassId, CoreFunction, CoreProgram, EnumId, FuncId, GlobalId, LocalId};
use tsp_sema::SemanticModel;
use tsp_sema::SymbolId;

use crate::runtime::emit_runtime;

mod decl;
mod effect;
mod expr;
pub(crate) mod features;

mod names;
mod stmt;

pub(crate) use self::names::{property_access, ProgramNames};

/// Emits the complete ES module source for `program`.
pub(crate) fn emit_program(program: &CoreProgram, model: Option<&SemanticModel>) -> String {
    let mut emitter = JsEmitter::new(program, model);
    emitter.run();
    emitter.out
}

/// Describes the class and member that own a method function.
#[derive(Clone)]
pub(crate) struct MethodOwner {
    pub(crate) class: ClassId,
    pub(crate) name: String,
    pub(crate) is_static: bool,
}

/// Mutable emission state shared by every emitter submodule.
pub(crate) struct JsEmitter<'a> {
    pub(crate) program: &'a CoreProgram,
    pub(crate) semantic: Option<&'a SemanticModel>,
    pub(crate) out: String,
    pub(crate) indent: usize,
    pub(crate) names: ProgramNames,
    pub(crate) interface_ids: Vec<SymbolId>,
    pub(crate) method_owners: HashMap<FuncId, MethodOwner>,
    pub(crate) plan: BackendPlan,
    pub(crate) scopes: Vec<stmt::LocalScope>,
    pub(crate) assigned_locals: HashSet<LocalId>,
    pub(crate) current_async_generator: bool,
    /// When emitting a generator body, the local holding the bag that was
    /// captured synchronously when the generator object was created.
    pub(crate) cap_source: Option<String>,
    /// Class whose constructor is currently being emitted, if any. Used to
    /// recognize `super(...)` calls that target a built-in base class such as
    /// `Error`.
    pub(crate) current_constructor: Option<ClassId>,
    /// True while emitting the body of a function that returns an effect
    /// stepper rather than an ordinary value.
    pub(crate) effect_stepper: bool,
    /// Whether the active effect stepper is an async generator.
    pub(crate) effect_stepper_async: bool,
    /// Whether any lowered callable returns an effect stepper. When true,
    /// calls outside a stepper body (including dynamically dispatched method
    /// and indirect calls) are wrapped in `__tsp_effect_run` so a returned
    /// stepper is driven to its final value instead of leaking.
    pub(crate) has_effect_capable_calls: bool,
    /// Deep-handler drivers currently in emission scope.
    pub(crate) effect_drivers: Vec<EffectDriverCtx>,
    /// Deterministic per-emitter serial used to name generated effect helpers.
    pub(crate) emit_serial: u64,
}

/// Names of the generated deep-handler driver surrounding a handler body.
#[derive(Clone)]
pub(crate) struct EffectDriverCtx {
    pub(crate) driver: String,
    pub(crate) body: String,
    pub(crate) resumed: Option<String>,
    /// Loop label used when the current clause is tail-resumptive. A tail
    /// `ctx.resume(arg)` feeds `arg` straight back into the suspended body
    /// stepper instead of recursively calling the handler driver.
    pub(crate) tail_loop: Option<String>,
}

impl<'a> JsEmitter<'a> {
    fn new(program: &'a CoreProgram, semantic: Option<&'a SemanticModel>) -> Self {
        let mut class_owned = HashSet::new();
        let mut method_owners = HashMap::new();
        for class in &program.classes {
            for &constructor in &class.constructors {
                class_owned.insert(constructor);
            }
            for method in class.methods.iter().chain(class.default_methods.iter()) {
                class_owned.insert(method.func);
                method_owners.insert(
                    method.func,
                    MethodOwner {
                        class: class.id,
                        name: method.dispatch_name.clone(),
                        is_static: method.is_static,
                    },
                );
            }
        }
        let plan = program.backend_plan();
        let names = ProgramNames::build(program, &class_owned, &plan.closure_functions);

        let mut interface_ids = Vec::new();
        for class in &program.classes {
            for symbol in &class.interfaces {
                if !interface_ids.iter().any(|existing| existing == symbol) {
                    interface_ids.push(*symbol);
                }
            }
        }

        // The root scope is never popped; every declaration body pushes its
        // own scope on top of it. Keeping it present from the start makes
        // scope lookups total for the lifetime of the emitter.
        let mut scopes = Vec::with_capacity(8);
        scopes.push(stmt::LocalScope::top_level(&names, None));

        Self {
            program,
            semantic,
            out: String::new(),
            indent: 0,
            names,
            interface_ids,
            method_owners,
            plan,
            scopes,
            assigned_locals: HashSet::new(),
            current_async_generator: false,
            cap_source: None,
            current_constructor: None,
            effect_stepper: false,
            effect_stepper_async: false,
            has_effect_capable_calls: program
                .functions
                .iter()
                .any(|function| function.effectful && !function.is_generator),
            effect_drivers: Vec::new(),
            emit_serial: 0,
        }
    }

    fn run(&mut self) {
        emit_runtime(
            &mut self.out,
            &features::RuntimeFeatures::analyze(self.program, self.semantic),
        );
        self.out.push('\n');

        decl::emit_enums(self);
        decl::emit_constructors(self);
        decl::emit_free_functions(self);
        decl::emit_classes(self);
        decl::emit_global_declarations(self);
        decl::emit_modules(self);
        decl::emit_entry_exports(self);
        debug_assert!(
            self.scopes
                .iter()
                .all(|scope| scope.optional_temps.is_empty()),
            "optional-chain temporaries leaked past emission"
        );
    }

    /// Installs the precomputed assigned-local facts for a function body.
    pub(crate) fn begin_function_body(&mut self, function: FuncId) {
        self.assigned_locals.clear();
        if let Some(facts) = self.plan.function(function) {
            self.assigned_locals
                .extend(facts.assigned_locals.iter().copied());
        }
    }

    /// Extends the current assigned-local set with an inline closure body.
    ///
    /// Closure emission is nested inside its parent expression. The previous
    /// emitter deliberately retained the parent's assignments and added the
    /// closure body assignments, so declarations in the closure use the same
    /// `let`/`const` decisions without losing the surrounding scan.
    pub(crate) fn extend_function_body(&mut self, function: FuncId) {
        if let Some(facts) = self.plan.function(function) {
            self.assigned_locals
                .extend(facts.assigned_locals.iter().copied());
        }
    }

    /// Installs the precomputed assigned-local facts for a module body.
    pub(crate) fn begin_module_body(&mut self, module: usize) {
        self.assigned_locals.clear();
        if let Some(facts) = self.plan.module(module).map(|plan| &plan.body_facts) {
            self.assigned_locals
                .extend(facts.assigned_locals.iter().copied());
        }
    }

    /// Installs the precomputed assigned-local facts for one class static
    /// initializer.
    pub(crate) fn begin_static_initializer(&mut self, class: ClassId, ordinal: usize) {
        self.assigned_locals.clear();
        if let Some(facts) = self
            .plan
            .class(class)
            .and_then(|plan| plan.static_initializer_facts.get(ordinal))
        {
            self.assigned_locals
                .extend(facts.assigned_locals.iter().copied());
        }
    }

    /// Returns whether `local` is assigned anywhere in the current body.
    pub(crate) fn local_is_assigned(&self, local: LocalId) -> bool {
        self.assigned_locals.contains(&local)
    }

    /// Appends one line at the current indentation level.
    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// Appends an empty line for visual separation between declarations.
    pub(crate) fn blank_line(&mut self) {
        self.out.push('\n');
    }

    pub(crate) fn indent(&mut self) {
        self.indent += 1;
    }

    pub(crate) fn dedent(&mut self) {
        self.indent = self.indent.saturating_sub(1);
    }

    /// Runs `body` against a temporary buffer and returns everything it wrote,
    /// which lets multi-line expressions such as closures be embedded inline.
    pub(crate) fn capture_lines(&mut self, body: impl FnOnce(&mut Self)) -> String {
        let mut buffer = String::new();
        std::mem::swap(&mut self.out, &mut buffer);
        body(self);
        std::mem::swap(&mut self.out, &mut buffer);
        buffer
    }

    pub(crate) fn capture_body_with_optional_temps(
        &mut self,
        body: impl FnOnce(&mut Self),
    ) -> String {
        let rendered = self.capture_lines(body);
        let temps = self.take_optional_temps();
        if temps.is_empty() {
            return rendered;
        }
        format!(
            "{}let {};\n{}",
            "  ".repeat(self.indent),
            temps.join(", "),
            rendered
        )
    }

    pub(crate) fn capture_function_body(&mut self, function: &CoreFunction) -> String {
        let previous = self.current_async_generator;
        let previous_effect = self.effect_stepper;
        let previous_effect_async = self.effect_stepper_async;
        let previous_drivers = std::mem::take(&mut self.effect_drivers);
        self.current_async_generator = function.is_async && function.is_generator;
        // A nested pure function must not inherit the enclosing stepper's
        // `yield*` protocol: its body executes as an ordinary call made by the
        // stepper. This is particularly important for callbacks passed to
        // an effect-polymorphic higher-order function.
        self.effect_stepper = function.effectful;
        self.effect_stepper_async = function.effectful && function.is_async;
        let body =
            self.capture_body_with_optional_temps(|emitter| emitter.emit_stmts(&function.body));
        self.current_async_generator = previous;
        self.effect_stepper = previous_effect;
        self.effect_stepper_async = previous_effect_async;
        self.effect_drivers = previous_drivers;
        body
    }

    /// Captures a module initializer body that contains an algebraic-effect
    /// handler. Module initializers are already async entry points, so the
    /// body is emitted as an async generator and driven by the effect runtime.
    pub(crate) fn capture_effect_module_body(&mut self, body: impl FnOnce(&mut Self)) -> String {
        let previous_async_generator = self.current_async_generator;
        let previous_effect = self.effect_stepper;
        let previous_effect_async = self.effect_stepper_async;
        let previous_drivers = std::mem::take(&mut self.effect_drivers);
        self.current_async_generator = true;
        self.effect_stepper = true;
        self.effect_stepper_async = true;
        let rendered = self.capture_body_with_optional_temps(body);
        self.current_async_generator = previous_async_generator;
        self.effect_stepper = previous_effect;
        self.effect_stepper_async = previous_effect_async;
        self.effect_drivers = previous_drivers;
        rendered
    }

    pub(crate) fn class_name(&self, id: ClassId) -> String {
        self.names
            .classes
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("__tsp_missing_class_{}", id.0))
    }

    pub(crate) fn enum_name(&self, id: EnumId) -> String {
        self.names
            .enums
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("__tsp_missing_enum_{}", id.0))
    }

    pub(crate) fn global_name(&self, id: GlobalId) -> String {
        self.names
            .globals
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("__tsp_missing_global_{}", id.0))
    }

    /// Resolves a function handle to a JavaScript expression. Declared
    /// functions and constructors use their top-level names; methods fall back
    /// to their owning class member.
    pub(crate) fn function_reference(&self, id: FuncId) -> String {
        if let Some(name) = self.names.functions.get(&id) {
            return name.clone();
        }
        if let Some(owner) = self.method_owners.get(&id) {
            let class_name = self.class_name(owner.class);
            let target = if owner.is_static {
                class_name
            } else {
                format!("{class_name}.prototype")
            };
            return property_access(&target, &owner.name);
        }
        format!("__tsp_missing_function_{}", id.0)
    }

    /// The owning class name for `super` expressions, or `null` at top level.
    pub(crate) fn current_class_name(&self) -> String {
        match self.current_class() {
            Some(class) => self.class_name(class),
            None => "null".to_string(),
        }
    }

    /// Returns the stable numeric id used for an interface symbol at runtime.
    pub(crate) fn interface_id(&mut self, symbol: &SymbolId) -> usize {
        if let Some(index) = self
            .interface_ids
            .iter()
            .position(|existing| existing == symbol)
        {
            return index;
        }
        self.interface_ids.push(*symbol);
        self.interface_ids.len() - 1
    }

    /// Whether `id` is emitted as a top-level function declaration.
    pub(crate) fn is_top_level_function(&self, id: FuncId) -> bool {
        self.names.functions.contains_key(&id) && !self.is_constructor(id)
    }

    /// Whether `id` is one of the constructor functions attached to a class.
    pub(crate) fn is_constructor(&self, id: FuncId) -> bool {
        self.program
            .classes
            .iter()
            .any(|class| class.constructors.contains(&id))
    }
}
