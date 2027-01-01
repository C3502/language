//! Stackless coroutine emission for `async function*`.
//!
//! Each function emits a lazy entry wrapper plus a resumable C state machine.
//! The wrapper stores parameters/captures in the generator and returns it
//! without entering the body.  The step machine distinguishes completion,
//! `yield`, and `await`; the runtime owns the FIFO request queue and drives
//! it from completion microtasks.

use std::collections::HashSet;

use tsp_ir::{CoreExpr, CoreFunction};

use super::state_machine::FrameKind;
use super::{CEmitter, FuncRole};

pub(crate) fn emit_async_generator_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    let role = emitter.role_of(func);
    let facts = emitter.plan.function(func.id).cloned().unwrap_or_default();
    let locals = facts.locals;
    let boxed = facts.boxed_locals;
    let capture_locals: HashSet<_> = func.captures.iter().map(|capture| capture.local).collect();

    let fn_name = emitter.func_c_name(func.id);
    let step_name = format!("tsp_async_gen_step_{fn_name}");

    emitter.begin_function(
        locals,
        boxed.clone(),
        capture_locals.clone(),
        role,
        Some("async_gen->self".to_string()),
    );
    emitter.current_is_async_gen = true;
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
    let mut capability_bindings = Vec::new();
    for stmt in &func.body {
        if let Some(binding) = super::capability_prologue(stmt) {
            capability_bindings.push(binding);
            continue;
        }
        emitter.emit_stmt(stmt);
    }

    let step_total_slots = emitter.temp_base + emitter.temp_count;
    let state_count = emitter.async_states;
    let step_body = std::mem::take(&mut emitter.out);
    let step_code =
        CEmitter::build_step_function(FrameKind::AsyncGen, &step_name, state_count, &step_body);

    // Lazy entry wrapper. Parameter defaults run at call time, matching
    // JavaScript generator semantics, while the body itself only starts on
    // the first queued `next()`.
    emitter.begin_function(locals, boxed, capture_locals, role, None);
    let self_expr = emitter.emit_lexical_receiver(func);
    emitter.emit_capture_bindings(func);
    emitter.emit_parameter_bindings(func);
    emitter.emit_pending_jump();
    let gen_slot = emitter.emit_frame_setup(
        FrameKind::AsyncGen,
        func,
        &step_name,
        step_total_slots,
        &self_expr,
        &capability_bindings,
    );
    emitter.line(&format!("TspValue tsp_async_gen_ret = slots[{gen_slot}];"));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_async_gen_ret;");

    let wrapper_code = emitter.finish_function(&fn_name);
    format!("{step_code}{wrapper_code}")
}

impl CEmitter<'_> {
    pub(crate) fn emit_async_gen_await_slot(&mut self, slot: usize) {
        let state = self.async_states;
        self.async_states += 1;
        self.line(&format!("async_gen->state = {state};"));
        self.line(&format!(
            "tsp_async_gen_suspend_await(async_gen, slots[{slot}]);"
        ));
        self.line("*status = TSP_ASYNC_GEN_AWAIT;");
        self.line("return tsp_undefined();");
        self.line(&format!("tsp_async_gen_state_{state}: ;"));
        self.line("if (async_gen->awaited_rejected) {");
        self.indent += 1;
        self.line("tsp_raise(async_gen->awaited_value);");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.line(&format!("slots[{slot}] = async_gen->awaited_value;"));
        self.indent -= 1;
        self.line("}");
    }

    pub(crate) fn emit_async_gen_yield(
        &mut self,
        delegate: bool,
        value: Option<&CoreExpr>,
        dest: usize,
    ) {
        if delegate {
            self.emit_async_gen_yield_delegate(value, dest);
        } else {
            self.emit_async_gen_yield_single(value, dest);
        }
    }

    fn emit_async_gen_yield_single(&mut self, value: Option<&CoreExpr>, dest: usize) {
        let value_slot = self.alloc_temp();
        match value {
            Some(expr) => self.emit_expr(expr, value_slot),
            None => self.line(&format!("slots[{value_slot}] = tsp_undefined();")),
        }
        // AsyncGeneratorYield awaits its operand (including plain values and
        // promises) before exposing it to the consumer.
        self.emit_async_gen_await_slot(value_slot);
        let state = self.async_states;
        self.async_states += 1;
        self.line(&format!("async_gen->state = {state};"));
        self.line("*status = TSP_ASYNC_GEN_YIELD;");
        self.line(&format!("return slots[{value_slot}];"));
        self.line(&format!("tsp_async_gen_state_{state}: ;"));
        self.line("if (async_gen->dispose_requested) {");
        self.indent += 1;
        self.emit_async_gen_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{dest}] = tsp_undefined();"));
    }

    fn emit_async_gen_yield_delegate(&mut self, value: Option<&CoreExpr>, dest: usize) {
        let Some(expr) = value else {
            self.line("tsp_trap(\"yield* requires an iterable operand\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        };
        let iterable_slot = self.alloc_temp();
        let iter_slot = self.alloc_temp();
        let step_slot = self.alloc_temp();
        let value_slot = self.alloc_temp();
        let dispose_slot = self.alloc_temp();
        let loop_label = self.fresh_label("async_gen_delegate_loop");
        let done_label = self.fresh_label("async_gen_delegate_done");

        self.emit_expr(expr, iterable_slot);
        self.line(&format!(
            "slots[{iter_slot}] = tsp_call_method(slots[{iterable_slot}], \"iterator\", 0u, NULL);"
        ));
        self.emit_pending_jump();

        self.line(&format!("{loop_label}: ;"));
        self.line(&format!(
            "slots[{step_slot}] = tsp_call_method(slots[{iter_slot}], \"next\", 0u, NULL);"
        ));
        self.emit_pending_jump();
        // Child next results are always adopted through the non-blocking await
        // boundary so both async iterators and mixed Promise-returning
        // iterators work without blocking the native stack.
        self.emit_async_gen_await_slot(step_slot);
        self.line(&format!(
            "if (tsp_enum_tag(slots[{step_slot}]).as.i == 1) {{"
        ));
        self.indent += 1;
        self.line(&format!(
            "slots[{dest}] = tsp_enum_field(slots[{step_slot}], 0u);"
        ));
        self.emit_async_gen_await_slot(dest);
        self.line(&format!("slots[{iter_slot}] = tsp_undefined();"));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");

        self.line(&format!(
            "slots[{value_slot}] = tsp_enum_field(slots[{step_slot}], 0u);"
        ));
        self.emit_async_gen_await_slot(value_slot);
        let state = self.async_states;
        self.async_states += 1;
        self.line(&format!("async_gen->state = {state};"));
        self.line("*status = TSP_ASYNC_GEN_YIELD;");
        self.line(&format!("return slots[{value_slot}];"));
        self.line(&format!("tsp_async_gen_state_{state}: ;"));
        self.line("if (async_gen->dispose_requested) {");
        self.indent += 1;
        self.line(&format!(
            "slots[{dispose_slot}] = tsp_call_method(slots[{iter_slot}], \"__tsp_dispose_if_present\", 0u, NULL);"
        ));
        self.emit_pending_jump();
        self.emit_async_gen_await_slot(dispose_slot);
        self.line(&format!("slots[{iter_slot}] = tsp_undefined();"));
        self.emit_async_gen_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line(&format!("goto {loop_label};"));
        self.line(&format!("{done_label}: ;"));
    }

    fn emit_async_gen_dispose_jump(&mut self) {
        self.emit_dispose_jump(FrameKind::AsyncGen);
    }
}
