//! Core expression dispatch and argument evaluation.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;

impl Evaluator<'_> {
    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    pub(super) fn eval_expr(
        &mut self,
        frame: &mut Frame,
        expr: &CoreExpr,
    ) -> EvalResult<RuntimeValue> {
        self.tick()?;
        match &expr.kind {
            CoreExprKind::Const(value) => Ok(eval_const(value)),
            CoreExprKind::Local(local) => frame.get_local(*local).map_err(Signal::Error),
            CoreExprKind::Global(global) => self.ensure_global(*global, true),
            CoreExprKind::FuncRef(func) => Ok(RuntimeValue::Closure {
                func: *func,
                captures: Vec::new(),
            }),
            CoreExprKind::ClassRef(class) => {
                self.ensure_class_static(*class)?;
                Ok(self.class_ref(*class))
            }
            CoreExprKind::This => Ok(frame.this.clone()),
            CoreExprKind::Super => Ok(self.super_value(&frame.this, frame.owner)),
            CoreExprKind::StdBuiltin { module, name } => Ok(RuntimeValue::builtin(module, name)),
            CoreExprKind::IsArray(value) => {
                let value = self.eval_expr(frame, value)?;
                Ok(RuntimeValue::Bool(matches!(value, RuntimeValue::Array(_))))
            }
            CoreExprKind::Unary { op, operand } => {
                let value = self.eval_expr(frame, operand)?;
                self.eval_unary(*op, value)
            }
            CoreExprKind::Binary { op, left, right } => self.eval_binary(frame, *op, left, right),
            CoreExprKind::Call { callee, args } => self.eval_call(frame, callee, args),
            CoreExprKind::CallCap { callee, args, .. } => self.eval_call(frame, callee, args),
            CoreExprKind::CallEffect { callee, args, .. } => self.eval_call(frame, callee, args),
            CoreExprKind::PerformEffect { .. } => Err(Signal::Error(EvalError::Trap(
                "control-flow effects cannot run in compile-time macros".to_string(),
            ))),
            CoreExprKind::ResumeEffect { .. } => Err(Signal::Error(EvalError::Trap(
                "effect resume cannot run in compile-time macros".to_string(),
            ))),
            CoreExprKind::EffectControlValue { .. } => Err(Signal::Error(EvalError::Trap(
                "control-flow effects cannot run in compile-time macros".to_string(),
            ))),
            CoreExprKind::Spread { value, .. } => self.eval_expr(frame, value),
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => self.eval_call_method(frame, object, method, *optional, args),
            CoreExprKind::CallMethodCap {
                object,
                method,
                optional,
                args,
                ..
            } => self.eval_call_method(frame, object, method, *optional, args),
            CoreExprKind::NewValue {
                callee,
                args,
                targets,
            } => {
                let value = self.eval_expr(frame, callee)?;
                let args = self.eval_args(frame, args)?;
                let class = match value {
                    RuntimeValue::Object(handle) => {
                        let object = handle.borrow();
                        if matches!(object.internal, InternalState::ClassRef { .. }) {
                            object.class
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
                .ok_or_else(|| {
                    Signal::Error(EvalError::Trap("value is not constructible".into()))
                })?;
                let (_, ctor) = targets.iter().find(|(id, _)| *id == class).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(
                        "no matching constructor for class value".into(),
                    ))
                })?;
                let args = if ctor.is_some() { args } else { Vec::new() };
                self.construct(class, *ctor, args).map_err(Signal::Error)
            }
            CoreExprKind::NewValueCap {
                callee,
                args,
                targets,
                ..
            } => {
                let value = self.eval_expr(frame, callee)?;
                let args = self.eval_args(frame, args)?;
                let class = match value {
                    RuntimeValue::Object(handle) => {
                        let object = handle.borrow();
                        if matches!(object.internal, InternalState::ClassRef { .. }) {
                            object.class
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
                .ok_or_else(|| {
                    Signal::Error(EvalError::Trap("value is not constructible".into()))
                })?;
                let (_, ctor) = targets.iter().find(|(id, _)| *id == class).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(
                        "no matching constructor for class value".into(),
                    ))
                })?;
                let args = if ctor.is_some() { args } else { Vec::new() };
                self.construct(class, *ctor, args).map_err(Signal::Error)
            }
            CoreExprKind::New {
                class,
                ctor,
                is_super,
                args,
            } => {
                let values = self.eval_args(frame, args)?;
                if *is_super {
                    self.invoke_constructor(*class, *ctor, values, &frame.this)
                        .map_err(Signal::Error)?;
                    if let Some(owner) = frame.owner {
                        self.initialize_fields(owner, &frame.this)?;
                    }
                    Ok(RuntimeValue::Undefined)
                } else {
                    self.construct(*class, *ctor, values).map_err(Signal::Error)
                }
            }
            CoreExprKind::NewCap {
                class,
                ctor,
                is_super,
                args,
                ..
            } => {
                let values = self.eval_args(frame, args)?;
                if *is_super {
                    self.invoke_constructor(*class, *ctor, values, &frame.this)
                        .map_err(Signal::Error)?;
                    if let Some(owner) = frame.owner {
                        self.initialize_fields(owner, &frame.this)?;
                    }
                    Ok(RuntimeValue::Undefined)
                } else {
                    self.construct(*class, *ctor, values).map_err(Signal::Error)
                }
            }
            CoreExprKind::Capability { .. } => Err(Signal::Error(EvalError::Trap(
                "injected capability is unavailable during macro evaluation".into(),
            ))),
            CoreExprKind::MemberGet {
                object,
                member,
                optional,
            } => self.eval_member_get(frame, object, member, *optional),
            CoreExprKind::MethodGroup {
                object,
                slots,
                optional,
            } => {
                let receiver = self.eval_expr(frame, object)?;
                if receiver.is_nullish() {
                    if *optional {
                        return Ok(RuntimeValue::Undefined);
                    }
                    return Err(Signal::Error(EvalError::Trap(
                        "cannot bind a method of null or undefined".into(),
                    )));
                }
                Ok(RuntimeValue::bound_method(receiver, slots.clone()))
            }
            CoreExprKind::IndexGet {
                object,
                index,
                optional,
            } => self.eval_index_get(frame, object, index, *optional),
            CoreExprKind::MakeArray(elements) => {
                Ok(RuntimeValue::array(self.eval_args(frame, elements)?))
            }
            CoreExprKind::MakeTuple { elements, .. } => {
                Ok(RuntimeValue::tuple(self.eval_args(frame, elements)?))
            }
            CoreExprKind::MakeClosure { func, captures } => {
                let mut values = Vec::with_capacity(captures.len());
                let capture_info = self
                    .program
                    .function(*func)
                    .map(|function| &function.captures);
                for (index, capture) in captures.iter().enumerate() {
                    let mutable = capture_info
                        .and_then(|info| info.get(index))
                        .is_some_and(|capture| capture.mutable);
                    values.push(
                        frame
                            .capture_local(*capture, mutable)
                            .map_err(Signal::Error)?,
                    );
                }
                if self
                    .program
                    .function(*func)
                    .is_some_and(|function| function.lexical_receiver.is_some())
                {
                    values.push(frame.this.clone());
                }
                Ok(RuntimeValue::Closure {
                    func: *func,
                    captures: values,
                })
            }
            CoreExprKind::MakeEnum {
                enum_id,
                variant,
                payload,
            } => {
                let payload = self.eval_args(frame, payload)?;
                Ok(RuntimeValue::Enum {
                    enum_id: *enum_id,
                    variant: *variant,
                    payload,
                })
            }
            CoreExprKind::EnumTag(value) => {
                let value = self.eval_expr(frame, value)?;
                match value {
                    RuntimeValue::Enum { variant, .. } => Ok(RuntimeValue::Int(variant as i64)),
                    other => Err(Signal::Error(EvalError::Trap(format!(
                        "EnumTag expects an enum, got {}",
                        other.type_name()
                    )))),
                }
            }
            CoreExprKind::EnumField { value, index } => {
                let value = self.eval_expr(frame, value)?;
                match value {
                    RuntimeValue::Enum { payload, .. } => Ok(payload
                        .get(*index)
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined)),
                    other => Err(Signal::Error(EvalError::Trap(format!(
                        "EnumField expects an enum, got {}",
                        other.type_name()
                    )))),
                }
            }
            CoreExprKind::InstanceOf { value, target } => {
                let value = self.eval_expr(frame, value)?;
                Ok(RuntimeValue::Bool(self.matches_type(&value, target)))
            }
            CoreExprKind::CheckedCast { value, target } => {
                let value = self.eval_expr(frame, value)?;
                if self.matches_type(&value, target) {
                    Ok(value)
                } else {
                    Err(Signal::Error(EvalError::Trap(format!(
                        "checked cast failed: {} does not match {:?}",
                        value.type_name(),
                        target
                    ))))
                }
            }
            CoreExprKind::Await(value) => {
                if !self.capabilities.allow_async {
                    return Err(Signal::Error(EvalError::CapabilityDenied("async")));
                }
                let value = self.eval_expr(frame, value)?;
                match value {
                    RuntimeValue::PromiseResolved(value) => Ok(*value),
                    RuntimeValue::PromiseRejected(reason) => Err(Signal::Throw(*reason)),
                    other => Ok(other),
                }
            }
            CoreExprKind::Yield { delegate, value } => {
                let value = match value {
                    Some(value) => self.eval_expr(frame, value)?,
                    None => RuntimeValue::Undefined,
                };
                if let Some(yields) = frame.yields.as_mut() {
                    if *delegate {
                        match &value {
                            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                                yields.extend(items.borrow().iter().cloned());
                            }
                            other => yields.push(other.clone()),
                        }
                    } else {
                        yields.push(value.clone());
                    }
                }
                Ok(value)
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let condition = self.eval_expr(frame, cond)?;
                if condition.is_truthy() {
                    self.eval_expr(frame, then_expr)
                } else {
                    self.eval_expr(frame, else_expr)
                }
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.exec_stmts(frame, stmts)?;
                self.eval_expr(frame, tail)
            }
        }
    }

    pub(super) fn eval_args(
        &mut self,
        frame: &mut Frame,
        args: &[CoreExpr],
    ) -> EvalResult<Vec<RuntimeValue>> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            if let CoreExprKind::Spread { value, .. } = &arg.kind {
                let spread = self.eval_expr(frame, value)?;
                match spread {
                    RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                        values.extend(items.borrow().iter().cloned());
                    }
                    RuntimeValue::String(text) => {
                        values.extend(text.chars().map(|ch| RuntimeValue::String(ch.to_string())));
                    }
                    other => {
                        return Err(Signal::Error(EvalError::Trap(format!(
                            "cannot spread {} in call",
                            other.type_name()
                        ))));
                    }
                }
            } else {
                values.push(self.eval_expr(frame, arg)?);
            }
        }
        Ok(values)
    }
}
