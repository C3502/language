//! Algebraic-effect suspension points and generated handler drivers.
//!
//! Effectful functions use the generator state-machine layout because it is
//! already stackless and roots every local slot through the VM GC. The only
//! difference is that a suspension carries an operation descriptor instead of
//! a user yield. Drivers consume those descriptors and re-enter the *same*
//! frame with `generator->input` set to the value supplied by `resume`.

use tsp_ir::{CoreExpr, EffectCatchClause, LocalId};
use tsp_sema::ty::TypeId;

use super::{c_string_literal, CEmitter};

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
        let loop_label = self.fresh_label("effect_delegate_loop");
        let done_label = self.fresh_label("effect_delegate_done");
        let state = self.generator_states;
        self.generator_states += 1;
        let inner_slot = self.alloc_temp();
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        self.line(&format!("if (tsp_effect_is(slots[{value}])) {{"));
        self.indent += 1;
        self.line(&format!("slots[{inner_slot}] = slots[{value}];"));
        self.line("bool tsp_effect_has_input = false;");
        self.line("bool tsp_effect_input_throw = false;");
        self.line("TspValue tsp_effect_input = tsp_undefined();");
        self.line(&format!("{loop_label}: ;"));
        self.line("bool tsp_effect_done = false;");
        self.line(&format!(
            "TspValue tsp_effect_step = tsp_effect_next(slots[{inner_slot}], tsp_effect_has_input, tsp_effect_input, tsp_effect_input_throw, &tsp_effect_done);"
        ));
        self.line("tsp_effect_has_input = false;");
        self.line("tsp_effect_input_throw = false;");
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        self.line("int tsp_effect_control_kind = 0;");
        self.line("int tsp_effect_control_target = 0;");
        self.line("TspValue tsp_effect_control_value = tsp_effect_take_control(&tsp_effect_control_kind, &tsp_effect_control_target);");
        self.line("if (tsp_effect_control_kind == 1) {");
        self.indent += 1;
        self.line(&format!("slots[{value}] = tsp_effect_control_value;"));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_control_kind == 2 || tsp_effect_control_kind == 3) {");
        self.indent += 1;
        self.line("tsp_effect_raise_jump(tsp_effect_control_kind, tsp_effect_control_target);");
        self.indent -= 1;
        self.line("}");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_done) {");
        self.indent += 1;
        self.line(&format!("slots[{value}] = tsp_effect_step;"));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line("return tsp_effect_step;");
        self.line(&format!("{prefix}{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!("(void)tsp_effect_abort(slots[{inner_slot}]);"));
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

    pub(super) fn emit_try_effect(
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

        let driver = format!("tsp_effect_driver_{}", self.effect_helper_counter);
        self.effect_helper_counter += 1;
        self.generate_effect_driver(&driver, clauses, result, error_local);

        let drive_label = self.fresh_label("effect_drive");
        let done_label = self.fresh_label("effect_done");
        self.line("{");
        self.indent += 1;
        self.line("bool tsp_effect_has_input = false;");
        self.line("bool tsp_effect_input_throw = false;");
        self.line("TspValue tsp_effect_input = tsp_undefined();");
        self.line("int tsp_effect_status = 0;");
        self.line(&format!("{drive_label}: ;"));
        let self_expr = self.current_self_expr();
        self.line(&format!(
            "TspValue tsp_effect_value = {driver}(slots[{body_frame}], slots, {self_expr}, tsp_effect_has_input, tsp_effect_input, tsp_effect_input_throw, &tsp_effect_status);"
        ));
        let enclosing_loops: Vec<tsp_ir::LoopId> = self
            .frames
            .iter()
            .filter_map(|frame| match frame {
                crate::emit::ControlFrame::Loop { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        self.emit_effect_jump_dispatch(&enclosing_loops);
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_status == 0) {");
        self.indent += 1;
        self.line(&format!("slots[{}] = tsp_effect_value;", result.0));
        self.line(&format!("goto {done_label};"));
        self.indent -= 1;
        self.line("}");

        let state = self.generator_states;
        self.generator_states += 1;
        self.line("if (tsp_effect_status == 2) {");
        self.indent += 1;
        self.line(&format!(
            "TspValue tsp_nonlocal_fields_{state}[3] = {{ tsp_int(-1), tsp_effect_value, tsp_str_from_cstr(\"__tsp_effect_return__\") }};"
        ));
        self.line(&format!(
            "TspValue tsp_nonlocal_{state} = tsp_tuple_new(3u, tsp_nonlocal_fields_{state}, false);"
        ));
        self.line(&format!("tsp_raise(tsp_nonlocal_{state});"));
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_status == 3) {");
        self.indent += 1;
        self.line("int tsp_effect_jump_kind = tsp_effect_control_int(tsp_effect_value, 0);");
        self.line("int tsp_effect_jump_target = tsp_effect_control_int(tsp_effect_value, 1);");
        for id in &enclosing_loops {
            self.line(&format!("if (tsp_effect_jump_target == {}) {{", id.0));
            self.indent += 1;
            self.line("if (tsp_effect_jump_kind == 2) {");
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
        self.line("tsp_effect_raise_jump(tsp_effect_jump_kind, tsp_effect_jump_target);");
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
        self.line(&format!("generator->state = {state};"));
        self.line("*done = false;");
        self.line("return tsp_effect_value;");
        self.line(&format!("{prefix}{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.emit_generator_dispose_jump();
        self.indent -= 1;
        self.line("}");
        self.line("tsp_effect_has_input = true;");
        self.line("tsp_effect_input = generator->input;");
        self.line("tsp_effect_input_throw = generator->input_throw;");
        self.line(&format!("goto {drive_label};"));
        self.line(&format!("{done_label}: ;"));
        self.indent -= 1;
        self.line("}");
    }

    /// Converts a pending non-local break/continue marker into real control
    /// flow when its target is one of the loops enclosing the current
    /// try-effect site. Markers for outer loops stay pending.
    fn emit_effect_jump_dispatch(&mut self, loops: &[tsp_ir::LoopId]) {
        if !loops.is_empty() {
            self.line("int tsp_effect_jump_kind = 0;");
            for id in loops {
                self.line(&format!(
                    "if (tsp_effect_take_jump({}, &tsp_effect_jump_kind)) {{",
                    id.0
                ));
                self.indent += 1;
                self.line("if (tsp_effect_jump_kind == 2) {");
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
        }
        self.emit_pending_jump();
    }

    fn generate_effect_driver(
        &mut self,
        name: &str,
        clauses: &[EffectCatchClause],
        result: LocalId,
        error_local: Option<LocalId>,
    ) {
        let saved_output = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let saved_frames = std::mem::take(&mut self.frames);
        let saved_generator = self.current_is_generator;
        let saved_effect_frame = self.current_is_effect_frame;
        let saved_effect_generator = self.current_is_effect_generator;
        let saved_async = self.current_is_async;
        let saved_async_sm = self.current_is_async_sm;
        let saved_async_gen = self.current_is_async_gen;
        let saved_self = self.self_override.clone();
        let saved_driver = self.current_effect_driver.replace(name.to_string());
        let saved_error_label = self.effect_driver_error_label.take();
        let saved_needs_ctrl = self.needs_ctrl;
        let saved_needs_ctrl_loop = self.needs_ctrl_loop;
        self.needs_ctrl = false;
        self.needs_ctrl_loop = false;
        self.current_is_generator = false;
        self.current_is_effect_frame = false;
        self.current_is_effect_generator = false;
        self.current_is_async = false;
        self.current_is_async_sm = false;
        self.current_is_async_gen = false;
        self.self_override = Some("tsp_effect_self_arg".to_string());
        self.indent = 1;
        self.out.clear();

        let dispatch = self.fresh_label("effect_pending");
        let error_dispatch = self.fresh_label("effect_error");
        self.effect_driver_error_label = Some(error_dispatch.clone());
        let _ = dispatch;
        self.line("bool tsp_effect_done = false;");
        self.line("bool tsp_effect_resumed = false;");
        self.line("(void)tsp_effect_resumed;");
        self.line("TspValue tsp_effect_pending = tsp_effect_next(");
        self.line(
            "    tsp_effect_body_arg, tsp_effect_has_input, tsp_effect_input, tsp_effect_input_throw, &tsp_effect_done);",
        );
        self.line("tsp_effect_has_input = false;");
        self.line("tsp_effect_input_throw = false;");
        self.line(&format!("if (tsp_error_pending()) goto {error_dispatch};"));
        self.line("if (tsp_effect_done) {");
        self.indent += 1;
        self.line("if (tsp_is_obj_kind(tsp_effect_pending, TSP_OBJ_TUPLE) && tsp_eq(tsp_index_get(tsp_effect_pending, tsp_int(0)), tsp_int(-1))) {");
        self.indent += 1;
        self.line("*tsp_effect_status_out = 2;");
        self.line("return tsp_index_get(tsp_effect_pending, tsp_int(1));");
        self.indent -= 1;
        self.line("}");
        self.line("*tsp_effect_status_out = 0;");
        self.line("return tsp_effect_pending;");
        self.indent -= 1;
        self.line("}");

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
                "if (tsp_eq(tsp_index_get(tsp_effect_pending, tsp_int(0)), tsp_int({})) && tsp_str_eq(tsp_index_get(tsp_effect_pending, tsp_int(1)), tsp_str_from_cstr({}))) {{",
                effect_id.0,
                c_string_literal(operation)
            ));
            self.indent += 1;
            if !arg_locals.is_empty() {
                self.line(
                    "TspValue tsp_effect_args = tsp_index_get(tsp_effect_pending, tsp_int(2));",
                );
            }
            for (index, local) in arg_locals.iter().enumerate() {
                let value = format!("tsp_index_get(tsp_effect_args, tsp_int({index}))");
                if self.boxed_locals.contains(local) {
                    if self.capture_locals.contains(local) {
                        self.line(&format!("tsp_box_set(slots[{}], {value});", local.0));
                    } else {
                        self.line(&format!("slots[{}] = tsp_box_new({value});", local.0));
                    }
                } else {
                    self.line(&format!("slots[{}] = {value};", local.0));
                }
            }
            for stmt in bindings {
                self.emit_stmt(stmt);
            }
            self.emit_expr(test, test_slot);
            self.line(&format!("if (tsp_truthy_inline(slots[{test_slot}])) {{"));
            self.indent += 1;
            self.line("tsp_effect_resumed = false;");
            for stmt in body {
                self.emit_stmt(stmt);
            }
            self.line("if (!tsp_effect_resumed) {");
            self.indent += 1;
            self.line("(void)tsp_effect_abort(tsp_effect_body_arg);");
            self.indent -= 1;
            self.line("}");
            self.line(&format!("if (tsp_error_pending()) goto {error_dispatch};"));
            self.line("*tsp_effect_status_out = 0;");
            self.line(&format!("return slots[{}];", result.0));
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.line("*tsp_effect_status_out = 1;");
        self.line("return tsp_effect_pending;");

        self.line(&format!("{error_dispatch}: ;"));
        self.line("int tsp_effect_control_kind = 0;");
        self.line("int tsp_effect_control_target = 0;");
        self.line("TspValue tsp_effect_control_value = tsp_effect_take_control(&tsp_effect_control_kind, &tsp_effect_control_target);");
        self.line("if (tsp_effect_control_kind == 1) {");
        self.indent += 1;
        self.line("*tsp_effect_status_out = 2;");
        self.line("return tsp_effect_control_value;");
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_control_kind == 2 || tsp_effect_control_kind == 3) {");
        self.indent += 1;
        self.line("TspValue tsp_effect_jump_fields[2] = { tsp_int(tsp_effect_control_kind), tsp_int(tsp_effect_control_target) };");
        self.line(
            "TspValue tsp_effect_jump_value = tsp_tuple_new(2u, tsp_effect_jump_fields, false);",
        );
        self.line("if (!tsp_effect_resumed) { (void)tsp_effect_abort(tsp_effect_body_arg); }");
        self.line("*tsp_effect_status_out = 3;");
        self.line("return tsp_effect_jump_value;");
        self.indent -= 1;
        self.line("}");
        self.line("TspResult tsp_effect_thrown = tsp_try_take();");
        self.line("slots[0] = tsp_effect_thrown.value;");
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
            if let Some(local) = error_local {
                self.line(&format!("slots[{}] = tsp_effect_thrown.value;", local.0));
            }
            self.line("{");
            self.indent += 1;
            for stmt in bindings {
                self.emit_stmt(stmt);
            }
            self.emit_expr(test, test_slot);
            self.line(&format!("if (tsp_truthy_inline(slots[{test_slot}])) {{"));
            self.indent += 1;
            self.line("tsp_effect_resumed = false;");
            for stmt in body {
                self.emit_stmt(stmt);
            }
            self.line("(void)tsp_effect_abort(tsp_effect_body_arg);");
            self.line(&format!("if (tsp_error_pending()) goto {error_dispatch};"));
            self.line("*tsp_effect_status_out = 0;");
            self.line(&format!("return slots[{}];", result.0));
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.line("tsp_raise(tsp_effect_thrown.value);");
        self.line("*tsp_effect_status_out = 0;");
        self.line("return tsp_undefined();");
        let body = std::mem::take(&mut self.out);
        let helper_needs_ctrl = self.needs_ctrl;
        let helper_needs_loop = self.needs_ctrl_loop;
        let mut helper = format!(
            "static TspValue {name}(TspValue tsp_effect_body_arg, TspValue *slots, TspValue tsp_effect_self_arg, bool tsp_effect_has_input, TspValue tsp_effect_input, bool tsp_effect_input_throw, int *tsp_effect_status_out) {{\n"
        );
        helper.push_str("  (void)slots; (void)tsp_effect_self_arg;\n");
        if helper_needs_ctrl {
            helper.push_str("  int tsp_ctrl = 0; (void)tsp_ctrl;\n");
        }
        if helper_needs_loop {
            helper.push_str("  uint32_t tsp_ctrl_loop = 0; (void)tsp_ctrl_loop;\n");
        }
        helper.push_str(&body);
        helper.push_str("}\n\n");
        let slot_count = (self.temp_base + self.temp_count).to_string();
        let helper = helper.replace("TSP_EFFECT_SLOT_COUNT", &slot_count);

        self.out = saved_output;
        self.indent = saved_indent;
        self.frames = saved_frames;
        self.current_is_generator = saved_generator;
        self.current_is_effect_frame = saved_effect_frame;
        self.current_is_effect_generator = saved_effect_generator;
        self.current_is_async = saved_async;
        self.current_is_async_sm = saved_async_sm;
        self.current_is_async_gen = saved_async_gen;
        self.self_override = saved_self;
        self.current_effect_driver = saved_driver;
        self.effect_driver_error_label = saved_error_label;
        self.needs_ctrl = saved_needs_ctrl;
        self.needs_ctrl_loop = saved_needs_ctrl_loop;
        self.effect_helpers.push_str(&helper);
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

    pub(super) fn emit_resume_effect(&mut self, value: &CoreExpr, is_throw: bool, dest: usize) {
        let Some(driver) = self.current_effect_driver.clone() else {
            self.line("tsp_trap(\"resume outside effect handler\");");
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            return;
        };
        let value_slot = self.alloc_temp();
        self.emit_expr(value, value_slot);
        let snapshot = self.alloc_temp();
        self.line("{");
        self.indent += 1;
        self.line(&format!(
            "TspValue tsp_effect_snapshot_{snapshot}[TSP_EFFECT_SLOT_COUNT];"
        ));
        self.line(&format!(
            "for (size_t i = 0; i < TSP_EFFECT_SLOT_COUNT; i++) tsp_effect_snapshot_{snapshot}[i] = slots[i];"
        ));
        self.line(&format!(
            "TspRootFrame tsp_effect_snapshot_roots_{snapshot};"
        ));
        self.line(&format!(
            "tsp_gc_push_roots(&tsp_effect_snapshot_roots_{snapshot}, tsp_effect_snapshot_{snapshot}, TSP_EFFECT_SLOT_COUNT);"
        ));
        self.line("TspValue tsp_effect_result = tsp_undefined();");
        self.line("int tsp_effect_status = 0;");
        self.line(&format!(
            "tsp_effect_result = {driver}(tsp_effect_body_arg, slots, tsp_effect_self_arg, true, slots[{value_slot}], {is_throw}, &tsp_effect_status);"
        ));
        self.line(&format!(
            "tsp_gc_pop_roots(&tsp_effect_snapshot_roots_{snapshot});"
        ));
        self.line(&format!(
            "for (size_t i = 0; i < TSP_EFFECT_SLOT_COUNT; i++) slots[i] = tsp_effect_snapshot_{snapshot}[i];"
        ));
        self.line("tsp_effect_resumed = true;");
        self.line("if (tsp_effect_status == 1) {");
        self.indent += 1;
        // The resumed body performed an operation this handler does not
        // handle. Propagate the pending operation to the enclosing driver.
        // Its continuation (the suspended body frame) is resumed by the
        // enclosing handler supplying the operation result through the
        // normal driver input path.
        self.line("*tsp_effect_status_out = 1;");
        self.line("return tsp_effect_result;");
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_status == 2) {");
        self.indent += 1;
        self.line("*tsp_effect_status_out = 2;");
        self.line("return tsp_effect_result;");
        self.indent -= 1;
        self.line("}");
        self.line("if (tsp_effect_status == 3) {");
        self.indent += 1;
        self.line("*tsp_effect_status_out = 3;");
        self.line("return tsp_effect_result;");
        self.indent -= 1;
        self.line("}");
        self.line(&format!("slots[{dest}] = tsp_effect_result;"));
        self.indent -= 1;
        self.line("}");
    }
}

impl CEmitter<'_> {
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
        let prefix = if self.current_is_effect_frame {
            "tsp_effect_state_"
        } else {
            "tsp_gen_state_"
        };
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
        self.line(&format!("{prefix}{state}: ;"));
        self.line("if (generator->dispose_requested) {");
        self.indent += 1;
        self.line(&format!(
            "(void)tsp_call_method(slots[{receiver}], \"__tsp_dispose_if_present\", 0u, NULL);"
        ));
        self.emit_pending_jump();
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
    /// Lowers an eager Array/ReadonlyArray combinator into the current
    /// effect state machine. The callback call is delegated through
    /// `emit_effect_call_delegate`, so an operation performed by the callback
    /// suspends this frame and later resumes inside the same loop iteration.
    pub(super) fn emit_effect_hof(
        &mut self,
        object: &CoreExpr,
        method: &str,
        args: &[CoreExpr],
        dest: usize,
    ) -> bool {
        if !self.current_is_effect_frame
            || args.is_empty()
            || !matches!(
                method,
                "map"
                    | "filter"
                    | "forEach"
                    | "reduce"
                    | "reduceRight"
                    | "some"
                    | "every"
                    | "find"
                    | "findIndex"
                    | "flatMap"
            )
        {
            return false;
        }
        // Only intercept calls whose callback is itself an effect stepper;
        // ordinary user-defined `map` methods with pure callbacks keep their
        // normal method dispatch.
        let callback_is_effectful = args.iter().any(|arg| {
            let target = match &arg.kind {
                tsp_ir::CoreExprKind::MakeClosure { func, .. }
                | tsp_ir::CoreExprKind::FuncRef(func) => Some(*func),
                _ => None,
            };
            target.is_some_and(|target| self.program.function(target).is_some_and(|f| f.effectful))
        });
        if !callback_is_effectful {
            return false;
        }
        let receiver = self.alloc_temp();
        self.emit_expr(object, receiver);
        let argument_base = self.alloc_temps(args.len());
        for (index, argument) in args.iter().enumerate() {
            self.emit_expr(argument, argument_base + index);
        }
        let callback = argument_base;
        let length = self.alloc_temp();
        self.line(&format!(
            "slots[{length}] = tsp_member_get(slots[{receiver}], \"length\");"
        ));
        let index = self.alloc_temp();
        let accumulator = self.alloc_temp();
        let callback_result = self.alloc_temp();
        let result = self.alloc_temp();
        let item = self.alloc_temp();
        let inner_index = self.alloc_temp();
        let inner_length = self.alloc_temp();
        let callback_args = self.alloc_temps(if matches!(method, "reduce" | "reduceRight") {
            4
        } else {
            3
        });
        let loop_label = self.fresh_label("effect_hof_loop");
        let inner_label = self.fresh_label("effect_hof_inner");
        let done_label = self.fresh_label("effect_hof_done");

        let reduce = matches!(method, "reduce" | "reduceRight");
        let right = method == "reduceRight";
        if reduce {
            let has_initial = args.len() > 1;
            if !has_initial {
                self.line(&format!(
                    "if (tsp_eq(slots[{length}], tsp_int(0))) tsp_trap(\"reduce of empty array without an initial value\");"
                ));
            }
            if has_initial {
                self.line(&format!("slots[{index}] = tsp_int(0);"));
                self.line(&format!(
                    "slots[{accumulator}] = slots[{}];",
                    argument_base + 1
                ));
                self.line(&format!("slots[{result}] = slots[{}];", argument_base + 1));
            } else {
                self.line(&format!(
                    "slots[{index}] = tsp_int({});",
                    if right { -2 } else { 1 }
                ));
                self.line(&format!(
                    "slots[{accumulator}] = tsp_index_get(slots[{receiver}], tsp_int({}));",
                    if right { -1 } else { 0 }
                ));
                self.line(&format!("slots[{result}] = slots[{accumulator}];"));
            }
        } else {
            self.line(&format!("slots[{index}] = tsp_int(0);"));
            let initialization = match method {
                "map" | "filter" | "flatMap" => {
                    format!("slots[{result}] = tsp_array_new(0u, NULL);")
                }
                "some" => format!("slots[{result}] = tsp_bool(false);"),
                "every" => format!("slots[{result}] = tsp_bool(true);"),
                "findIndex" => format!("slots[{result}] = tsp_int(-1);"),
                _ => format!("slots[{result}] = tsp_undefined();"),
            };
            self.line(&initialization);
        }
        if right {
            self.line(&format!(
                "slots[{index}] = {};",
                if reduce && args.len() > 1 {
                    format!("tsp_isub(slots[{length}], tsp_int(1))")
                } else {
                    format!(
                        "tsp_isub(slots[{length}], tsp_int({}))",
                        if reduce { 2 } else { 1 }
                    )
                }
            ));
        }

        self.line(&format!("{loop_label}: ;"));
        if right {
            self.line(&format!(
                "if (tsp_truthy_inline(tsp_lt(slots[{index}], tsp_int(0)))) goto {done_label};"
            ));
        } else {
            self.line(&format!(
                "if (!tsp_truthy_inline(tsp_lt(slots[{index}], slots[{length}]))) goto {done_label};"
            ));
        }
        self.line(&format!(
            "slots[{item}] = tsp_index_get(slots[{receiver}], slots[{index}]);"
        ));
        if reduce {
            self.line(&format!("slots[{callback_args}] = slots[{accumulator}];"));
            self.line(&format!("slots[{}] = slots[{item}];", callback_args + 1));
            self.line(&format!("slots[{}] = slots[{index}];", callback_args + 2));
            self.line(&format!(
                "slots[{}] = slots[{receiver}];",
                callback_args + 3
            ));
        } else {
            self.line(&format!("slots[{callback_args}] = slots[{item}];"));
            self.line(&format!("slots[{}] = slots[{index}];", callback_args + 1));
            self.line(&format!(
                "slots[{}] = slots[{receiver}];",
                callback_args + 2
            ));
        }
        self.line(&format!(
            "slots[{callback_result}] = tsp_call_value(slots[{callback}], {}u, &slots[{callback_args}]);",
            if reduce { 4 } else { 3 }
        ));
        self.emit_pending_jump();
        self.emit_effect_call_delegate(callback_result);

        match method {
            "map" => {
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{callback_result}]);"
                ));
            }
            "filter" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) (void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{item}]);"
                ));
            }
            "forEach" | "reduce" | "reduceRight" => {
                if reduce {
                    self.line(&format!("slots[{accumulator}] = slots[{callback_result}];"));
                    self.line(&format!("slots[{result}] = slots[{callback_result}];"));
                }
            }
            "some" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = tsp_bool(true); goto {done_label}; }}"
                ));
            }
            "every" => {
                self.line(&format!(
                    "if (!tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = tsp_bool(false); goto {done_label}; }}"
                ));
            }
            "find" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = slots[{item}]; goto {done_label}; }}"
                ));
            }
            "findIndex" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = slots[{index}]; goto {done_label}; }}"
                ));
            }
            "flatMap" => {
                self.line(&format!(
                    "if (tsp_is_obj_kind(slots[{callback_result}], TSP_OBJ_ARRAY)) {{"
                ));
                self.indent += 1;
                self.line(&format!(
                    "slots[{inner_length}] = tsp_member_get(slots[{callback_result}], \"length\");"
                ));
                self.line(&format!("slots[{inner_index}] = tsp_int(0);"));
                self.line(&format!("{inner_label}: ;"));
                self.line(&format!(
                    "if (!tsp_truthy_inline(tsp_lt(slots[{inner_index}], slots[{inner_length}]))) goto {}_inner_done;",
                    inner_label
                ));
                self.line(&format!(
                    "slots[{item}] = tsp_index_get(slots[{callback_result}], slots[{inner_index}]);"
                ));
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{item}]);"
                ));
                self.line(&format!(
                    "slots[{inner_index}] = tsp_iadd(slots[{inner_index}], tsp_int(1));"
                ));
                self.line(&format!("goto {inner_label};"));
                self.line(&format!("{inner_label}_inner_done: ;"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{callback_result}]);"
                ));
                self.indent -= 1;
                self.line("}");
            }
            _ => {}
        }
        self.line(&format!(
            "slots[{index}] = tsp_iadd(slots[{index}], tsp_int({}));",
            if right { -1 } else { 1 }
        ));
        self.line(&format!("goto {loop_label};"));
        self.line(&format!("{done_label}: ;"));
        self.line(&format!("slots[{dest}] = slots[{result}];"));
        true
    }
}

impl CEmitter<'_> {
    /// Raises the private control marker for a non-local `return` that
    /// originated in a synthetic try-body stepper. The enclosing driver (or
    /// the eventual function boundary) converts the marker back into a normal
    /// return after running pending cleanup.
    pub(super) fn emit_effect_control_return(&mut self, value: Option<&CoreExpr>) {
        let value = value.map(|value| {
            let temp = self.alloc_temp();
            self.emit_expr(value, temp);
            temp
        });
        let marker = self.alloc_temp();
        self.line(&format!(
            "TspValue tsp_effect_control_fields_{marker}[3] = {{ tsp_int(-1), {}, tsp_str_from_cstr(\"__tsp_effect_return__\") }};",
            value
                .map(|slot| format!("slots[{slot}]"))
                .unwrap_or_else(|| "tsp_undefined()".to_string())
        ));
        self.line(&format!(
            "TspValue tsp_effect_control_{marker} = tsp_tuple_new(3u, tsp_effect_control_fields_{marker}, false);"
        ));
        if self.current_effect_driver.is_some() {
            self.line("if (!tsp_effect_resumed) { (void)tsp_effect_abort(tsp_effect_body_arg); }");
        }
        self.line(&format!("tsp_raise(tsp_effect_control_{marker});"));
        self.emit_pending_jump();
    }
}
