//! Stackless coroutine state-machine emission for non-generator `async`
//! functions and top-level `await` module initializers.
//!
//! Each async function emits two C functions:
//! 1. `tsp_async_step_<id>_<name>(TspAsyncFrame *async_frame, bool *suspended)`:
//!    a resumable `switch (async_frame->state)` state machine whose locals and
//!    temporaries live in `async_frame->slots` (GC-rooted by the runtime while
//!    the task is suspended).
//! 2. `tsp_fn_<id>_<name>(self, closure, argc, args)`:
//!    the callable entry point that evaluates parameters/defaults, allocates
//!    the pending `VmAsyncTask` with its result promise, seeds captured and
//!    parameter slots, and starts it.  Starting runs synchronously up to the
//!    first `await` (or completion) and returns the result promise.

use std::collections::HashSet;

use tsp_ir::{CoreClass, CoreFunction, CoreModule, FunctionFacts, ModuleInitItem, StaticInitItem};

use super::{CEmitter, FuncRole};

pub(crate) fn emit_async_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    let role = emitter.role_of(func);
    let facts = emitter.plan.function(func.id).cloned().unwrap_or_default();
    let locals = facts.locals;
    let boxed = facts.boxed_locals;
    let capture_locals: HashSet<_> = func.captures.iter().map(|capture| capture.local).collect();

    let fn_name = emitter.func_c_name(func.id);
    let step_name = format!("tsp_async_step_{fn_name}");

    // 1. Emit the resumable step function first so the wrapper knows its
    //    exact persistent slot count.
    emitter.begin_function(
        locals,
        boxed.clone(),
        capture_locals.clone(),
        role,
        Some("async_frame->self".to_string()),
    );
    emitter.current_is_async_sm = true;
    emitter.async_states = 1;
    if let Some(receiver) = func.lexical_receiver {
        emitter.current_class = Some(receiver.class);
        emitter.current_is_static = receiver.is_static;
    }
    if let FuncRole::Constructor(class) = role {
        if !func.calls_super {
            emitter.emit_constructor_implicit_init(class);
        }
    }
    for stmt in &func.body {
        emitter.emit_stmt(stmt);
    }

    let step_total_slots = emitter.temp_base + emitter.temp_count;
    let state_count = emitter.async_states;
    let step_body = std::mem::take(&mut emitter.out);
    let step_code =
        emitter.build_async_step_function(&step_name, state_count, step_total_slots, &step_body);

    // 2. Emit the entry wrapper.  Captures/params are evaluated into rooted
    //    wrapper slots, then copied into the task's persistent slot vector.
    emitter.begin_function(locals, boxed, capture_locals, role, None);
    let self_expr = if let Some(receiver) = func.lexical_receiver {
        let recv_slot = emitter.alloc_temp();
        emitter.line(&format!(
            "slots[{recv_slot}] = tsp_closure_capture(closure, {});",
            func.captures.len()
        ));
        emitter.self_override = Some(format!("slots[{recv_slot}]"));
        emitter.current_class = Some(receiver.class);
        emitter.current_is_static = receiver.is_static;
        format!("slots[{recv_slot}]")
    } else {
        "self".to_string()
    };
    // Parameter default expressions may raise; pending jumps in the wrapper
    // must produce a rejected Promise rather than returning undefined.
    emitter.current_is_async = true;

    for (index, capture) in func.captures.iter().enumerate() {
        emitter.line(&format!(
            "if (closure.tag == TSP_VAL_OBJ) {{ slots[{}] = tsp_closure_capture(closure, {index}); }}",
            capture.local.0
        ));
    }
    emitter.emit_parameter_bindings(func);
    emitter.line("if (tsp_error_pending()) {");
    emitter.indent += 1;
    emitter.line("tsp_return_value = tsp_async_return(tsp_undefined());");
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_return_value;");
    emitter.indent -= 1;
    emitter.line("}");

    let task_slot = emitter.alloc_temp();
    emitter.line(&format!(
        "slots[{task_slot}] = tsp_async_new({step_name}, {step_total_slots}u, {self_expr});"
    ));
    emitter.line("{");
    emitter.indent += 1;
    for capture in &func.captures {
        let slot = capture.local.0;
        emitter.line(&format!(
            "tsp_async_set_slot(slots[{task_slot}], {slot}u, slots[{slot}]);"
        ));
    }
    for param in &func.params {
        let slot = param.local.0;
        emitter.line(&format!(
            "tsp_async_set_slot(slots[{task_slot}], {slot}u, slots[{slot}]);"
        ));
    }
    emitter.indent -= 1;
    emitter.line("}");
    emitter.line(&format!(
        "tsp_return_value = tsp_async_start(slots[{task_slot}]);"
    ));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_return_value;");

    let wrapper_code = emitter.finish_function(&fn_name);
    format!("{step_code}{wrapper_code}")
}

/// Emits a module initializer containing top-level `await` as a stackless
/// coroutine.  `tsp_init_module_<index>` returns the task's result promise.
pub(crate) fn emit_async_module_init(
    emitter: &mut CEmitter,
    module: &CoreModule,
    index: usize,
) -> String {
    let plan = emitter.plan.module(index).cloned().unwrap_or_default();
    let step_name = format!("tsp_async_step_module_{index}");

    emitter.begin_function(
        plan.facts.locals,
        plan.facts.boxed_locals.clone(),
        HashSet::new(),
        FuncRole::Plain,
        Some("async_frame->self".to_string()),
    );
    emitter.current_is_async_sm = true;
    emitter.async_states = 1;
    for item in plan.init_items {
        match item {
            ModuleInitItem::Global { global, .. } => {
                let Some(global) = emitter.program.global(global) else {
                    continue;
                };
                let Some(init) = &global.init else { continue };
                let temp = emitter.alloc_temp();
                emitter.emit_expr(init, temp);
                emitter.line(&format!("tsp_globals[{}] = slots[{temp}];", global.id.0));
            }
            ModuleInitItem::Class {
                class_id, ordinal, ..
            } => {
                let static_has_await = emitter
                    .plan
                    .class(class_id)
                    .and_then(|class| class.static_initializer_facts.get(ordinal))
                    .is_some_and(|facts| facts.contains_await);
                if static_has_await {
                    let temp = emitter.alloc_temp();
                    emitter.line(&format!(
                        "slots[{temp}] = tsp_init_class_{}_static_{}(tsp_class_values[{}], tsp_undefined(), 0, NULL);",
                        class_id.0, ordinal, class_id.0
                    ));
                    emitter.emit_await_slot(temp);
                } else {
                    emitter.line(&format!(
                        "tsp_init_class_{}_static_{}(tsp_class_values[{}], tsp_undefined(), 0, NULL);",
                        class_id.0, ordinal, class_id.0
                    ));
                }
            }
            ModuleInitItem::Stmt { stmt, .. } => emitter.emit_stmt(stmt.as_ref()),
        }
    }
    let _ = module;

    let step_total_slots = emitter.temp_base + emitter.temp_count;
    let state_count = emitter.async_states;
    let step_body = std::mem::take(&mut emitter.out);
    let step_code =
        emitter.build_async_step_function(&step_name, state_count, step_total_slots, &step_body);

    emitter.begin_function(
        plan.facts.locals,
        plan.facts.boxed_locals,
        HashSet::new(),
        FuncRole::Plain,
        None,
    );
    emitter.current_is_async = true;
    let task_slot = emitter.alloc_temp();
    emitter.line(&format!(
        "slots[{task_slot}] = tsp_async_new({step_name}, {step_total_slots}u, self);"
    ));
    emitter.line(&format!(
        "tsp_return_value = tsp_async_start(slots[{task_slot}]);"
    ));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_return_value;");
    let wrapper_code = emitter.finish_function(&format!("tsp_init_module_{index}"));
    format!("{step_code}{wrapper_code}")
}

/// Emits a static field initializer or static block containing `await` as a
/// stackless coroutine.  `tsp_init_class_<id>_static_<ordinal>` returns the
/// task's result promise, which the owning async module initializer awaits.
pub(crate) fn emit_async_class_static_initializer(
    emitter: &mut CEmitter,
    class: &CoreClass,
    ordinal: usize,
    initializer: &StaticInitItem,
    facts: &FunctionFacts,
) -> String {
    let step_name = format!("tsp_async_step_class_{}_static_{ordinal}", class.id.0);
    let role = FuncRole::StaticMethod(class.id);
    emitter.begin_function(
        facts.locals,
        facts.boxed_locals.clone(),
        HashSet::new(),
        role,
        Some("async_frame->self".to_string()),
    );
    emitter.current_is_async_sm = true;
    emitter.async_states = 1;
    match initializer {
        StaticInitItem::Field { index, default, .. } => {
            let temp = emitter.alloc_temp();
            emitter.emit_expr(default, temp);
            emitter.line(&format!(
                "tsp_static_set(tsp_class_meta_{}.type_id, {index}u, slots[{temp}]);",
                class.id.0
            ));
        }
        StaticInitItem::Block { stmts, .. } => {
            for stmt in stmts {
                emitter.emit_stmt(stmt);
            }
        }
    }
    let step_total_slots = emitter.temp_base + emitter.temp_count;
    let state_count = emitter.async_states;
    let step_body = std::mem::take(&mut emitter.out);
    let step_code =
        emitter.build_async_step_function(&step_name, state_count, step_total_slots, &step_body);

    emitter.begin_function(
        facts.locals,
        facts.boxed_locals.clone(),
        HashSet::new(),
        role,
        None,
    );
    emitter.current_is_async = true;
    let task_slot = emitter.alloc_temp();
    emitter.line(&format!(
        "slots[{task_slot}] = tsp_async_new({step_name}, {step_total_slots}u, tsp_class_values[{}]);",
        class.id.0
    ));
    emitter.line(&format!(
        "tsp_return_value = tsp_async_start(slots[{task_slot}]);"
    ));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_return_value;");
    let wrapper_code =
        emitter.finish_function(&format!("tsp_init_class_{}_static_{ordinal}", class.id.0));
    format!("{step_code}{wrapper_code}")
}

impl CEmitter<'_> {
    /// Suspends the current async state machine on the value in `slot` and
    /// resumes with the settled value (or raises the rejection reason) in the
    /// same slot.
    pub(crate) fn emit_await_slot(&mut self, slot: usize) {
        if self.current_is_async_gen {
            self.emit_async_gen_await_slot(slot);
            return;
        }
        let state = self.async_states;
        self.async_states += 1;
        self.line(&format!("async_frame->state = {state};"));
        self.line(&format!("tsp_async_suspend(async_frame, slots[{slot}]);"));
        self.line("*suspended = true;");
        self.line("return tsp_undefined();");
        self.line(&format!("tsp_async_state_{state}: ;"));
        self.line("if (async_frame->awaited_rejected) {");
        self.indent += 1;
        self.line("tsp_raise(async_frame->awaited_value);");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.line(&format!("slots[{slot}] = async_frame->awaited_value;"));
        self.indent -= 1;
        self.line("}");
    }

    fn build_async_step_function(
        &self,
        step_name: &str,
        state_count: usize,
        _slot_count: usize,
        step_body: &str,
    ) -> String {
        let mut step_code = String::new();
        step_code.push_str(&format!(
            "static TspValue {step_name}(TspAsyncFrame *async_frame, bool *suspended) {{\n"
        ));
        step_code.push_str("  TspValue *slots = async_frame->slots;\n");
        step_code.push_str("  (void)slots;\n");
        step_code.push_str("  (void)suspended;\n");
        step_code.push_str("  TspResult tsp_try_res;\n");
        step_code.push_str("  (void)tsp_try_res;\n");
        step_code.push_str("  switch (async_frame->state) {\n");
        for state in 0..state_count {
            step_code.push_str(&format!(
                "    case {state}: goto tsp_async_state_{state};\n"
            ));
        }
        step_code.push_str("    default:\n");
        step_code.push_str("      *suspended = false;\n");
        step_code.push_str("      return tsp_undefined();\n");
        step_code.push_str("  }\n");
        step_code.push_str("tsp_async_state_0: ;\n");
        step_code.push_str(step_body);
        step_code.push_str("  async_frame->state = -1;\n");
        step_code.push_str("  *suspended = false;\n");
        step_code.push_str("  return tsp_undefined();\n");
        step_code.push_str("}\n\n");
        step_code
    }

    pub(crate) fn emit_parameter_bindings(&mut self, func: &CoreFunction) {
        for (index, param) in func.params.iter().enumerate() {
            let local = param.local.0;
            let index = index as u32;
            if param.is_rest {
                self.line(&format!("if (argc > {index}u) {{"));
                self.indent += 1;
                self.line(&format!(
                    "slots[{local}] = tsp_array_new(argc - {index}u, args + {index});"
                ));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.line(&format!("slots[{local}] = tsp_array_new(0, NULL);"));
                self.indent -= 1;
                self.line("}");
            } else if let Some(default) = &param.default {
                self.line(&format!("if (argc > {index}u) {{"));
                self.indent += 1;
                self.line(&format!("slots[{local}] = args[{index}];"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let temp = self.alloc_temp();
                self.emit_expr(default, temp);
                self.line(&format!("slots[{local}] = slots[{temp}];"));
                self.indent -= 1;
                self.line("}");
            } else {
                self.line(&format!(
                    "slots[{local}] = argc > {index}u ? args[{index}] : tsp_undefined();"
                ));
            }
            if self.boxed_locals.contains(&param.local) {
                self.line(&format!("slots[{local}] = tsp_box_new(slots[{local}]);"));
            }
        }
    }
}
