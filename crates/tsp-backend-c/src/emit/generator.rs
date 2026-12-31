//! Generator state-machine emission for C11.
//!
//! Each `function*` [`CoreFunction`] emits two C functions:
//! 1. `tsp_gen_step_<id>_<name>(TspGenerator *generator, bool *done)`:
//!    a resumable `switch (generator->state)` state machine whose locals and
//!    temporaries live in `generator->slots` (GC-rooted by `tsp_generator_next`
//!    and `tsp_generator_dispose`).
//! 2. `tsp_fn_<id>_<name>(self, closure, argc, args)`:
//!    the callable entry point that evaluates parameters/defaults, allocates
//!    the `Created`-state `TspGenerator`, seeds its captured/parameter slots,
//!    and returns it lazily without running the body.

use std::collections::HashSet;

use tsp_ir::{CoreExpr, CoreFunction};

use super::{CEmitter, ControlFrame};

pub(crate) fn emit_generator_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    let role = emitter.role_of(func);
    let facts = emitter.plan.function(func.id).cloned().unwrap_or_default();
    let locals = facts.locals;
    let boxed = facts.boxed_locals;
    let capture_locals: HashSet<_> = func.captures.iter().map(|capture| capture.local).collect();

    let fn_name = emitter.func_c_name(func.id);
    let step_name = format!("tsp_gen_step_{fn_name}");

    // 1. Emit the resumable state-machine step function first so we know its
    //    exact persistent slot count (`step_total_slots`).
    emitter.begin_function(
        locals,
        boxed.clone(),
        capture_locals.clone(),
        role,
        Some("generator->self".to_string()),
    );
    emitter.current_is_generator = true;
    emitter.generator_states = 1;

    let mut capability_bindings = Vec::new();
    for stmt in &func.body {
        if let Some(binding) = super::capability_prologue(stmt) {
            capability_bindings.push(binding);
            continue;
        }
        emitter.emit_stmt(stmt);
    }

    let step_total_slots = emitter.temp_base + emitter.temp_count;
    let state_count = emitter.generator_states;
    let step_body = std::mem::take(&mut emitter.out);

    let mut step_code = String::new();
    step_code.push_str(&format!(
        "static TspValue {step_name}(TspGenerator *generator, bool *done) {{\n"
    ));
    step_code.push_str("  TspValue *slots = generator->slots;\n");
    step_code.push_str("  (void)slots;\n");
    step_code.push_str("  TspResult tsp_try_res;\n");
    step_code.push_str("  (void)tsp_try_res;\n");
    step_code.push_str("  switch (generator->state) {\n");
    for state in 0..state_count {
        step_code.push_str(&format!("    case {state}: goto tsp_gen_state_{state};\n"));
    }
    step_code.push_str("    default:\n");
    step_code.push_str("      *done = true;\n");
    step_code.push_str("      return tsp_undefined();\n");
    step_code.push_str("  }\n");
    step_code.push_str("tsp_gen_state_0: ;\n");
    step_code.push_str(&step_body);
    step_code.push_str("  generator->state = -1;\n");
    step_code.push_str("  *done = true;\n");
    step_code.push_str("  return tsp_undefined();\n");
    step_code.push_str("}\n\n");

    // 2. Emit the lazy entry wrapper that allocates the generator object and
    //    transfers captures and evaluated arguments into `generator->slots`.
    emitter.begin_function(locals, boxed, capture_locals, role, None);
    for (index, capture) in func.captures.iter().enumerate() {
        emitter.line(&format!(
            "if (closure.tag == TSP_VAL_OBJ) {{ slots[{}] = tsp_closure_capture(closure, {index}); }}",
            capture.local.0
        ));
    }
    for (index, param) in func.params.iter().enumerate() {
        let local = param.local.0;
        let index = index as u32;
        if param.is_rest {
            emitter.line(&format!("if (argc > {index}u) {{"));
            emitter.indent += 1;
            emitter.line(&format!(
                "slots[{local}] = tsp_array_new(argc - {index}u, args + {index});"
            ));
            emitter.indent -= 1;
            emitter.line("} else {");
            emitter.indent += 1;
            emitter.line(&format!("slots[{local}] = tsp_array_new(0, NULL);"));
            emitter.indent -= 1;
            emitter.line("}");
        } else if let Some(default) = &param.default {
            emitter.line(&format!("if (argc > {index}u) {{"));
            emitter.indent += 1;
            emitter.line(&format!("slots[{local}] = args[{index}];"));
            emitter.indent -= 1;
            emitter.line("} else {");
            emitter.indent += 1;
            let temp = emitter.alloc_temp();
            emitter.emit_expr(default, temp);
            emitter.line(&format!("slots[{local}] = slots[{temp}];"));
            emitter.indent -= 1;
            emitter.line("}");
        } else {
            emitter.line(&format!(
                "slots[{local}] = argc > {index}u ? args[{index}] : tsp_undefined();"
            ));
        }
        if emitter.boxed_locals.contains(&param.local) {
            emitter.line(&format!("slots[{local}] = tsp_box_new(slots[{local}]);"));
        }
    }

    let gen_slot = emitter.alloc_temp();
    emitter.line(&format!(
        "slots[{gen_slot}] = tsp_generator_new({step_name}, {step_total_slots}u, self);"
    ));
    emitter.line("{");
    emitter.indent += 1;
    for capture in &func.captures {
        let slot = capture.local.0;
        emitter.line(&format!(
            "tsp_generator_set_slot(slots[{gen_slot}], {slot}u, slots[{slot}]);"
        ));
    }
    for param in &func.params {
        let slot = param.local.0;
        emitter.line(&format!(
            "tsp_generator_set_slot(slots[{gen_slot}], {slot}u, slots[{slot}]);"
        ));
    }
    for (local, key) in &capability_bindings {
        emitter.line(&format!(
            "slots[{}] = tsp_cap_get({});",
            local.0,
            super::c_string_literal(&key.runtime_key())
        ));
        emitter.emit_pending_jump();
        emitter.line(&format!(
            "tsp_generator_set_slot(slots[{gen_slot}], {}u, slots[{}]);",
            local.0, local.0
        ));
    }
    emitter.indent -= 1;
    emitter.line("}");
    emitter.line(&format!("TspValue tsp_gen_ret = slots[{gen_slot}];"));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_gen_ret;");

    let wrapper_code = emitter.finish_function(&fn_name);
    format!("{step_code}{wrapper_code}")
}

impl CEmitter<'_> {
    pub(crate) fn emit_yield(&mut self, delegate: bool, value: Option<&CoreExpr>, dest: usize) {
        if self.current_is_async_gen {
            self.emit_async_gen_yield(delegate, value, dest);
            return;
        }
        if !self.current_is_generator {
            self.line("tsp_trap(\"yield outside generator\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        }
        if delegate {
            self.emit_yield_delegate(value, dest);
        } else {
            self.emit_yield_single(value, dest);
        }
    }

    fn emit_yield_single(&mut self, value: Option<&CoreExpr>, dest: usize) {
        let val_slot = self.alloc_temp();
        match value {
            Some(expr) => self.emit_expr(expr, val_slot),
            None => self.line(&format!("slots[{val_slot}] = tsp_undefined();")),
        }
        let state = self.generator_states;
        self.generator_states += 1;
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{val_slot}];"));
        self.line(&format!("tsp_gen_state_{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{dest}] = tsp_undefined();"));
    }

    fn emit_yield_delegate(&mut self, value: Option<&CoreExpr>, dest: usize) {
        let Some(expr) = value else {
            self.line("tsp_trap(\"yield* requires an iterable operand\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        };
        let sub_slot = self.alloc_temp();
        let iter_slot = self.alloc_temp();
        let step_slot = self.alloc_temp();
        let val_slot = self.alloc_temp();
        self.emit_expr(expr, sub_slot);
        self.line(&format!(
            "slots[{iter_slot}] = tsp_call_method(slots[{sub_slot}], \"iterator\", 0u, NULL);"
        ));
        self.emit_pending_jump();

        let state = self.generator_states;
        self.generator_states += 1;
        let loop_label = format!("tsp_gen_delegate_loop_{state}");
        let done_label = format!("tsp_gen_delegate_done_{state}");

        self.line(&format!("{loop_label}: ;"));
        self.line(&format!(
            "slots[{step_slot}] = tsp_call_method(slots[{iter_slot}], \"next\", 0u, NULL);"
        ));
        self.emit_pending_jump();
        self.line(&format!(
            "if (tsp_enum_tag(slots[{step_slot}]).as.i == 1) {{"
        ));
        self.indent += 1;
        self.line(&format!(
            "slots[{dest}] = tsp_enum_field(slots[{step_slot}], 0u);"
        ));
        self.line(&format!("slots[{iter_slot}] = tsp_undefined();"));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");

        self.line(&format!(
            "slots[{val_slot}] = tsp_enum_field(slots[{step_slot}], 0u);"
        ));
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{val_slot}];"));
        self.line(&format!("tsp_gen_state_{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!(
            "(void)tsp_call_method(slots[{iter_slot}], \"__tsp_dispose_if_present\", 0u, NULL);"
        ));
        self.emit_pending_jump();
        self.line(&format!("slots[{iter_slot}] = tsp_undefined();"));
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line(&format!("goto {loop_label};"));
        self.line(&format!("{done_label}: ;"));
    }

    /// Unwinds active `try ... finally` blocks with `ctrl = 4` (DISPOSE) when
    /// a suspended generator is disposed early, or completes immediately if
    /// there is no enclosing `try`.
    pub(crate) fn emit_generator_dispose_jump(&mut self) {
        let try_index =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Try { .. } => Some(index),
                    _ => None,
                });
        let finally_label = try_index.and_then(|try_index| match &mut self.frames[try_index] {
            ControlFrame::Try {
                finally_label,
                ctrl_used,
                ..
            } => {
                *ctrl_used = true;
                Some(finally_label.clone())
            }
            _ => None,
        });
        if let Some(finally_label) = finally_label {
            self.line("generator->ctrl = 4;");
            self.line(&format!("goto {finally_label};"));
        } else {
            self.line("generator->state = -1;");
            self.line("*done = true;");
            self.line("return tsp_undefined();");
        }
    }
}
