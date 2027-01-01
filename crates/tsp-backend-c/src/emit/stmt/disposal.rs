//! `try/catch/finally` and cleanup dispatch emission.

use tsp_ir::{CoreStmt, LocalId};

use super::CEmitter;
use crate::emit::ControlFrame;

impl CEmitter<'_> {
    pub(super) fn emit_try(
        &mut self,
        body: &[CoreStmt],
        catch_local: Option<LocalId>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
        disposal: bool,
    ) {
        let try_id = self.label_counter;
        self.label_counter += 1;
        let result_name = format!("tsp_try_result_{try_id}");
        let check_label = format!("tsp_try_check_{try_id}");
        let finally_label = self.fresh_label("try_finally");
        let saved_err_slot = self.alloc_temp();
        let saved_err_flag_slot = if self.current_is_async_sm || self.current_is_async_gen {
            Some(self.alloc_temp())
        } else {
            None
        };
        let saved_err_flag = format!("tsp_saved_err_{try_id}");
        self.frames.push(ControlFrame::Try {
            finally_label: finally_label.clone(),
            check_label: check_label.clone(),
            ctrl_used: false,
            check_used: false,
            in_catch: false,
            saved_err_slot,
            saved_err_flag: saved_err_flag.clone(),
            saved_err_flag_slot,
        });
        for stmt in body {
            self.emit_stmt(stmt);
        }

        let check_used = match self.frames.last() {
            Some(ControlFrame::Try { check_used, .. }) => *check_used,
            _ => unreachable!("try frame missing during finally emission"),
        };
        if check_used {
            self.line(&format!("{check_label}: ;"));
        }
        let err_slot =
            if self.current_is_generator || self.current_is_async_sm || self.current_is_async_gen {
                Some(self.alloc_temp())
            } else {
                None
            };
        let err_value_expr = if let Some(slot) = err_slot {
            self.line("tsp_try_res = tsp_try_take();");
            self.line(&format!("slots[{slot}] = tsp_try_res.value;"));
            self.line("if (tsp_try_res.rejected) {");
            format!("slots[{slot}]")
        } else {
            self.line(&format!("TspResult {result_name} = tsp_try_take();"));
            self.line(&format!("if ({result_name}.rejected) {{"));
            format!("{result_name}.value")
        };
        self.indent += 1;
        let has_catch = catch_local.is_some() || !catch_body.is_empty();
        if has_catch {
            // Non-local effect control markers (return / break / continue) are
            // not user errors: they skip every catch clause while still running
            // this try's `finally` (the enclosing machinery re-raises them).
            self.line(&format!(
                "if (tsp_effect_marker_kind({err_value_expr}) != 0) {{"
            ));
            self.indent += 1;
            self.line(&format!("tsp_raise({err_value_expr});"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        if let Some(local) = catch_local {
            let slot = local.0;
            let is_boxed = self.boxed_locals.contains(&local);
            if is_boxed && self.capture_locals.contains(&local) {
                self.line(&format!("tsp_box_set(slots[{slot}], {err_value_expr});"));
            } else if is_boxed {
                self.line(&format!("slots[{slot}] = {err_value_expr};"));
                self.line(&format!("slots[{slot}] = tsp_box_new(slots[{slot}]);"));
            } else {
                self.line(&format!("slots[{slot}] = {err_value_expr};"));
            }
        }
        if has_catch {
            if let Some(ControlFrame::Try { in_catch, .. }) = self.frames.last_mut() {
                *in_catch = true;
            }
            for stmt in catch_body {
                self.emit_stmt(stmt);
            }
            if let Some(ControlFrame::Try { in_catch, .. }) = self.frames.last_mut() {
                *in_catch = false;
            }
        } else {
            self.line(&format!("tsp_raise({err_value_expr});"));
        }
        if has_catch {
            self.indent -= 1;
            self.line("}");
        }
        self.indent -= 1;
        self.line("}");

        let (ctrl_used, saved_err_slot, saved_err_flag, saved_err_flag_slot) =
            match self.frames.pop() {
                Some(ControlFrame::Try {
                    ctrl_used,
                    saved_err_slot,
                    saved_err_flag,
                    saved_err_flag_slot,
                    ..
                }) => (
                    ctrl_used,
                    saved_err_slot,
                    saved_err_flag,
                    saved_err_flag_slot,
                ),
                _ => unreachable!("try frame missing during finally emission"),
            };
        if ctrl_used {
            self.line(&format!("{finally_label}: ;"));
        }
        if let Some(flag_slot) = saved_err_flag_slot {
            self.line("tsp_try_res = tsp_try_take();");
            self.line(&format!(
                "slots[{flag_slot}] = tsp_bool(tsp_try_res.rejected);"
            ));
            self.line(&format!("if (tsp_truthy_inline(slots[{flag_slot}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{saved_err_slot}] = tsp_try_res.value;"));
            self.indent -= 1;
            self.line("}");
        } else {
            self.line(&format!(
                "TspResult {saved_err_flag}_result = tsp_try_take();"
            ));
            self.line(&format!(
                "bool {saved_err_flag} = {saved_err_flag}_result.rejected;"
            ));
            self.line(&format!("if ({saved_err_flag}) {{"));
            self.indent += 1;
            self.line(&format!(
                "slots[{saved_err_slot}] = {saved_err_flag}_result.value;"
            ));
            self.indent -= 1;
            self.line("}");
        }
        let error_label = self.fresh_label("try_finally_error");
        let previous_target = self.finally_error_target.take();
        self.finally_error_target = Some(crate::emit::FinallyErrorTarget {
            label: error_label.clone(),
            frame_depth: self.frames.len(),
            used: false,
        });
        self.finally_depth += 1;
        for stmt in finally_body {
            self.emit_stmt(stmt);
        }
        self.finally_depth -= 1;
        let target_used = self
            .finally_error_target
            .take()
            .is_some_and(|target| target.used);
        self.finally_error_target = previous_target;
        if target_used {
            self.emit_cleanup_error(
                &error_label,
                &saved_err_flag,
                saved_err_flag_slot,
                saved_err_slot,
                ctrl_used,
                disposal,
            );
        }
        if ctrl_used {
            self.emit_try_dispatch();
        }
        if let Some(flag_slot) = saved_err_flag_slot {
            self.line(&format!("if (tsp_truthy_inline(slots[{flag_slot}])) {{"));
            self.indent += 1;
            self.line(&format!("tsp_raise(slots[{saved_err_slot}]);"));
            self.indent -= 1;
            self.line("}");
        } else {
            self.line(&format!("if ({saved_err_flag}) {{"));
            self.indent += 1;
            self.line(&format!("tsp_raise(slots[{saved_err_slot}]);"));
            self.indent -= 1;
            self.line("}");
        }
        self.emit_pending_jump();
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_cleanup_error(
        &mut self,
        label: &str,
        saved_err_flag: &str,
        saved_err_flag_slot: Option<usize>,
        saved_err_slot: usize,
        ctrl_used: bool,
        disposal: bool,
    ) {
        let result_name = self.fresh_label("try_finally_result");
        let error_slot = self.alloc_temp();
        self.line(&format!("{label}: ;"));
        self.line(&format!("TspResult {result_name} = tsp_try_take();"));
        self.line(&format!("if ({result_name}.rejected) {{"));
        self.indent += 1;
        self.line(&format!("slots[{error_slot}] = {result_name}.value;"));
        if ctrl_used {
            let ctrl = self.ctrl_var();
            self.line(&format!("{ctrl} = 0;"));
        }
        if disposal {
            let has_saved = if let Some(flag_slot) = saved_err_flag_slot {
                format!("tsp_truthy_inline(slots[{flag_slot}])")
            } else {
                saved_err_flag.to_string()
            };
            self.line(&format!("if ({has_saved}) {{"));
            self.indent += 1;
            self.line(&format!(
                "slots[{error_slot}] = tsp_dispose_chain(slots[{saved_err_slot}], slots[{error_slot}]);"
            ));
            self.indent -= 1;
            self.line("}");
        }
        self.line(&format!("tsp_raise(slots[{error_slot}]);"));
        self.emit_pending_jump();
        self.indent -= 1;
        self.line("}");
    }

    pub(super) fn emit_try_dispatch(&mut self) {
        self.needs_ctrl = true;
        self.needs_ctrl_loop = true;
        let ctrl_var = self.ctrl_var();
        let ctrl_loop_var = self.ctrl_loop_var();
        self.line(&format!("if ({ctrl_var} != 0) {{"));
        self.indent += 1;

        let outer_try =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Try { finally_label, .. } => Some((index, finally_label.clone())),
                    _ => None,
                });
        self.line(&format!("if ({ctrl_var} == 1) {{"));
        self.indent += 1;
        if let Some((outer_index, outer_label)) = outer_try.clone() {
            if let Some(ControlFrame::Try { ctrl_used, .. }) = self.frames.get_mut(outer_index) {
                *ctrl_used = true;
            }
            self.line(&format!("{ctrl_var} = 1;"));
            self.line(&format!("goto {outer_label};"));
        } else {
            let control_slot = self.locals;
            if self.current_is_async_gen {
                self.line(&format!("{ctrl_var} = 0;"));
                self.line("async_gen->state = -1;");
                self.line("*status = TSP_ASYNC_GEN_DONE;");
                self.line(&format!("return slots[{control_slot}];"));
            } else if self.current_is_generator {
                self.line(&format!("{ctrl_var} = 0;"));
                self.line("generator->state = -1;");
                self.line("*done = true;");
                self.line(&format!("return slots[{control_slot}];"));
            } else if self.current_is_async_sm {
                self.line(&format!("{ctrl_var} = 0;"));
                self.line("async_frame->state = -1;");
                self.line("*suspended = false;");
                self.line(&format!("return slots[{control_slot}];"));
            } else {
                if self.current_is_async {
                    self.line(&format!(
                        "tsp_return_value = tsp_async_return(slots[{control_slot}]);"
                    ));
                } else {
                    self.line(&format!(
                        "TspValue tsp_return_value = slots[{control_slot}];"
                    ));
                }
                self.line("tsp_gc_pop_roots(&root_frame);");
                self.line("return tsp_return_value;");
            }
        }
        self.indent -= 1;
        self.line("}");

        if self.current_is_generator || self.current_is_async_gen {
            self.line(&format!("if ({ctrl_var} == 4) {{"));
            self.indent += 1;
            if let Some((outer_index, outer_label)) = outer_try {
                if let Some(ControlFrame::Try { ctrl_used, .. }) = self.frames.get_mut(outer_index)
                {
                    *ctrl_used = true;
                }
                self.line(&format!("{ctrl_var} = 4;"));
                self.line(&format!("goto {outer_label};"));
            } else {
                self.line(&format!("{ctrl_var} = 0;"));
                if self.current_is_async_gen {
                    self.line("async_gen->state = -1;");
                    self.line("*status = TSP_ASYNC_GEN_DONE;");
                } else {
                    self.line("generator->state = -1;");
                    self.line("*done = true;");
                }
                self.line("return tsp_undefined();");
            }
            self.indent -= 1;
            self.line("}");
        }

        let loop_frames = self
            .frames
            .iter()
            .enumerate()
            .filter_map(|(index, frame)| match frame {
                ControlFrame::Loop { uid, .. } => Some((index, *uid)),
                _ => None,
            })
            .collect::<Vec<_>>();

        for (ctrl_value, is_break) in [(2, true), (3, false)] {
            self.line(&format!("if ({ctrl_var} == {ctrl_value}) {{"));
            self.indent += 1;
            if !loop_frames.is_empty() {
                self.line(&format!("uint32_t tsp_target = {ctrl_loop_var};"));
            }
            self.line(&format!("{ctrl_var} = 0;"));
            for (loop_index, uid) in &loop_frames {
                let outer_try = self
                    .frames
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(index, frame)| {
                        if index <= *loop_index {
                            return None;
                        }
                        match frame {
                            ControlFrame::Try { finally_label, .. } => {
                                Some((index, finally_label.clone()))
                            }
                            _ => None,
                        }
                    });
                self.line(&format!("if (tsp_target == {uid}u) {{"));
                self.indent += 1;
                if let Some((outer_index, outer_label)) = outer_try {
                    if let Some(ControlFrame::Try { ctrl_used, .. }) =
                        self.frames.get_mut(outer_index)
                    {
                        *ctrl_used = true;
                    }
                    self.line(&format!("{ctrl_var} = {ctrl_value};"));
                    self.line(&format!("{ctrl_loop_var} = {uid}u;"));
                    self.line(&format!("goto {outer_label};"));
                } else {
                    if let Some(ControlFrame::Loop {
                        break_label,
                        continue_label,
                        break_used,
                        continue_used,
                        ..
                    }) = self.frames.get_mut(*loop_index)
                    {
                        let label = if is_break {
                            *break_used = true;
                            break_label.clone()
                        } else {
                            *continue_used = true;
                            continue_label.clone()
                        };
                        self.line(&format!("goto {label};"));
                    } else {
                        self.line("tsp_trap(\"unresolved loop control target\");");
                    }
                }
                self.indent -= 1;
                self.line("}");
            }
            self.line("tsp_trap(\"unresolved loop control target\");");
            self.indent -= 1;
            self.line("}");
        }

        self.indent -= 1;
        self.line("}");
    }
}
