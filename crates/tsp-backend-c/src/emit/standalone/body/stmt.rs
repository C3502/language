//! Statement, return, and loop lowering for the standalone body emitter.

use tsp_ir::{CoreConst, CoreExpr, CoreExprKind, CoreStmt, CoreTarget, LoopId};

use super::super::super::c_string_literal;
use super::super::emit_c::global_name;
use super::super::types::{array_elem_kind, array_suffix, ValueKind};
use super::BodyEmitter;
use super::LoopEmit;

impl<'a> BodyEmitter<'a> {
    pub(crate) fn capture_output(
        &mut self,
        emit: impl FnOnce(&mut Self) -> Option<()>,
    ) -> Option<String> {
        let saved_output = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let result = emit(self);
        let generated = std::mem::replace(&mut self.out, saved_output);
        self.indent = saved_indent;
        result.map(|()| generated)
    }

    pub(crate) fn emit_stmts(&mut self, stmts: &[CoreStmt]) -> Option<()> {
        stmts.iter().try_for_each(|stmt| self.emit_stmt(stmt))
    }

    pub(crate) fn emit_stmt_expr(&mut self, expr: &CoreExpr) -> Option<()> {
        if matches!(
            expr.kind,
            CoreExprKind::CallMethod {
                optional: false,
                ref method,
                ..
            } if method == "pop"
        ) {
            return self.emit_void_expr(expr);
        }
        self.emit_expr(expr, None)?;
        Some(())
    }

    pub(crate) fn emit_stmt(&mut self, stmt: &CoreStmt) -> Option<()> {
        match stmt {
            CoreStmt::Let { local, init, .. } => {
                let init = init.as_ref()?;
                let kind = *self.locals.get(local)?;
                if self.expr_kind(init)? != kind {
                    return None;
                }
                self.emit_expr(init, Some(&format!("v{}", local.0)))?;
            }
            CoreStmt::Assign { target, value } => {
                let value_kind = self.expr_kind(value)?;
                match target {
                    CoreTarget::Local(local) => {
                        if *self.locals.get(local)? != value_kind {
                            return None;
                        }
                        self.emit_expr(value, Some(&format!("v{}", local.0)))?;
                    }
                    CoreTarget::Global(global) => {
                        if *self.solution.globals.get(global)? != value_kind {
                            return None;
                        }
                        self.emit_expr(value, Some(&global_name(*global)))?;
                    }
                    CoreTarget::Member { object, member } => {
                        let ValueKind::Class(class) = self.expr_kind(object)? else {
                            return None;
                        };
                        let field_kind = self.field_info(class, member)?.kind;
                        if field_kind != value_kind {
                            return None;
                        }
                        if field_kind == ValueKind::String
                            && !matches!(value.kind, CoreExprKind::Const(CoreConst::String(_)))
                        {
                            return None;
                        }
                        let field = self.field_index(class, member)?;
                        let receiver = self.emit_value(object)?;
                        self.emit_expr(value, Some(&format!("{receiver}->f{field}")))?;
                    }
                    CoreTarget::Index { object, index } => {
                        let ValueKind::Array(elem) = self.expr_kind(object)? else {
                            return None;
                        };
                        if self.expr_kind(index)? != ValueKind::Int
                            || value_kind != array_elem_kind(elem)
                        {
                            return None;
                        }
                        let receiver = self.emit_value(object)?;
                        let index_value = self.emit_value(index)?;
                        let value = self.emit_value(value)?;
                        self.line(&format!(
                            "tsp_sa_arr_{}_set({receiver}, {index_value}, {value});",
                            array_suffix(elem)
                        ));
                    }
                }
            }
            CoreStmt::Expr(expr) => self.emit_stmt_expr(expr)?,
            CoreStmt::Block(stmts) => {
                self.line("{");
                self.indent += 1;
                self.emit_stmts(stmts)?;
                self.indent -= 1;
                self.line("}");
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let condition = self.emit_value(cond)?;
                let condition_kind = self.expr_kind(cond)?;
                self.line(&format!("if ({}) {{", condition_kind.truthy_c(&condition)?));
                self.indent += 1;
                self.emit_stmts(then_branch)?;
                self.indent -= 1;
                if else_branch.is_empty() {
                    self.line("}");
                } else {
                    self.line("} else {");
                    self.indent += 1;
                    self.emit_stmts(else_branch)?;
                    self.indent -= 1;
                    self.line("}");
                }
            }
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => self.emit_loop(*id, cond.as_ref(), body, step)?,
            CoreStmt::Break(target) => self.emit_loop_control(*target, true)?,
            CoreStmt::Continue(target) => self.emit_loop_control(*target, false)?,
            CoreStmt::Return(value) => self.emit_return(value.as_ref())?,
            CoreStmt::Trap { message, .. } => {
                self.line(&format!("tsp_sa_trap({});", c_string_literal(message)));
            }
            CoreStmt::Try { .. } | CoreStmt::Throw(_) => return None,
        }
        Some(())
    }

    pub(crate) fn emit_return(&mut self, value: Option<&CoreExpr>) -> Option<()> {
        if self.is_constructor {
            match value {
                None => self.line("return self;"),
                Some(value) if matches!(value.kind, CoreExprKind::This) => {
                    self.line("return self;");
                }
                _ => return None,
            }
            return Some(());
        }
        match self.return_kind {
            ValueKind::Void => {
                if let Some(value) = value {
                    match self.expr_kind(value)? {
                        ValueKind::Void => self.emit_void_expr(value)?,
                        ValueKind::Undefined => {
                            self.emit_expr(value, None)?;
                        }
                        _ => return None,
                    }
                }
                self.line("return;");
            }
            ValueKind::Undefined => {
                if let Some(value) = value {
                    if self.expr_kind(value)? != ValueKind::Undefined {
                        return None;
                    }
                    self.emit_expr(value, None)?;
                }
                self.line("return UINT8_C(0);");
            }
            expected => {
                let value = value?;
                if self.expr_kind(value)? != expected {
                    return None;
                }
                let value = self.emit_value(value)?;
                self.line(&format!("return {value};"));
            }
        }
        Some(())
    }

    pub(crate) fn emit_loop_control(
        &mut self,
        target: Option<LoopId>,
        is_break: bool,
    ) -> Option<()> {
        let Some(index) = self
            .loops
            .iter()
            .rposition(|loop_emit| target.is_none() || target == Some(loop_emit.id))
        else {
            let message = if is_break {
                "break outside loop"
            } else {
                "continue outside loop"
            };
            self.line(&format!("tsp_sa_trap(\"{message}\");"));
            return Some(());
        };
        let label = if is_break {
            let loop_emit = &mut self.loops[index];
            loop_emit.break_used = true;
            loop_emit.break_label.clone()
        } else {
            let loop_emit = &mut self.loops[index];
            loop_emit.continue_used = true;
            loop_emit.continue_label.clone()
        };
        self.line(&format!("goto {label};"));
        Some(())
    }

    pub(crate) fn emit_loop(
        &mut self,
        id: LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) -> Option<()> {
        let uid = self.loop_counter;
        self.loop_counter += 1;
        let condition_label = format!("tsp_sa_loop_{uid}_condition");
        let break_label = format!("tsp_sa_loop_{uid}_break");
        let continue_label = format!("tsp_sa_loop_{uid}_continue");
        self.loops.push(LoopEmit {
            id,
            break_label: break_label.clone(),
            continue_label: continue_label.clone(),
            break_used: false,
            continue_used: false,
        });

        let head = self.capture_output(|this| {
            if let Some(cond) = cond {
                let condition = this.emit_value(cond)?;
                let kind = this.expr_kind(cond)?;
                let condition = kind.truthy_c(&condition)?;
                this.line(&format!("if (!({condition})) {{"));
                this.indent += 1;
                this.line(&format!("goto {break_label};"));
                this.indent -= 1;
                this.line("}");
            }
            Some(())
        })?;
        let body = self.capture_output(|this| this.emit_stmts(body))?;
        let step = self.capture_output(|this| this.emit_stmts(step))?;
        let loop_emit = self.loops.pop()?;

        self.line(&format!("{condition_label}: ;"));
        self.out.push_str(&head);
        self.out.push_str(&body);
        if loop_emit.continue_used {
            self.line(&format!("{continue_label}: ;"));
        }
        self.out.push_str(&step);
        self.line(&format!("goto {condition_label};"));
        if cond.is_some() || loop_emit.break_used {
            self.line(&format!("{break_label}: ;"));
        }
        Some(())
    }
}
