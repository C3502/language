//! Return, break, continue, and pending-error control-flow emission.

use tsp_ir::{CoreExpr, LoopId};

use super::CEmitter;
use crate::emit::ControlFrame;

impl CEmitter<'_> {
    pub(crate) fn emit_pending_jump(&mut self) {
        if self.frames.is_empty() {
            if let Some(label) = self.effect_driver_error_label.clone() {
                self.line("if (tsp_error_pending()) {");
                self.indent += 1;
                self.line(&format!("goto {label};"));
                self.indent -= 1;
                self.line("}");
                return;
            }
        }
        let try_index =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Try { .. } => Some(index),
                    _ => None,
                });
        let use_finally_target = self
            .finally_error_target
            .as_ref()
            .is_some_and(|target| try_index.is_none_or(|index| index < target.frame_depth));
        if use_finally_target {
            let target = self
                .finally_error_target
                .as_mut()
                .expect("finally error target");
            target.used = true;
            let label = target.label.clone();
            self.line("if (tsp_error_pending()) {");
            self.indent += 1;
            self.line(&format!("goto {label};"));
            self.indent -= 1;
            self.line("}");
            return;
        }
        if let Some(try_index) = try_index {
            if let ControlFrame::Try {
                finally_label,
                check_label,
                ctrl_used,
                check_used,
                in_catch,
                ..
            } = &mut self.frames[try_index]
            {
                let label = if *in_catch {
                    *ctrl_used = true;
                    finally_label.clone()
                } else {
                    *check_used = true;
                    check_label.clone()
                };
                self.line("if (tsp_error_pending()) {");
                self.indent += 1;
                self.line(&format!("goto {label};"));
                self.indent -= 1;
                self.line("}");
                return;
            }
        }
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        if self.current_is_async_gen {
            self.line("async_gen->state = -1;");
            self.line("*status = TSP_ASYNC_GEN_DONE;");
            self.line("return tsp_undefined();");
        } else if self.current_is_generator {
            self.line("generator->state = -1;");
            self.line("*done = true;");
            self.line("return tsp_undefined();");
        } else if self.current_is_async_sm {
            self.line("async_frame->state = -1;");
            self.line("*suspended = false;");
            self.line("return tsp_undefined();");
        } else if self.current_is_async {
            self.line("tsp_return_value = tsp_async_return(tsp_undefined());");
            self.line("tsp_gc_pop_roots(&root_frame);");
            self.line("return tsp_return_value;");
        } else {
            self.line("tsp_gc_pop_roots(&root_frame);");
            self.line("return tsp_undefined();");
        }
        self.indent -= 1;
        self.line("}");
    }

    pub(super) fn emit_return(&mut self, value: Option<&CoreExpr>) {
        let mut value_temp = value.map(|expr| {
            let temp = self.alloc_temp();
            self.emit_expr(expr, temp);
            temp
        });
        if self.current_effect_driver.is_some() {
            // Driver helpers borrow the enclosing state-machine slots rather
            // than owning a separate root frame. A source `return` here exits
            // the generated C driver; caller code turns the retained control
            // value into the real function-level return. A handler that
            // returns without calling `resume` aborts the suspended try body
            // first so its inner `using`/`finally` cleanup still runs.
            self.line("if (!tsp_effect_resumed) { (void)tsp_effect_abort(tsp_effect_body_arg); }");
            if let Some(temp) = value_temp {
                self.line(&format!("return slots[{temp}];"));
            } else {
                self.line("return tsp_undefined();");
            }
            return;
        }
        // An ordinary return must not clear a language-level pending error.
        // A return emitted while evaluating a finally body is the explicit
        // exception: it overrides the exception being unwound.
        if self.current_is_async_gen {
            let temp = value_temp.unwrap_or_else(|| {
                let temp = self.alloc_temp();
                self.line(&format!("slots[{temp}] = tsp_undefined();"));
                temp
            });
            if self.finally_depth == 0 {
                self.emit_pending_jump();
            } else {
                self.line("(void)tsp_try_take();");
            }
            // AsyncGenerator completion awaits the return operand before any
            // enclosing `finally` runs, and a rejection is catchable there.
            self.emit_async_gen_await_slot(temp);
            value_temp = Some(temp);
        } else {
            if self.finally_depth == 0 {
                self.emit_pending_jump();
            } else {
                self.line("(void)tsp_try_take();");
            }
        }
        let control_slot = self.locals;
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
            match value_temp {
                Some(temp) => {
                    self.line(&format!("slots[{control_slot}] = slots[{temp}];"));
                }
                None => {
                    self.line(&format!("slots[{control_slot}] = tsp_undefined();"));
                }
            }
            self.needs_ctrl = true;
            let ctrl_var = self.ctrl_var();
            self.line(&format!("{ctrl_var} = 1;"));
            self.line(&format!("goto {finally_label};"));
        } else if let Some(temp) = value_temp {
            if self.current_is_async_gen {
                self.line("async_gen->state = -1;");
                self.line("*status = TSP_ASYNC_GEN_DONE;");
                self.line(&format!("return slots[{temp}];"));
            } else if self.current_is_generator {
                self.line("generator->state = -1;");
                self.line("*done = true;");
                self.line(&format!("return slots[{temp}];"));
            } else if self.current_is_async_sm {
                self.line("async_frame->state = -1;");
                self.line("*suspended = false;");
                self.line(&format!("return slots[{temp}];"));
            } else {
                if self.current_is_async {
                    self.line(&format!(
                        "tsp_return_value = tsp_async_return(slots[{temp}]);"
                    ));
                } else {
                    self.line(&format!("TspValue tsp_return_value = slots[{temp}];"));
                }
                self.line("tsp_gc_pop_roots(&root_frame);");
                self.line("return tsp_return_value;");
            }
        } else if self.current_is_async_gen {
            self.line("async_gen->state = -1;");
            self.line("*status = TSP_ASYNC_GEN_DONE;");
            self.line("return tsp_undefined();");
        } else if self.current_is_generator {
            self.line("generator->state = -1;");
            self.line("*done = true;");
            self.line("return tsp_undefined();");
        } else if self.current_is_async_sm {
            self.line("async_frame->state = -1;");
            self.line("*suspended = false;");
            self.line("return tsp_undefined();");
        } else if self.current_is_async {
            self.line("tsp_return_value = tsp_async_return(tsp_undefined());");
            self.line("tsp_gc_pop_roots(&root_frame);");
            self.line("return tsp_return_value;");
        } else {
            self.line("tsp_gc_pop_roots(&root_frame);");
            self.line("return tsp_undefined();");
        }
    }

    pub(crate) fn emit_loop_control(&mut self, target: Option<LoopId>, is_break: bool) {
        let Some((loop_index, loop_uid)) =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Loop { id, uid, .. }
                        if target.is_none() || target == Some(*id) =>
                    {
                        Some((index, *uid))
                    }
                    _ => None,
                })
        else {
            // The target loop lives outside this generated frame (a synthetic
            // try body stepper or an effect handler driver). Raise a non-local
            // control marker that the enclosing try-effect boundary turns back
            // into a real break/continue.
            if let Some(target) = target {
                if self.current_effect_driver.is_some() {
                    self.line(
                        "if (!tsp_effect_resumed) { (void)tsp_effect_abort(tsp_effect_body_arg); }",
                    );
                }
                let kind = if is_break { 2 } else { 3 };
                self.line(&format!("tsp_effect_raise_jump({}, {}u);", kind, target.0));
                self.emit_pending_jump();
                return;
            }
            let what = if is_break { "break" } else { "continue" };
            self.line(&format!("tsp_trap(\"{what} outside loop\");"));
            return;
        };
        let try_index = self
            .frames
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, frame)| {
                if index > loop_index && matches!(frame, ControlFrame::Try { .. }) {
                    Some(index)
                } else {
                    None
                }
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
            let ctrl = if is_break { 2 } else { 3 };
            self.needs_ctrl = true;
            self.needs_ctrl_loop = true;
            let ctrl_var = self.ctrl_var();
            let ctrl_loop_var = self.ctrl_loop_var();
            self.line(&format!("{ctrl_var} = {ctrl};"));
            self.line(&format!("{ctrl_loop_var} = {loop_uid}u;"));
            self.line(&format!("goto {finally_label};"));
            return;
        }
        let label = match self.frames.get_mut(loop_index) {
            Some(ControlFrame::Loop {
                break_label,
                continue_label,
                break_used,
                continue_used,
                ..
            }) => {
                if is_break {
                    *break_used = true;
                    break_label.clone()
                } else {
                    *continue_used = true;
                    continue_label.clone()
                }
            }
            _ => {
                let what = if is_break { "break" } else { "continue" };
                self.line(&format!("tsp_trap(\"{what} outside loop\");"));
                return;
            }
        };
        self.line(&format!("goto {label};"));
    }
}
