//! Statement emission for all ten [`CoreStmt`] shapes.
//!
//! `try/catch/finally` uses explicit `TspResult` checks with shared cleanup
//! labels instead of `setjmp`/`longjmp`.  Loops use readable labels so
//! `break`/`continue` can cross any number of `try` boundaries via the
//! function-wide `tsp_ctrl` / `tsp_ctrl_loop` state.

use tsp_ir::{CoreExpr, CoreStmt, CoreTarget, LocalId, LoopId};

use super::{c_string_literal, CEmitter, ControlFrame};

impl CEmitter<'_> {
    pub(crate) fn emit_stmt(&mut self, stmt: &CoreStmt) {
        match stmt {
            CoreStmt::Let { local, init, .. } => self.emit_let(*local, init.as_ref()),
            CoreStmt::Assign { target, value } => self.emit_assign(target, value),
            CoreStmt::Expr(expr) => self.emit_expr_statement(expr),
            CoreStmt::Block(stmts) => {
                self.line("{");
                self.indent += 1;
                for stmt in stmts {
                    self.emit_stmt(stmt);
                }
                self.indent -= 1;
                self.line("}");
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => self.emit_if(cond, then_branch, else_branch),
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => self.emit_loop(*id, cond.as_ref(), body, step),
            CoreStmt::Break(target) => self.emit_loop_control(*target, true),
            CoreStmt::Continue(target) => self.emit_loop_control(*target, false),
            CoreStmt::Try {
                body,
                catch_local,
                catch_body,
                finally_body,
            } => self.emit_try(
                body,
                catch_local.as_ref().map(|(local, _)| *local),
                catch_body,
                finally_body,
            ),
            CoreStmt::Return(value) => self.emit_return(value.as_ref()),
            CoreStmt::Trap { message, .. } => {
                self.line(&format!("tsp_trap({});", c_string_literal(message)));
            }
        }
    }

    fn emit_let(&mut self, local: LocalId, init: Option<&CoreExpr>) {
        let is_boxed = self.boxed_locals.contains(&local);
        let is_capture = self.capture_locals.contains(&local);
        if is_boxed && is_capture {
            match init {
                Some(expr) => {
                    let temp = self.alloc_temp();
                    self.emit_expr(expr, temp);
                    self.line(&format!("tsp_box_set(slots[{}], slots[{temp}]);", local.0));
                }
                None => {
                    self.line(&format!(
                        "tsp_box_set(slots[{}], tsp_undefined());",
                        local.0
                    ));
                }
            }
        } else if is_boxed {
            match init {
                Some(expr) => {
                    let temp = self.alloc_temp();
                    self.emit_expr(expr, temp);
                    self.line(&format!("slots[{}] = tsp_box_new(slots[{temp}]);", local.0));
                }
                None => {
                    self.line(&format!(
                        "slots[{}] = tsp_box_new(tsp_undefined());",
                        local.0
                    ));
                }
            }
        } else {
            match init {
                Some(expr) => self.emit_expr(expr, local.0 as usize),
                None => self.line(&format!("slots[{}] = tsp_undefined();", local.0)),
            }
        }
    }

    fn emit_assign(&mut self, target: &CoreTarget, value: &CoreExpr) {
        match target {
            CoreTarget::Local(local) => {
                if self.boxed_locals.contains(local) {
                    let temp = self.alloc_temp();
                    self.emit_expr(value, temp);
                    self.line(&format!("tsp_box_set(slots[{}], slots[{temp}]);", local.0));
                } else {
                    self.emit_expr(value, local.0 as usize);
                }
            }
            CoreTarget::Global(global) => {
                let temp = self.alloc_temp();
                self.emit_expr(value, temp);
                self.line(&format!("tsp_globals[{}] = slots[{temp}];", global.0));
            }
            CoreTarget::Member { object, member } => {
                let object_temp = self.alloc_temp();
                self.emit_expr(object, object_temp);
                let value_temp = self.alloc_temp();
                self.emit_expr(value, value_temp);
                self.line(&format!(
                    "tsp_member_set(slots[{object_temp}], {}, slots[{value_temp}]);",
                    c_string_literal(member)
                ));
            }
            CoreTarget::Index { object, index } => {
                let object_temp = self.alloc_temp();
                self.emit_expr(object, object_temp);
                let index_temp = self.alloc_temp();
                self.emit_expr(index, index_temp);
                let value_temp = self.alloc_temp();
                self.emit_expr(value, value_temp);
                self.line(&format!(
                    "tsp_index_set(slots[{object_temp}], slots[{index_temp}], slots[{value_temp}]);"
                ));
            }
        }
    }

    fn emit_if(&mut self, cond: &CoreExpr, then_branch: &[CoreStmt], else_branch: &[CoreStmt]) {
        let cond_temp = self.alloc_temp();
        self.emit_expr(cond, cond_temp);
        self.line(&format!("if (tsp_truthy(slots[{cond_temp}])) {{"));
        self.indent += 1;
        for stmt in then_branch {
            self.emit_stmt(stmt);
        }
        self.indent -= 1;
        if else_branch.is_empty() {
            self.line("}");
        } else {
            self.line("} else {");
            self.indent += 1;
            for stmt in else_branch {
                self.emit_stmt(stmt);
            }
            self.indent -= 1;
            self.line("}");
        }
    }

    pub(crate) fn emit_pending_jump(&mut self) {
        let try_index =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Try { .. } => Some(index),
                    _ => None,
                });
        if let Some(try_index) = try_index {
            let (label, in_catch) = match &mut self.frames[try_index] {
                ControlFrame::Try {
                    finally_label,
                    check_label,
                    ctrl_used,
                    check_used,
                    in_catch,
                } => {
                    if *in_catch {
                        *ctrl_used = true;
                        (finally_label.clone(), true)
                    } else {
                        *check_used = true;
                        (check_label.clone(), false)
                    }
                }
                _ => unreachable!(),
            };
            let _ = in_catch;
            self.line("if (tsp_error_pending()) {");
            self.indent += 1;
            self.line(&format!("goto {label};"));
            self.indent -= 1;
            self.line("}");
            return;
        }
        self.line("if (tsp_error_pending()) {");
        self.indent += 1;
        if self.current_is_generator {
            self.line("generator->state = -1;");
            self.line("*done = true;");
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

    fn emit_return(&mut self, value: Option<&CoreExpr>) {
        let value_temp = value.map(|expr| {
            let temp = self.alloc_temp();
            self.emit_expr(expr, temp);
            temp
        });
        self.line("(void)tsp_try_take();");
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
        if let Some(try_index) = try_index {
            let finally_label = match &mut self.frames[try_index] {
                ControlFrame::Try {
                    finally_label,
                    ctrl_used,
                    ..
                } => {
                    *ctrl_used = true;
                    finally_label.clone()
                }
                _ => unreachable!(),
            };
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
            if self.current_is_generator {
                self.line("generator->state = -1;");
                self.line("*done = true;");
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
        } else if self.current_is_generator {
            self.line("generator->state = -1;");
            self.line("*done = true;");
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

    fn emit_loop_control(&mut self, target: Option<LoopId>, is_break: bool) {
        let loop_index =
            self.frames
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, frame)| match frame {
                    ControlFrame::Loop { id, .. } if target.is_none() || target == Some(*id) => {
                        Some(index)
                    }
                    _ => None,
                });
        let Some(loop_index) = loop_index else {
            let what = if is_break { "break" } else { "continue" };
            self.line(&format!("tsp_trap(\"{what} outside loop\");"));
            return;
        };
        let loop_uid = match &self.frames[loop_index] {
            ControlFrame::Loop { uid, .. } => *uid,
            _ => unreachable!(),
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
        if let Some(try_index) = try_index {
            let finally_label = match &mut self.frames[try_index] {
                ControlFrame::Try {
                    finally_label,
                    ctrl_used,
                    ..
                } => {
                    *ctrl_used = true;
                    finally_label.clone()
                }
                _ => unreachable!(),
            };
            let ctrl = if is_break { 2 } else { 3 };
            self.needs_ctrl = true;
            self.needs_ctrl_loop = true;
            let ctrl_var = self.ctrl_var();
            let ctrl_loop_var = self.ctrl_loop_var();
            self.line(&format!("{ctrl_var} = {ctrl};"));
            self.line(&format!("{ctrl_loop_var} = {loop_uid}u;"));
            self.line(&format!("goto {finally_label};"));
        } else {
            let label = match &mut self.frames[loop_index] {
                ControlFrame::Loop {
                    break_label,
                    continue_label,
                    break_used,
                    continue_used,
                    ..
                } => {
                    if is_break {
                        *break_used = true;
                        break_label.clone()
                    } else {
                        *continue_used = true;
                        continue_label.clone()
                    }
                }
                _ => unreachable!(),
            };
            self.line(&format!("goto {label};"));
        }
    }

    fn emit_loop(
        &mut self,
        id: LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) {
        let uid = self.loop_counter;
        self.loop_counter += 1;
        let cond_label = format!("tsp_loop_{uid}_cond");
        let break_label = format!("tsp_loop_{uid}_break");
        let continue_label = format!("tsp_loop_{uid}_continue");
        self.frames.push(ControlFrame::Loop {
            id,
            uid,
            break_label: break_label.clone(),
            continue_label: continue_label.clone(),
            break_used: false,
            continue_used: false,
        });

        let head_code = match cond {
            Some(cond_expr) => self.capture_output(|this| {
                let temp = this.alloc_temp();
                this.emit_expr(cond_expr, temp);
                this.line(&format!(
                    "if (!tsp_truthy(slots[{temp}])) {{ goto {break_label}; }}"
                ));
            }),
            None => String::new(),
        };
        let body_code = self.capture_output(|this| {
            for stmt in body {
                this.emit_stmt(stmt);
            }
        });
        let step_code = self.capture_output(|this| {
            for stmt in step {
                this.emit_stmt(stmt);
            }
        });

        let frame = self.frames.pop().expect("loop frame must be present");
        let (break_used, continue_used) = match frame {
            ControlFrame::Loop {
                break_used,
                continue_used,
                ..
            } => (break_used, continue_used),
            _ => unreachable!(),
        };

        self.line(&format!("{cond_label}: ;"));
        self.out.push_str(&head_code);
        self.out.push_str(&body_code);
        if continue_used {
            self.line(&format!("{continue_label}: ;"));
        }
        self.out.push_str(&step_code);
        self.line(&format!("goto {cond_label};"));
        if cond.is_some() || break_used {
            self.line(&format!("{break_label}: ;"));
        }
    }

    fn emit_try(
        &mut self,
        body: &[CoreStmt],
        catch_local: Option<LocalId>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
    ) {
        let try_id = self.label_counter;
        self.label_counter += 1;
        let result_name = format!("tsp_try_result_{try_id}");
        let check_label = format!("tsp_try_check_{try_id}");
        let finally_label = self.fresh_label("try_finally");
        self.frames.push(ControlFrame::Try {
            finally_label: finally_label.clone(),
            check_label: check_label.clone(),
            ctrl_used: false,
            check_used: false,
            in_catch: false,
        });
        for stmt in body {
            self.emit_stmt(stmt);
        }

        let check_used = match self.frames.last() {
            Some(ControlFrame::Try { check_used, .. }) => *check_used,
            _ => false,
        };
        if check_used {
            self.line(&format!("{check_label}: ;"));
        }
        let err_slot = if self.current_is_generator {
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
        self.indent -= 1;
        self.line("}");

        let frame = self.frames.pop().expect("try frame must be present");
        let ctrl_used = match frame {
            ControlFrame::Try { ctrl_used, .. } => ctrl_used,
            _ => unreachable!(),
        };
        if ctrl_used {
            self.line(&format!("{finally_label}: ;"));
            for stmt in finally_body {
                self.emit_stmt(stmt);
            }
            self.emit_try_dispatch();
        } else {
            for stmt in finally_body {
                self.emit_stmt(stmt);
            }
        }
        self.emit_pending_jump();
    }

    fn emit_try_dispatch(&mut self) {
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
            if self.current_is_generator {
                self.line(&format!("{ctrl_var} = 0;"));
                self.line("generator->state = -1;");
                self.line("*done = true;");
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

        if self.current_is_generator {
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
                self.line("generator->state = -1;");
                self.line("*done = true;");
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
                    let label = match &mut self.frames[*loop_index] {
                        ControlFrame::Loop {
                            break_label,
                            continue_label,
                            break_used,
                            continue_used,
                            ..
                        } => {
                            if is_break {
                                *break_used = true;
                                break_label.clone()
                            } else {
                                *continue_used = true;
                                continue_label.clone()
                            }
                        }
                        _ => unreachable!(),
                    };
                    self.line(&format!("goto {label};"));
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
