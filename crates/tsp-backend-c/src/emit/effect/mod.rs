//! Algebraic-effect suspension and continuation protocol.
//!
//! Effectful functions and generated handler drivers are heap-backed effect
//! frames. Their slots survive arbitrary nesting across an operation performed
//! by another effect frame, so handler code uses exactly the same suspension
//! machinery as ordinary user code.

use tsp_ir::CoreExpr;
use tsp_sema::ty::TypeId;

use super::{c_string_literal, CEmitter};

mod driver;
mod hof;

impl CEmitter<'_> {
    /// Delegates a call result to a nested effect stepper. User-visible calls
    /// still type-check as ordinary calls; the runtime marker identifies the
    /// internal frame returned by an effectful callee.
    pub(crate) fn emit_effect_call_delegate(&mut self, value: usize) {
        if !self.current_is_effect_frame {
            self.line(&format!("slots[{value}] = tsp_effect_run(slots[{value}]);"));
            self.line("if (tsp_error_pending()) {");
            self.indent += 1;
            self.emit_pending_jump();
            self.indent -= 1;
            self.line("}");
            return;
        }
        // A `return` control marker from an ordinary callee is that callee's
        // completion value. Synthetic handler frames propagate the return to
        // their lexical function instead.
        self.line(&format!("if (tsp_effect_is(slots[{value}])) {{"));
        self.indent += 1;
        self.emit_effect_delegate(value, value, None, false);
        self.indent -= 1;
        self.line("}");
    }

    pub(super) fn emit_perform_effect(
        &mut self,
        effect_id: TypeId,
        operation: &str,
        args: &[CoreExpr],
        dest: usize,
    ) {
        if !self.current_is_generator {
            self.line("tsp_trap(\"effect operation outside effect stepper\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        }
        let base = self.alloc_temps(args.len());
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let args_array = self.alloc_temp();
        self.line(&format!(
            "slots[{args_array}] = tsp_array_new({}u, {});",
            args.len(),
            if args.is_empty() {
                "NULL".to_string()
            } else {
                format!("&slots[{base}]")
            }
        ));
        let pending = self.alloc_temp();
        self.line(&format!(
            "TspValue tsp_pending_fields_{pending}[3] = {{ tsp_int({}), tsp_str_from_cstr({}), slots[{args_array}] }};",
            effect_id.0,
            c_string_literal(operation)
        ));
        self.line(&format!(
            "slots[{pending}] = tsp_tuple_new(3u, tsp_pending_fields_{pending}, false);"
        ));

        let state = self.generator_states;
        self.generator_states += 1;
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        if self.current_is_effect_generator {
            self.line("generator->pending_effect = true;");
        }
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{pending}];"));
        self.line(&format!("{prefix}{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line("if (generator->input_throw) {");
        self.indent += 1;
        self.line("tsp_raise(generator->input);");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{dest}] = generator->input;"));
    }

    /// Steps `frame_slot` to completion, forwarding each suspension to the
    /// current effect frame. `initial` supplies a resume value/throw on the
    /// first step; otherwise the nested frame starts at state zero.
    pub(super) fn emit_effect_delegate(
        &mut self,
        frame_slot: usize,
        dest: usize,
        initial: Option<(usize, bool)>,
        propagate_return: bool,
    ) {
        let loop_label = self.fresh_label("effect_delegate_loop");
        let done_label = self.fresh_label("effect_delegate_done");
        let state = self.generator_states;
        self.generator_states += 1;
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        self.line("{");
        self.indent += 1;
        self.line(&format!(
            "bool tsp_effect_has_input = {};",
            if initial.is_some() { "true" } else { "false" }
        ));
        self.line(&format!(
            "bool tsp_effect_input_throw = {};",
            if initial.is_some_and(|(_, is_throw)| is_throw) {
                "true"
            } else {
                "false"
            }
        ));
        self.line(&format!(
            "TspValue tsp_effect_input = {};",
            initial
                .map(|(slot, _)| format!("slots[{slot}]"))
                .unwrap_or_else(|| "tsp_undefined()".to_string())
        ));
        self.line(&format!("{loop_label}: ;"));
        self.line("bool tsp_effect_done = false;");
        self.line(&format!(
            "TspValue tsp_effect_step = tsp_effect_next(slots[{frame_slot}], tsp_effect_has_input, tsp_effect_input, tsp_effect_input_throw, &tsp_effect_done);"
        ));
        self.line("tsp_effect_has_input = false;");
        self.line("tsp_effect_input_throw = false;");
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        self.line("int tsp_effect_control_kind = 0;");
        self.line("int tsp_effect_control_target = 0;");
        self.line("TspValue tsp_effect_control_value = tsp_effect_take_control(&tsp_effect_control_kind, &tsp_effect_control_target);");
        if propagate_return {
            self.line("if (tsp_effect_control_kind == 1) {");
            self.indent += 1;
            self.emit_effect_handler_abort_if_unresumed();
            self.line("tsp_effect_raise_control(1, 0, tsp_effect_control_value);");
            self.emit_pending_jump();
            self.indent -= 1;
            self.line("}");
        } else {
            self.line("if (tsp_effect_control_kind == 1) {");
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_effect_control_value;"));
            self.line(&format!("goto {done_label};"));
            self.indent -= 1;
            self.line("}");
        }
        self.emit_effect_jump_dispatch("tsp_effect_control_kind", "tsp_effect_control_target");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_done) {");
        self.indent += 1;
        self.line(&format!("slots[{dest}] = tsp_effect_step;"));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line("return tsp_effect_step;");
        self.line(&format!("{prefix}{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!("(void)tsp_effect_abort(slots[{frame_slot}]);"));
        self.emit_effect_pending_exit();
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line("tsp_effect_has_input = true;");
        self.line("tsp_effect_input = generator->input;");
        self.line("tsp_effect_input_throw = generator->input_throw;");
        self.line(&format!("goto {loop_label};"));
        self.line(&format!("{done_label}: ;"));
        self.indent -= 1;
        self.line("}");
    }

    fn emit_effect_jump_dispatch(&mut self, kind_var: &str, target_var: &str) {
        let enclosing_loops: Vec<tsp_ir::LoopId> = self
            .frames
            .iter()
            .filter_map(|frame| match frame {
                crate::emit::ControlFrame::Loop { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        self.line(&format!("if ({kind_var} == 2 || {kind_var} == 3) {{"));
        self.indent += 1;
        for id in &enclosing_loops {
            self.line(&format!("if ({target_var} == {}) {{", id.0));
            self.indent += 1;
            self.line(&format!("if ({kind_var} == 2) {{"));
            self.indent += 1;
            self.emit_loop_control(Some(*id), true);
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
            self.emit_loop_control(Some(*id), false);
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.line(&format!("tsp_effect_raise_jump({kind_var}, {target_var});"));
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
    }

    /// Ends the current generator frame while preserving a pending error.
    pub(super) fn emit_effect_pending_exit(&mut self) {
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        self.line("generator->state = -1;");
        self.line("*done = true;");
        self.line("return tsp_undefined();");
        self.indent -= 1;
        self.line("}");
    }

    /// Resumes the suspended try body from a handler's `ctx.resume` / throw.
    /// A fresh driver activation gives each recursive operation the ordinary
    /// deep-handler semantics while sharing boxed lexical cells.
    pub(super) fn emit_resume_effect(&mut self, value: &CoreExpr, is_throw: bool, dest: usize) {
        let Some(handler) = self.current_effect_handler.clone() else {
            self.line("tsp_trap(\"resume outside effect handler\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        };
        let value_slot = self.alloc_temp();
        self.emit_expr(value, value_slot);
        self.line(&format!(
            "slots[{}] = tsp_bool(true);",
            handler.resumed_slot
        ));
        if let (Some(loop_label), false) = (&handler.tail_loop_label, is_throw) {
            // Tail-resumptive clauses run their suspended body directly from
            // this driver's flat loop. No nested Effect frame (and therefore no
            // recursive handler activation) is allocated per operation.
            self.line("tsp_body_has_input = true;");
            self.line(&format!("tsp_body_input = slots[{value_slot}];"));
            self.line("tsp_body_input_throw = false;");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.line(&format!("goto {loop_label};"));
            return;
        }
        let nested = self.alloc_temp();
        let self_expr = self.current_self_expr();
        self.line(&format!(
            "slots[{nested}] = tsp_effect_new({}, TSP_EFFECT_DRIVER_SLOT_COUNTu, {self_expr});",
            handler.driver_step
        ));
        self.emit_seed_effect_frame(nested);
        self.line(&format!(
            "tsp_generator_set_slot(slots[{nested}], {}u, slots[{}]);",
            handler.body_slot, handler.body_slot
        ));
        self.line(&format!(
            "tsp_generator_set_slot(slots[{nested}], {}u, tsp_bool(true));",
            handler.resumed_slot
        ));
        self.emit_effect_delegate(nested, dest, Some((value_slot, is_throw)), true);
    }

    pub(super) fn emit_seed_effect_frame(&mut self, frame: usize) {
        let locals = self.locals + 1;
        self.line(&format!(
            "for (size_t tsp_seed_i = 0; tsp_seed_i < {locals}; tsp_seed_i++) tsp_generator_set_slot(slots[{frame}], (uint32_t)tsp_seed_i, slots[tsp_seed_i]);"
        ));
    }

    /// Aborts the try body when a handler exits without consuming its
    /// continuation. A cleanup failure becomes the pending error.
    pub(super) fn emit_effect_handler_abort_if_unresumed(&mut self) {
        let Some(handler) = self.current_effect_handler.clone() else {
            return;
        };
        self.line(&format!(
            "if (!tsp_truthy_inline(slots[{}])) {{",
            handler.resumed_slot
        ));
        self.indent += 1;
        self.line(&format!(
            "(void)tsp_effect_abort(slots[{}]);",
            handler.body_slot
        ));
        self.emit_effect_pending_exit();
        self.indent -= 1;
        self.line("}");
    }

    /// Steps an effectful generator through its `next()` protocol inside an
    /// effect state machine. A pending operation returned by the generator is
    /// re-yielded to the enclosing handler; when `resume` supplies a value it
    /// is forwarded back into the generator's `next(value)`.
    pub(crate) fn emit_effect_generator_next_delegate(&mut self, receiver: usize, dest: usize) {
        if !self.current_is_effect_frame {
            return;
        }
        let loop_label = self.fresh_label("effect_eg_loop");
        let pending = self.alloc_temp();
        let state = self.generator_states;
        self.generator_states += 1;
        self.line(&format!(
            "if (tsp_effect_generator_pending_is(slots[{dest}])) {{"
        ));
        self.indent += 1;
        self.line(&format!(
            "slots[{pending}] = tsp_effect_generator_pending_unwrap(slots[{dest}]);"
        ));
        self.line(&format!("{loop_label}: ;"));
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{pending}];"));
        self.line(&format!("tsp_effect_state_{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!(
            "(void)tsp_call_method(slots[{receiver}], \"__tsp_dispose_if_present\", 0u, NULL);"
        ));
        self.emit_effect_pending_exit();
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line("{");
        self.indent += 1;
        self.line("TspValue tsp_eg_input = generator->input;");
        self.line("if (generator->input_throw) {");
        self.indent += 1;
        self.line(&format!(
            "slots[{dest}] = tsp_call_method(slots[{receiver}], \"throw\", 1u, &tsp_eg_input);"
        ));
        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.line(&format!(
            "slots[{dest}] = tsp_call_method(slots[{receiver}], \"next\", 1u, &tsp_eg_input);"
        ));
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.emit_pending_jump();
        self.line(&format!(
            "if (tsp_effect_generator_pending_is(slots[{dest}])) {{"
        ));
        self.indent += 1;
        self.line(&format!(
            "slots[{pending}] = tsp_effect_generator_pending_unwrap(slots[{dest}]);"
        ));
        self.line(&format!("goto {loop_label};"));
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
    }
}

impl CEmitter<'_> {
    /// Raises the private control marker for a non-local `return` that
    /// originated in a synthetic try-body stepper or effect handler.
    pub(super) fn emit_effect_control_return(&mut self, value: Option<&CoreExpr>) {
        let value = value.map(|value| {
            let temp = self.alloc_temp();
            self.emit_expr(value, temp);
            temp
        });
        self.emit_effect_handler_abort_if_unresumed();
        let marker = self.alloc_temp();
        self.line(&format!(
            "slots[{marker}] = tsp_effect_ctrl_new(1, 0, {});",
            value
                .map(|slot| format!("slots[{slot}]"))
                .unwrap_or_else(|| "tsp_undefined()".to_string())
        ));
        self.line(&format!("tsp_raise(slots[{marker}]);"));
        self.emit_pending_jump();
    }
}
