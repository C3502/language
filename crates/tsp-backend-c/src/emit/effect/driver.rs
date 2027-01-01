//! Heap-backed effect-handler drivers.
//!
//! A handler driver is emitted as an ordinary effect state machine. Its own
//! slot vector persists when a clause performs an operation handled farther
//! out; `resume` starts another activation over the same suspended body.

use tsp_ir::{CoreExpr, EffectCatchClause, LocalId};

use super::super::state_machine::FrameKind;
use super::super::CEmitter;

impl CEmitter<'_> {
    pub(crate) fn emit_try_effect(
        &mut self,
        body: &CoreExpr,
        clauses: &[EffectCatchClause],
        result: LocalId,
        error_local: Option<LocalId>,
        _is_async: bool,
    ) {
        if !self.current_is_generator {
            self.line("tsp_trap(\"effect handler outside effect stepper\");");
            return;
        }
        let closure = self.alloc_temp();
        self.emit_expr(body, closure);
        self.emit_pending_jump();
        let body_frame = self.alloc_temp();
        self.line(&format!(
            "slots[{body_frame}] = tsp_call_value(slots[{closure}], 0u, NULL);"
        ));
        self.emit_pending_jump();
        let resumed_slot = self.alloc_temp();

        let name = format!("tsp_effect_driver_{}", self.effect_helper_counter);
        self.effect_helper_counter += 1;
        let driver_slots = self.generate_effect_driver(
            &name,
            clauses,
            result,
            error_local,
            body_frame,
            resumed_slot,
        );

        let driver = self.alloc_temp();
        let self_expr = self.current_self_expr();
        self.line(&format!(
            "slots[{driver}] = tsp_effect_new({name}, {driver_slots}u, {self_expr});"
        ));
        self.emit_seed_effect_frame(driver);
        self.line(&format!(
            "tsp_generator_set_slot(slots[{driver}], {body_frame}u, slots[{body_frame}]);"
        ));
        self.line(&format!(
            "tsp_generator_set_slot(slots[{driver}], {resumed_slot}u, tsp_bool(false));"
        ));
        let value = self.alloc_temp();
        self.emit_effect_delegate(driver, value, None, true);
        self.emit_store_local(result, value);
    }

    /// Assigns a value slot to a lowered local, respecting the boxed-cell
    /// representation used by effect frames.
    pub(super) fn emit_store_local(&mut self, local: LocalId, value: usize) {
        if self.boxed_locals.contains(&local) {
            self.line(&format!("tsp_box_set(slots[{}], slots[{value}]);", local.0));
        } else {
            self.line(&format!("slots[{}] = slots[{value}];", local.0));
        }
    }

    fn emit_bind_local(&mut self, local: LocalId, value: &str) {
        if !self.boxed_locals.contains(&local) {
            self.line(&format!("slots[{}] = {value};", local.0));
            return;
        }
        if self.capture_locals.contains(&local) {
            self.line(&format!("tsp_box_set(slots[{}], {value});", local.0));
        } else {
            self.line(&format!("slots[{}] = tsp_box_new({value});", local.0));
        }
    }

    fn finish_driver_value(&mut self, value: &str) {
        self.line("generator->state = -1;");
        self.line("*done = true;");
        self.line(&format!("return {value};"));
    }

    fn finish_driver_error(&mut self, value: &str) {
        self.line(&format!("tsp_raise({value});"));
        self.finish_driver_value("tsp_undefined()");
    }

    fn generate_effect_driver(
        &mut self,
        name: &str,
        clauses: &[EffectCatchClause],
        result: LocalId,
        error_local: Option<LocalId>,
        body_slot: usize,
        resumed_slot: usize,
    ) -> usize {
        let saved_output = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let saved_frames = std::mem::take(&mut self.frames);
        let saved_generator = self.current_is_generator;
        let saved_effect_frame = self.current_is_effect_frame;
        let saved_effect_generator = self.current_is_effect_generator;
        let saved_async = self.current_is_async;
        let saved_async_sm = self.current_is_async_sm;
        let saved_async_gen = self.current_is_async_gen;
        let saved_handler =
            self.current_effect_handler
                .replace(super::super::EffectHandlerContext {
                    driver_step: name.to_string(),
                    body_slot,
                    resumed_slot,
                });
        let saved_error_label = self.effect_driver_error_label.take();
        let saved_needs_ctrl = self.needs_ctrl;
        let saved_needs_ctrl_loop = self.needs_ctrl_loop;
        let saved_states = self.generator_states;
        let saved_temp_count = self.temp_count;
        self.needs_ctrl = false;
        self.needs_ctrl_loop = false;
        self.current_is_generator = true;
        self.current_is_effect_frame = true;
        self.current_is_effect_generator = false;
        self.current_is_async = false;
        self.current_is_async_sm = false;
        self.current_is_async_gen = false;
        self.indent = 1;
        self.out.clear();
        self.generator_states = 1;

        let pending = self.alloc_temp();
        let body_error = self.fresh_label("effect_body_error");
        let handler_error = self.fresh_label("effect_handler_error");
        let loop_label = self.fresh_label("effect_driver_body");
        let unhandled_label = self.fresh_label("effect_driver_unhandled");

        self.line("{");
        self.indent += 1;
        // A fresh body frame ignores its first input until its first
        // suspension, so forwarding the driver's initial input here lets a
        // `resume` activation enter a suspended body on its very first step.
        self.line("bool tsp_body_has_input = true;");
        self.line("bool tsp_body_input_throw = false;");
        self.line("TspValue tsp_body_input = generator->input;");
        self.line("tsp_body_input_throw = generator->input_throw;");
        self.line(&format!("{loop_label}: ;"));
        self.line("bool tsp_body_done = false;");
        self.line(&format!(
            "slots[{pending}] = tsp_effect_next(slots[{body_slot}], tsp_body_has_input, tsp_body_input, tsp_body_input_throw, &tsp_body_done);"
        ));
        self.line("tsp_body_input_throw = false;");
        self.line(&format!("if (tsp_error_pending()) goto {body_error};"));
        self.line("if (tsp_body_done) {");
        self.indent += 1;
        self.finish_driver_value(&format!("slots[{pending}]"));
        self.indent -= 1;
        self.line("}");

        self.effect_driver_error_label = Some(handler_error.clone());
        for clause in clauses {
            let EffectCatchClause::Effect {
                effect_id,
                operation,
                arg_locals,
                bindings,
                test,
                body,
            } = clause
            else {
                continue;
            };
            let test_slot = self.alloc_temp();
            self.line("{");
            self.indent += 1;
            self.line(&format!(
                "if (tsp_eq(tsp_index_get(slots[{pending}], tsp_int(0)), tsp_int({})) && tsp_str_eq(tsp_index_get(slots[{pending}], tsp_int(1)), tsp_str_from_cstr({}))) {{",
                effect_id.0,
                super::super::c_string_literal(operation)
            ));
            self.indent += 1;
            if !arg_locals.is_empty() {
                let args = self.alloc_temp();
                self.line(&format!(
                    "slots[{args}] = tsp_index_get(slots[{pending}], tsp_int(2));"
                ));
                for (index, local) in arg_locals.iter().enumerate() {
                    let value = format!("tsp_index_get(slots[{args}], tsp_int({index}))");
                    self.emit_bind_local(*local, &value);
                }
            }
            for stmt in bindings {
                self.emit_stmt(stmt);
            }
            self.emit_expr(test, test_slot);
            self.line(&format!("if (tsp_truthy_inline(slots[{test_slot}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{resumed_slot}] = tsp_bool(false);"));
            for stmt in body {
                self.emit_stmt(stmt);
            }
            self.emit_effect_handler_abort_if_unresumed();
            self.finish_driver_value(&self.local_get_expr(result));
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }

        let state = self.generator_states;
        self.generator_states += 1;
        self.line(&format!("goto {unhandled_label};"));
        self.line(&format!("{unhandled_label}: ;"));
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line(&format!("return slots[{pending}];"));
        self.line(&format!("tsp_effect_state_{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!("(void)tsp_effect_abort(slots[{body_slot}]);"));
        self.emit_effect_pending_exit();
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line("tsp_body_has_input = true;");
        self.line("tsp_body_input = generator->input;");
        self.line("tsp_body_input_throw = generator->input_throw;");
        self.line(&format!("goto {loop_label};"));
        self.indent -= 1;
        self.line("}");

        self.line(&format!("{body_error}: ;"));
        let thrown = self.alloc_temp();
        let cleanup = self.alloc_temp();
        self.line("{");
        self.indent += 1;
        self.line("int tsp_body_control = 0;");
        self.line("int tsp_body_target = 0;");
        self.line("TspValue tsp_body_control_value = tsp_effect_take_control(&tsp_body_control, &tsp_body_target);");
        self.line("if (tsp_body_control == 1) {");
        self.indent += 1;
        self.emit_effect_handler_abort_if_unresumed();
        self.line("tsp_effect_raise_control(1, 0, tsp_body_control_value);");
        self.finish_driver_value("tsp_undefined()");
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_body_control == 2 || tsp_body_control == 3) {");
        self.indent += 1;
        self.emit_effect_handler_abort_if_unresumed();
        self.line("tsp_effect_raise_control(tsp_body_control, tsp_body_target, tsp_undefined());");
        self.finish_driver_value("tsp_undefined()");
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{thrown}] = tsp_try_take().value;"));
        if let Some(local) = error_local {
            self.emit_bind_local(local, &format!("slots[{thrown}]"));
        }
        for clause in clauses {
            let EffectCatchClause::Error {
                bindings,
                test,
                body,
            } = clause
            else {
                continue;
            };
            let test_slot = self.alloc_temp();
            self.line("{");
            self.indent += 1;
            for stmt in bindings {
                self.emit_stmt(stmt);
            }
            self.emit_expr(test, test_slot);
            self.line(&format!("if (tsp_truthy_inline(slots[{test_slot}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{resumed_slot}] = tsp_bool(false);"));
            for stmt in body {
                self.emit_stmt(stmt);
            }
            self.emit_effect_handler_abort_if_unresumed();
            self.finish_driver_value(&self.local_get_expr(result));
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.finish_driver_error(&format!("slots[{thrown}]"));
        self.indent -= 1;
        self.line("}");

        self.effect_driver_error_label = None;
        self.line(&format!("{handler_error}: ;"));
        self.line("{");
        self.indent += 1;
        self.line("int tsp_handler_control = 0;");
        self.line("int tsp_handler_target = 0;");
        self.line("TspValue tsp_handler_control_value = tsp_effect_take_control(&tsp_handler_control, &tsp_handler_target);");
        self.line("if (tsp_handler_control == 1) {");
        self.indent += 1;
        self.emit_effect_handler_abort_if_unresumed();
        self.line("tsp_effect_raise_control(1, 0, tsp_handler_control_value);");
        self.finish_driver_value("tsp_undefined()");
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_handler_control == 2 || tsp_handler_control == 3) {");
        self.indent += 1;
        self.emit_effect_handler_abort_if_unresumed();
        self.line(
            "tsp_effect_raise_control(tsp_handler_control, tsp_handler_target, tsp_undefined());",
        );
        self.finish_driver_value("tsp_undefined()");
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{thrown}] = tsp_try_take().value;"));
        self.line(&format!(
            "if (!tsp_truthy_inline(slots[{resumed_slot}])) {{"
        ));
        self.indent += 1;
        self.line(&format!("(void)tsp_effect_abort(slots[{body_slot}]);"));
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        self.line(&format!("slots[{cleanup}] = tsp_try_take().value;"));
        self.line(&format!(
            "slots[{thrown}] = tsp_dispose_chain(slots[{thrown}], slots[{cleanup}]);"
        ));
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.finish_driver_error(&format!("slots[{thrown}]"));
        self.indent -= 1;
        self.line("}");

        let step_body = std::mem::take(&mut self.out);
        let slot_count = self.temp_base + self.temp_count;
        let mut helper = CEmitter::build_step_function(
            FrameKind::Effect,
            name,
            self.generator_states,
            &step_body,
        );
        helper = helper.replace("TSP_EFFECT_DRIVER_SLOT_COUNT", &slot_count.to_string());

        self.out = saved_output;
        self.indent = saved_indent;
        self.frames = saved_frames;
        self.current_is_generator = saved_generator;
        self.current_is_effect_frame = saved_effect_frame;
        self.current_is_effect_generator = saved_effect_generator;
        self.current_is_async = saved_async;
        self.current_is_async_sm = saved_async_sm;
        self.current_is_async_gen = saved_async_gen;
        self.current_effect_handler = saved_handler;
        self.effect_driver_error_label = saved_error_label;
        self.needs_ctrl = saved_needs_ctrl;
        self.needs_ctrl_loop = saved_needs_ctrl_loop;
        self.generator_states = saved_states;
        self.temp_count = saved_temp_count;
        self.effect_helpers.push_str(&helper);
        slot_count
    }
}
