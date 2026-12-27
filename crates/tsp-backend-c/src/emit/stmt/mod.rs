//! Statement emission for all ten [`CoreStmt`] shapes.
//!
//! `try/catch/finally` uses explicit `TspResult` checks with shared cleanup
//! labels instead of `setjmp`/`longjmp`.  Loops use readable labels so
//! `break`/`continue` can cross any number of `try` boundaries via the
//! function-wide `tsp_ctrl` / `tsp_ctrl_loop` state.

use tsp_ir::{CoreExpr, CoreExprKind, CoreStmt, CoreTarget, LocalId};

mod control;
mod disposal;
mod loops;

use super::{c_string_literal, CEmitter};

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
                if matches!(object.kind, CoreExprKind::Super) {
                    let Some(base) = self.super_base() else {
                        self.line(
                            "tsp_trap(\"cannot assign a super member without a base class\");",
                        );
                        return;
                    };
                    let receiver = self.current_self_expr();
                    let value_temp = self.alloc_temp();
                    self.emit_expr(value, value_temp);
                    self.line(&format!(
                        "tsp_member_set_super({receiver}, &tsp_class_meta_{}, {}, slots[{value_temp}]);",
                        base.0,
                        c_string_literal(member)
                    ));
                    return;
                }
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
}
