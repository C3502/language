//! C11 emitter orchestration.
//!
//! The emitter consumes only [`tsp_ir::CoreProgram`].  Runtime C sources are
//! embedded from `runtime/`, generated functions are emitted into a buffer so
//! RTTI descriptors can be interned on demand, and finally the translation
//! unit is assembled as: runtime, forward declarations, metadata tables,
//! function definitions, and `main`.

mod async_fn;
mod async_gen;
mod decl;
mod effect;
mod expr;
mod fast;
mod generator;
mod names;
mod rtti;
mod runtime;
mod scalar;
mod standalone;
mod state_machine;
mod stmt;
mod types;

use std::collections::{HashMap, HashSet};

use tsp_ir::{
    BackendPlan, ClassId, CoreCapability, CoreExprKind, CoreFunction, CoreProgram, CoreStmt,
    EnumId, FuncId, LocalId, LoopId,
};
use tsp_sema::SymbolId;

pub(crate) use names::{c_float_literal, c_ident, c_int_literal, c_string_literal};
use runtime::runtime_bundle;
pub(crate) use runtime::runtime_header_bundle;
pub(crate) use standalone::StandaloneUnit;

/// Attempts the self-contained standalone translation unit, keeping classes
/// that extend a built-in base (for example `Error`) on the runtime path so
/// their base initialization stays in one place.
pub(crate) fn try_emit_standalone(program: &CoreProgram) -> Option<StandaloneUnit> {
    if program
        .classes
        .iter()
        .any(|class| class.builtin_base.is_some())
    {
        return None;
    }
    standalone::try_emit_standalone(program)
}

/// Recognizes a capability-channel prologue binding: `let $capN = Capability { key }`.
///
/// Suspended functions (generators and async generators) run their body in a
/// separate step machine after the call-site capability bag is gone, so the
/// entry wrapper reads these slots while the bag is still active and seeds
/// them into the heap frame instead.
pub(crate) fn capability_prologue(stmt: &CoreStmt) -> Option<(LocalId, CoreCapability)> {
    if let CoreStmt::Let {
        local,
        init: Some(expr),
        ..
    } = stmt
    {
        if let CoreExprKind::Capability { key } = &expr.kind {
            return Some((*local, key.clone()));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FuncRole {
    Plain,
    Closure,
    Method(ClassId),
    Constructor(ClassId),
    StaticMethod(ClassId),
}

#[derive(Debug)]
pub(crate) enum ControlFrame {
    Loop {
        id: LoopId,
        uid: u32,
        break_label: String,
        continue_label: String,
        break_used: bool,
        continue_used: bool,
    },
    Try {
        finally_label: String,
        check_label: String,
        ctrl_used: bool,
        check_used: bool,
        in_catch: bool,
        saved_err_slot: usize,
        saved_err_flag: String,
        saved_err_flag_slot: Option<usize>,
    },
}

#[derive(Debug)]
pub(crate) struct FinallyErrorTarget {
    pub(crate) label: String,
    /// Number of enclosing control frames when the finally body began.
    pub(crate) frame_depth: usize,
    pub(crate) used: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct TypeDescEntry {
    pub(crate) kind: &'static str,
    pub(crate) type_id: u32,
    pub(crate) display: String,
    pub(crate) members: Vec<usize>,
}

/// Lexical context for an algebraic-effect handler while its body is emitted.
///
/// Handler code runs inside a heap-backed resumable driver frame. The body
/// stepper and continuation-resume slot live in the enclosing function's
/// shared slot vector, so nested handlers and `ctx.resume` calls can suspend
/// and resume without retaining a native C stack frame.
#[derive(Clone, Debug)]
pub(crate) struct EffectHandlerContext {
    pub(crate) driver_step: String,
    pub(crate) body_slot: usize,
    pub(crate) resumed_slot: usize,
    /// While emitting a tail-resumptive clause, `ctx.resume(value)` can feed
    /// the suspended body frame directly instead of creating a recursive
    /// handler-driver activation. The label names the driver's body loop.
    pub(crate) tail_loop_label: Option<String>,
}

pub(crate) struct CEmitter<'a> {
    pub(crate) program: &'a CoreProgram,
    pub(crate) out: String,
    pub(crate) indent: usize,
    pub(crate) locals: usize,
    pub(crate) temp_base: usize,
    pub(crate) temp_count: usize,
    pub(crate) label_counter: usize,
    pub(crate) loop_counter: u32,
    pub(crate) frames: Vec<ControlFrame>,
    pub(crate) boxed_locals: HashSet<LocalId>,
    pub(crate) capture_locals: HashSet<LocalId>,
    pub(crate) needs_ctrl: bool,
    pub(crate) needs_ctrl_loop: bool,
    pub(crate) current_class: Option<ClassId>,
    /// Class whose constructor is currently being emitted, if any.
    pub(crate) current_constructor: Option<ClassId>,
    pub(crate) current_is_static: bool,
    pub(crate) current_is_async: bool,
    pub(crate) current_is_async_sm: bool,
    pub(crate) current_is_async_gen: bool,
    pub(crate) current_is_generator: bool,
    pub(crate) current_is_effect_frame: bool,
    /// Whether the current effect frame is a user-visible generator whose
    /// suspensions can be either user yields or pending effect operations.
    pub(crate) current_is_effect_generator: bool,
    /// Enclosing algebraic-effect handler currently being emitted.
    pub(crate) current_effect_handler: Option<EffectHandlerContext>,
    pub(crate) effect_driver_error_label: Option<String>,
    /// Whether the current driver's handler-error label is referenced by a
    /// generated `goto` (and therefore needs a definition).
    pub(crate) effect_driver_error_used: bool,
    /// Driver helpers generated while emitting the enclosing function.
    pub(crate) effect_helpers: String,
    pub(crate) effect_helper_counter: u32,
    pub(crate) effect_driver_depth: u32,
    pub(crate) finally_depth: usize,
    /// Error target for the currently emitted `finally` body. Pending errors
    /// raised there must be captured here before reaching an enclosing try so
    /// they can override (or, for disposal, be chained with) a saved error.
    pub(crate) finally_error_target: Option<FinallyErrorTarget>,
    pub(crate) generator_states: usize,
    pub(crate) async_states: usize,
    pub(crate) self_override: Option<String>,
    pub(crate) class_type_ids: HashMap<ClassId, u32>,
    pub(crate) enum_type_ids: HashMap<EnumId, u32>,
    pub(crate) interface_ids: Vec<(SymbolId, u32)>,
    pub(crate) type_descs: Vec<TypeDescEntry>,
    pub(crate) next_type_id: u32,
    pub(crate) func_roles: HashMap<FuncId, FuncRole>,
    pub(crate) fast_functions: HashMap<FuncId, fast::FastFunction>,
    pub(crate) plan: BackendPlan,
}

/// Emits the complete C11 translation unit selected for `program`.
///
/// This is the same standalone-or-runtime selection used by
/// `compile_program_to_binary`: self-contained programs get the standalone
/// translation unit and everything else gets the runtime-backed one, so C
/// inspected from this function matches what the binary path compiles.
pub fn emit_program(program: &CoreProgram) -> String {
    match try_emit_standalone(program) {
        Some(unit) => unit.source,
        None => CEmitter::new(program).run(),
    }
}

/// Emits the runtime-backed C11 translation unit unconditionally.
///
/// Tooling and tests that specifically inspect the runtime ABI use this
/// instead of [`emit_program`], which may select the standalone backend.
pub fn emit_runtime_program(program: &CoreProgram) -> String {
    CEmitter::new(program).run()
}

/// Emits only user code, linked against the separate runtime archives.
pub(crate) fn emit_user_program(program: &CoreProgram) -> String {
    let mut output = String::from(
        "/* Generated by tsp-backend-c. Do not edit by hand. */\n\n#include \"tsp_runtime.h\"\n",
    );
    output.push_str(&CEmitter::new(program).run_generated());
    output
}

impl<'a> CEmitter<'a> {
    fn new(program: &'a CoreProgram) -> Self {
        let mut emitter = Self {
            program,
            out: String::new(),
            indent: 1,
            locals: 0,
            temp_base: 1,
            temp_count: 0,
            label_counter: 0,
            loop_counter: 0,
            frames: Vec::new(),
            boxed_locals: HashSet::new(),
            capture_locals: HashSet::new(),
            needs_ctrl: false,
            needs_ctrl_loop: false,
            current_class: None,
            current_constructor: None,
            current_is_static: false,
            current_is_async: false,
            current_is_async_sm: false,
            current_is_async_gen: false,
            current_is_generator: false,
            current_is_effect_frame: false,
            current_is_effect_generator: false,
            current_effect_handler: None,
            effect_driver_error_label: None,
            effect_driver_error_used: false,
            effect_helpers: String::new(),
            effect_helper_counter: 0,
            effect_driver_depth: 0,
            finally_depth: 0,
            finally_error_target: None,
            generator_states: 0,
            async_states: 0,
            self_override: None,
            class_type_ids: HashMap::new(),
            enum_type_ids: HashMap::new(),
            interface_ids: Vec::new(),
            type_descs: Vec::new(),
            next_type_id: 1,
            func_roles: HashMap::new(),
            fast_functions: HashMap::new(),
            plan: program.backend_plan(),
        };
        emitter.assign_type_ids();
        emitter.assign_interface_ids();
        emitter.classify_functions();
        emitter.fast_functions = fast::analyse(program);
        emitter
    }

    fn classify_functions(&mut self) {
        for class in &self.program.classes {
            for &ctor in &class.constructors {
                self.func_roles
                    .insert(ctor, FuncRole::Constructor(class.id));
            }
            for method in &class.methods {
                let role = if method.is_static {
                    FuncRole::StaticMethod(class.id)
                } else {
                    FuncRole::Method(class.id)
                };
                self.func_roles.insert(method.func, role);
            }
            for method in &class.default_methods {
                let role = if method.is_static {
                    FuncRole::StaticMethod(class.id)
                } else {
                    FuncRole::Method(class.id)
                };
                self.func_roles.entry(method.func).or_insert(role);
            }
        }
    }

    pub(crate) fn role_of(&self, func: &CoreFunction) -> FuncRole {
        if let Some(role) = self.func_roles.get(&func.id) {
            return *role;
        }
        if self.plan.closure_functions.contains(&func.id) || !func.captures.is_empty() {
            FuncRole::Closure
        } else {
            FuncRole::Plain
        }
    }

    pub(crate) fn function_by_id(&self, id: FuncId) -> Option<&CoreFunction> {
        self.program.function(id)
    }

    pub(crate) fn func_c_name(&self, id: FuncId) -> String {
        match self.function_by_id(id) {
            Some(func) => format!("tsp_fn_{}_{}", func.id.0, c_ident(&func.mangled_name)),
            None => format!("tsp_fn_{}", id.0),
        }
    }

    fn run(self) -> String {
        let generated = self.run_generated();
        let mut code = String::new();
        code.push_str("/* Generated by tsp-backend-c. Do not edit by hand. */\n\n");
        code.push_str(
            "#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)\n\
#define _POSIX_C_SOURCE 200809L\n\
#endif\n\n",
        );
        code.push_str(&runtime_bundle());
        code.push_str(&generated);
        code
    }

    fn run_generated(mut self) -> String {
        let mut functions_code = String::new();

        let functions = self.program.functions.clone();
        for func in &functions {
            if func.is_macro {
                continue;
            }
            let code = decl::emit_function(&mut self, func);
            functions_code.push_str(&code);
            functions_code.push('\n');
        }

        let classes = self.program.classes.clone();
        for class in &classes {
            let code = decl::emit_class_init(&mut self, class);
            functions_code.push_str(&code);
            functions_code.push('\n');
            let initializers = self
                .plan
                .class(class.id)
                .map(|plan| plan.static_initializers.clone())
                .unwrap_or_default();
            for (ordinal, initializer) in initializers.into_iter().enumerate() {
                let code =
                    decl::emit_class_static_initializer(&mut self, class, ordinal, &initializer);
                functions_code.push_str(&code);
                functions_code.push('\n');
            }
        }

        let modules = self.program.modules.clone();
        for (index, module) in modules.iter().enumerate() {
            let code = decl::emit_module_init(&mut self, module, index);
            functions_code.push_str(&code);
            functions_code.push('\n');
        }

        let forward_decls = decl::emit_forward_declarations(&self);
        let metadata = types::emit_metadata(&mut self);
        let main_code = decl::emit_main(&self);

        let mut code = String::new();
        code.push_str("\n/* ---- generated forward declarations ---- */\n");
        code.push_str(&forward_decls);
        code.push_str("\n/* ---- generated metadata ---- */\n");
        code.push_str(&metadata);
        code.push_str("\n/* ---- generated functions ---- */\n");
        code.push_str(&functions_code);
        code.push_str("\n/* ---- program entry ---- */\n");
        code.push_str(&main_code);
        code
    }

    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    pub(crate) fn alloc_temp(&mut self) -> usize {
        let slot = self.temp_base + self.temp_count;
        self.temp_count += 1;
        slot
    }

    pub(crate) fn alloc_temps(&mut self, count: usize) -> usize {
        let base = self.temp_base + self.temp_count;
        self.temp_count += count;
        base
    }

    pub(crate) fn local_get_expr(&self, local: LocalId) -> String {
        let slot = format!("slots[{}]", local.0);
        if self.boxed_locals.contains(&local) {
            format!("tsp_box_get({slot})")
        } else {
            slot
        }
    }

    pub(crate) fn current_self_expr(&self) -> String {
        self.self_override
            .clone()
            .unwrap_or_else(|| "self".to_string())
    }

    pub(crate) fn ctrl_var(&self) -> &'static str {
        if self.current_is_async_gen {
            "async_gen->ctrl"
        } else if self.current_is_generator {
            "generator->ctrl"
        } else if self.current_is_async_sm {
            "async_frame->ctrl"
        } else {
            "tsp_ctrl"
        }
    }

    pub(crate) fn ctrl_loop_var(&self) -> &'static str {
        if self.current_is_async_gen {
            "async_gen->ctrl_loop"
        } else if self.current_is_generator {
            "generator->ctrl_loop"
        } else if self.current_is_async_sm {
            "async_frame->ctrl_loop"
        } else {
            "tsp_ctrl_loop"
        }
    }

    pub(crate) fn fresh_label(&mut self, prefix: &str) -> String {
        let id = self.label_counter;
        self.label_counter += 1;
        format!("tsp_{prefix}_{id}")
    }

    pub(crate) fn capture_output(&mut self, action: impl FnOnce(&mut Self)) -> String {
        let saved = std::mem::take(&mut self.out);
        action(self);
        std::mem::replace(&mut self.out, saved)
    }

    pub(crate) fn begin_function(
        &mut self,
        locals: usize,
        boxed_locals: HashSet<LocalId>,
        capture_locals: HashSet<LocalId>,
        role: FuncRole,
        self_override: Option<String>,
    ) {
        self.out.clear();
        self.indent = 1;
        self.locals = locals;
        self.temp_base = locals + 1;
        self.temp_count = 0;
        self.label_counter = 0;
        self.loop_counter = 0;
        self.frames.clear();
        self.boxed_locals = boxed_locals;
        self.capture_locals = capture_locals;
        self.needs_ctrl = false;
        self.needs_ctrl_loop = false;
        self.self_override = self_override;
        self.current_class = match role {
            FuncRole::Method(class)
            | FuncRole::Constructor(class)
            | FuncRole::StaticMethod(class) => Some(class),
            _ => None,
        };
        self.current_constructor = match role {
            FuncRole::Constructor(class) => Some(class),
            _ => None,
        };
        self.current_is_static = matches!(role, FuncRole::StaticMethod(_));
        self.current_is_async = false;
        self.current_is_async_sm = false;
        self.current_is_async_gen = false;
        self.current_is_generator = false;
        self.current_is_effect_frame = false;
        self.current_is_effect_generator = false;
        self.current_effect_handler = None;
        self.effect_driver_error_label = None;
        self.effect_driver_error_used = false;
        self.effect_driver_depth = 0;
        self.finally_depth = 0;
        self.finally_error_target = None;
        self.generator_states = 0;
        self.async_states = 0;
    }

    pub(crate) fn finish_function(&mut self, name: &str) -> String {
        let total = self.temp_base + self.temp_count;
        let body = std::mem::take(&mut self.out);
        let mut code = String::new();
        code.push_str(&format!(
            "TspValue {name}(TspValue self, TspValue closure, uint32_t argc, TspValue *args) {{\n"
        ));
        code.push_str("  (void)self;\n");
        code.push_str("  (void)closure;\n");
        code.push_str("  (void)argc;\n");
        code.push_str("  (void)args;\n");
        code.push_str(&format!("  TspValue slots[{total}];\n"));
        code.push_str(&format!(
            "  for (size_t i = 0; i < {total}; i++) {{\n    slots[i] = tsp_undefined();\n  }}\n"
        ));
        code.push_str("  TspRootFrame root_frame;\n");
        code.push_str(&format!(
            "  tsp_gc_push_roots(&root_frame, slots, {total});\n"
        ));
        if self.needs_ctrl {
            code.push_str("  int tsp_ctrl = 0;\n");
            code.push_str("  (void)tsp_ctrl;\n");
        }
        if self.needs_ctrl_loop {
            code.push_str("  uint32_t tsp_ctrl_loop = 0;\n");
            code.push_str("  (void)tsp_ctrl_loop;\n");
        }
        if self.current_is_async {
            code.push_str("  TspValue tsp_return_value = tsp_undefined();\n");
            code.push_str("  (void)tsp_return_value;\n");
        }
        code.push_str(&body);
        if self.current_is_async {
            code.push_str("  tsp_return_value = tsp_async_return(tsp_undefined());\n");
            code.push_str("  tsp_gc_pop_roots(&root_frame);\n");
            code.push_str("  return tsp_return_value;\n");
        } else {
            code.push_str("  tsp_gc_pop_roots(&root_frame);\n");
            code.push_str("  return tsp_undefined();\n");
        }
        code.push_str("}\n");
        code
    }
}
