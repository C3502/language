//! Core statement execution, loops, structured exceptions, and assignment.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::macros::{ast_error, reject_ast_index};
use super::*;
use crate::macro_ast::AstError;

impl Evaluator<'_> {
    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    pub(super) fn exec_stmts(&mut self, frame: &mut Frame, stmts: &[CoreStmt]) -> EvalResult<()> {
        for stmt in stmts {
            self.exec_stmt(frame, stmt)?;
        }
        Ok(())
    }

    pub(super) fn exec_stmt(&mut self, frame: &mut Frame, stmt: &CoreStmt) -> EvalResult<()> {
        self.tick()?;
        match stmt {
            CoreStmt::Let {
                local,
                name: _,
                mutable: _,
                ty: _,
                init,
            } => {
                let value = if let Some(init) = init {
                    self.eval_expr(frame, init)?
                } else {
                    RuntimeValue::Uninitialized
                };
                // A declaration starts a new lexical binding.  In particular,
                // a `let` captured by a closure in a loop must get a fresh cell
                // on every iteration rather than mutating the prior iteration's
                // cell.
                frame.bind_local(*local, value);
                Ok(())
            }
            CoreStmt::Assign { target, value } => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let value = self.eval_expr(frame, value)?;
                self.assign_target(frame, target, value)
            }
            CoreStmt::Expr(expr) => {
                self.eval_expr(frame, expr)?;
                Ok(())
            }
            CoreStmt::Block(stmts) => self.exec_stmts(frame, stmts),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let condition = self.eval_expr(frame, cond)?;
                if condition.is_truthy() {
                    self.exec_stmts(frame, then_branch)
                } else {
                    self.exec_stmts(frame, else_branch)
                }
            }
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => self.exec_loop(frame, *id, cond.as_ref(), body, step),
            CoreStmt::Break(target) => Err(Signal::Break(*target)),
            CoreStmt::Continue(target) => Err(Signal::Continue(*target)),
            CoreStmt::Try {
                body,
                catch_local,
                catch_body,
                finally_body,
                effect,
                disposal: _,
            } => {
                if effect.is_some() {
                    return Err(Signal::Error(EvalError::Trap(
                        "control-flow effects cannot run in compile-time macros".to_string(),
                    )));
                }
                self.exec_try(frame, body, catch_local.clone(), catch_body, finally_body)
            }
            CoreStmt::Return(value) => {
                let value = if let Some(value) = value {
                    self.eval_expr(frame, value)?
                } else {
                    RuntimeValue::Undefined
                };
                Err(Signal::Return(value))
            }
            CoreStmt::Throw(value) => {
                let value = self.eval_expr(frame, value)?;
                Err(Signal::Throw(value))
            }
            CoreStmt::Trap { message, .. } => Err(Signal::Error(EvalError::Trap(message.clone()))),
        }
    }

    pub(super) fn exec_loop(
        &mut self,
        frame: &mut Frame,
        id: LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) -> EvalResult<()> {
        if !self.capabilities.allow_loops {
            return Err(Signal::Error(EvalError::CapabilityDenied("loops")));
        }
        loop {
            self.tick()?;
            if let Some(cond) = cond {
                let condition = self.eval_expr(frame, cond)?;
                if !condition.is_truthy() {
                    return Ok(());
                }
            }
            match self.exec_stmts(frame, body) {
                Ok(()) => {}
                Err(Signal::Break(target)) if target.is_none() || target == Some(id) => {
                    return Ok(());
                }
                Err(Signal::Continue(target)) if target.is_none() || target == Some(id) => {}
                Err(other) => return Err(other),
            }
            match self.exec_stmts(frame, step) {
                Ok(()) => {}
                Err(Signal::Break(target)) if target.is_none() || target == Some(id) => {
                    return Ok(());
                }
                Err(Signal::Continue(target)) if target.is_none() || target == Some(id) => {}
                Err(other) => return Err(other),
            }
        }
    }

    pub(super) fn exec_try(
        &mut self,
        frame: &mut Frame,
        body: &[CoreStmt],
        catch_local: Option<(LocalId, String)>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
    ) -> EvalResult<()> {
        let mut outcome = self.exec_stmts(frame, body);
        if let Some((local, _name)) = catch_local {
            // Only rejected promises (`Throw`) are catchable. Traps are
            // unrecoverable runtime failures and must bypass `try`/`catch`.
            let caught = match &outcome {
                Err(Signal::Throw(value)) => Some(value.clone()),
                _ => None,
            };
            if let Some(value) = caught {
                frame.set_local(local, value);
                outcome = self.exec_stmts(frame, catch_body);
            }
        }
        if !finally_body.is_empty() {
            match self.exec_stmts(frame, finally_body) {
                Ok(()) => {}
                Err(signal) => return Err(signal),
            }
        }
        outcome
    }

    pub(super) fn assign_target(
        &mut self,
        frame: &mut Frame,
        target: &CoreTarget,
        value: RuntimeValue,
    ) -> EvalResult<()> {
        match target {
            CoreTarget::Local(local) => {
                frame.set_local(*local, value);
                Ok(())
            }
            CoreTarget::Global(global) => {
                self.ensure_global(*global, true)?;
                self.globals.insert(*global, value);
                Ok(())
            }
            CoreTarget::Member { object, member } => {
                let receiver = self.eval_expr(frame, object)?;
                if let Some(node) = receiver.ast_handle() {
                    return node
                        .borrow_mut()
                        .set_member(member, value)
                        .map_err(ast_error);
                }
                if let Some(InternalState::Builtin { module, name }) = receiver.internal_state() {
                    if module == "std/ast" {
                        return Err(ast_error(AstError::invalid(
                            format!("{name}.{member}"),
                            "not a writable property",
                        )));
                    }
                }
                let (receiver, start) = match receiver.internal_state() {
                    Some(InternalState::Super { receiver, class }) => (receiver, class),
                    _ => {
                        let class = receiver
                            .as_object()
                            .and_then(|handle| handle.borrow().class);
                        (receiver, class)
                    }
                };
                let setter = format!("set_{member}");
                if let Some(func) = start
                    .and_then(|class| self.find_method(class, &setter, receiver.is_class_ref(), 1))
                {
                    self.invoke_closure(func, Vec::new(), vec![value], receiver)?;
                    return Ok(());
                }
                match receiver {
                    RuntimeValue::Object(handle) => {
                        handle.borrow_mut().set(member.clone(), value);
                        Ok(())
                    }
                    other => Err(Signal::Error(EvalError::Trap(format!(
                        "cannot assign member `{member}` on {}",
                        other.type_name()
                    )))),
                }
            }
            CoreTarget::Index { object, index } => {
                let receiver = self.eval_expr(frame, object)?;
                let key = self.eval_expr(frame, index)?;
                reject_ast_index(&receiver)?;
                match (&receiver, &key) {
                    (RuntimeValue::Object(handle), RuntimeValue::String(name)) => {
                        handle.borrow_mut().set(name.clone(), value);
                        Ok(())
                    }
                    _ => Err(Signal::Error(EvalError::Trap(
                        "indexed assignment is only supported on object values".to_string(),
                    ))),
                }
            }
        }
    }
}
