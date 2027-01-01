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

use tsp_ir::{CoreExpr, CoreFunction, LocalId};

use super::state_machine::FrameKind;
use super::CEmitter;

pub(crate) fn emit_generator_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    emit_generator_like(emitter, func, FrameKind::Generator)
}

fn emit_generator_like(emitter: &mut CEmitter, func: &CoreFunction, kind: FrameKind) -> String {
    let role = emitter.role_of(func);
    let facts = emitter.plan.function(func.id).cloned().unwrap_or_default();
    let locals = facts.locals;
    let mut boxed = facts.boxed_locals;
    if matches!(
        kind,
        FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator
    ) {
        // Handler drivers and the enclosing frame share lexical variables by
        // copying their slot cells. Boxing every function local makes those
        // cells shareable across heap-backed driver activations while keeping
        // handler-local bindings isolated to their own frame.
        for index in 0..locals {
            boxed.insert(LocalId(index as u32));
        }
    }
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
    emitter.current_is_effect_frame = matches!(
        kind,
        FrameKind::Effect | FrameKind::AsyncEffect | FrameKind::EffectGenerator
    );
    emitter.current_is_effect_generator = matches!(kind, FrameKind::EffectGenerator);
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
    let mut step_body = std::mem::take(&mut emitter.out);
    let slot_count = step_total_slots.to_string();
    step_body = step_body.replace("TSP_EFFECT_SLOT_COUNT", &slot_count);
    emitter.effect_helpers = emitter
        .effect_helpers
        .replace("TSP_EFFECT_SLOT_COUNT", &slot_count);

    let step_code = CEmitter::build_step_function(kind, &step_name, state_count, &step_body);

    // 2. Emit the lazy entry wrapper that allocates the generator object and
    //    transfers captures and evaluated arguments into `generator->slots`.
    emitter.begin_function(locals, boxed, capture_locals, role, None);
    emitter.emit_capture_bindings(func);
    emitter.emit_parameter_bindings(func);
    let gen_slot = emitter.emit_frame_setup(
        kind,
        func,
        &step_name,
        step_total_slots,
        "self",
        &capability_bindings,
    );
    emitter.line(&format!("TspValue tsp_gen_ret = slots[{gen_slot}];"));
    emitter.line("tsp_gc_pop_roots(&root_frame);");
    emitter.line("return tsp_gen_ret;");

    let wrapper_code = emitter.finish_function(&fn_name);
    format!("{step_code}{wrapper_code}")
}

pub(super) fn emit_effect_generator_function(
    emitter: &mut CEmitter,
    func: &CoreFunction,
) -> String {
    emit_generator_like(emitter, func, FrameKind::EffectGenerator)
}

pub(super) fn emit_effect_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    emit_generator_like(
        emitter,
        func,
        if func.is_async {
            FrameKind::AsyncEffect
        } else {
            FrameKind::Effect
        },
    )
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
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{val_slot}];"));
        self.line(&format!("{prefix}{state}: ;"));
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
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        self.line(&format!("{prefix}{state}: ;"));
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
        self.emit_dispose_jump(if self.current_is_effect_frame {
            FrameKind::Effect
        } else {
            FrameKind::Generator
        });
    }
}
