//! Calls, method dispatch, callbacks, and member/index reads.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::macros::{ast_error, reject_ast_index};
use super::*;
use crate::eval::utf16::{utf16_code_unit_at, utf16_len};

impl Evaluator<'_> {
    pub(super) fn eval_call(
        &mut self,
        frame: &mut Frame,
        callee: &CoreExpr,
        args: &[CoreExpr],
    ) -> EvalResult<RuntimeValue> {
        let function = self.eval_expr(frame, callee)?;
        let values = self.eval_args(frame, args)?;
        // Keep normal evaluation order and fuel accounting while making the
        // original operand spans available to the quote constructor.
        if matches!(
            &callee.kind,
            CoreExprKind::StdBuiltin { module, name }
                if module == "std/ast" && name == "__tsp_quote"
        ) {
            return Ok(Self::quote_fragment(&values, args));
        }
        let args = values;
        match function {
            RuntimeValue::Closure { func, captures } => {
                self.invoke_closure(func, captures, args, RuntimeValue::Undefined)
            }
            RuntimeValue::BoundMethod { receiver, slots } => {
                self.invoke_bound(*receiver, slots, args)
            }
            RuntimeValue::Object(handle) if handle.borrow().class.is_some() => {
                let Some(class) = handle.borrow().class else {
                    return Err(Signal::Error(EvalError::Trap(
                        "object class metadata disappeared".to_string(),
                    )));
                };
                let class = self
                    .program
                    .class(class)
                    .map(|class| class.id)
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap("unknown class reference".to_string()))
                    })?;
                let ctor = self
                    .select_constructor(class, args.len())
                    .map_err(Signal::Error)?;
                self.construct(class, ctor, args).map_err(Signal::Error)
            }
            RuntimeValue::Object(handle) => {
                let (name, module) = {
                    let object = handle.borrow();
                    match &object.internal {
                        InternalState::Builtin { name, module, .. } => {
                            (name.clone(), module.clone())
                        }
                        _ => {
                            return Err(Signal::Error(EvalError::Trap(
                                "value is not callable".to_string(),
                            )))
                        }
                    }
                };
                self.call_builtin(&module, &name, args)
            }
            other => Err(Signal::Error(EvalError::Trap(format!(
                "value of type {} is not callable",
                other.type_name()
            )))),
        }
    }

    pub(super) fn eval_call_method(
        &mut self,
        frame: &mut Frame,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
    ) -> EvalResult<RuntimeValue> {
        let receiver = self.eval_expr(frame, object)?;
        if optional && receiver.is_nullish() {
            return Ok(RuntimeValue::Undefined);
        }
        let values = self.eval_args(frame, args)?;
        self.call_method_value(receiver, method, values, optional)
    }

    pub(super) fn call_method_value(
        &mut self,
        receiver: RuntimeValue,
        method: &str,
        args: Vec<RuntimeValue>,
        optional: bool,
    ) -> EvalResult<RuntimeValue> {
        if optional && receiver.is_nullish() {
            return Ok(RuntimeValue::Undefined);
        }
        if method == "__tsp_for_in_keys" {
            if receiver.is_nullish() {
                return Err(Signal::Error(EvalError::Trap(
                    "cannot call method \"__tsp_for_in_keys\" of null or undefined".to_string(),
                )));
            }
            return Ok(for_in_keys(&receiver));
        }
        if method == "__tsp_dispose_if_present" {
            let class = match &receiver {
                RuntimeValue::Object(handle) => handle.borrow().class,
                _ => None,
            };
            if let Some(class) = class {
                if self.find_method(class, "dispose", false, 0).is_some() {
                    return self.call_instance_method(receiver, "dispose", Vec::new(), Some(class));
                }
            }
            return Ok(RuntimeValue::Undefined);
        }
        if let Some(InternalState::Super { receiver, class }) = receiver.internal_state() {
            let is_static = receiver.is_class_ref();
            if is_static {
                if let Some(class) = class {
                    if let Some(func) = self.find_method_with_args(class, method, true, &args) {
                        return self.invoke_closure(func, Vec::new(), args, receiver);
                    }
                }
                return Err(Signal::Error(EvalError::Trap(format!(
                    "class has no static super method `{method}`"
                ))));
            }
            return self.call_instance_method(receiver, method, args, class);
        }
        if let Some(node) = receiver.ast_handle() {
            return node
                .borrow_mut()
                .call(&receiver, method, &args)
                .map_err(ast_error);
        }
        if let RuntimeValue::Object(handle) = &receiver {
            if receiver.is_class_ref() {
                let class = handle.borrow().class.ok_or_else(|| {
                    Signal::Error(EvalError::Trap("invalid class reference".to_string()))
                })?;
                if let Some(func) = self.find_method_with_args(class, method, true, &args) {
                    return self.invoke_closure(func, Vec::new(), args, receiver);
                }
                return Err(Signal::Error(EvalError::Trap(format!(
                    "class has no static method `{method}`"
                ))));
            }
            match receiver.internal_state() {
                Some(InternalState::Builtin { module, name, .. }) => {
                    if module == "std/ast" {
                        return self.call_std_ast_method(&name, method, &args);
                    }
                    return self.call_builtin_method(&module, &name, method, args);
                }
                Some(InternalState::Map(_)) => {
                    return self.collection_method(handle, "Map", method, args);
                }
                Some(InternalState::Set(_)) => {
                    return self.collection_method(handle, "Set", method, args);
                }
                Some(InternalState::Iterator { .. }) => {
                    if matches!(method, "iterator" | "values") {
                        return Ok(receiver.clone());
                    }
                }
                _ => {}
            }
            // Release the borrow before entering user code: a method body may
            // mutate this receiver through `this`.
            let class = handle.borrow().class;
            if let Some(class) = class {
                return self.call_instance_method(receiver.clone(), method, args, Some(class));
            }
            if method == "next" {
                if let Some(result) = self.iterator_next(&receiver)? {
                    return Ok(result);
                }
            }
            if let Some(RuntimeValue::Closure { func, captures }) = receiver.get_field(method) {
                return self.invoke_closure(func, captures, args, receiver);
            }
        }
        match receiver {
            RuntimeValue::Array(items) => self.array_method(items, false, method, args),
            RuntimeValue::Tuple(items) => self.array_method(items, true, method, args),
            RuntimeValue::String(text) => self.string_method(&text, method, args),
            RuntimeValue::Int(value) => self.int_method(value, method, args),
            RuntimeValue::Float(value) => self.float_method(value, method, args),
            RuntimeValue::Bool(value) => match method {
                "toString" => Ok(RuntimeValue::String(value.to_string())),
                _ => Err(Signal::Error(EvalError::Trap(format!(
                    "unknown Boolean method `{method}`"
                )))),
            },
            RuntimeValue::PromiseResolved(value) => match method {
                "then" => {
                    let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                    self.invoke_callback(callback, vec![*value])
                }
                _ => Ok(RuntimeValue::PromiseResolved(value)),
            },
            RuntimeValue::PromiseRejected(reason) => match method {
                "catch" => {
                    let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                    self.invoke_callback(callback, vec![*reason])
                }
                _ => Ok(RuntimeValue::PromiseRejected(reason)),
            },
            RuntimeValue::Enum {
                enum_id,
                variant,
                payload,
            } => {
                let _ = (enum_id, variant, payload);
                Err(Signal::Error(EvalError::Trap(format!(
                    "cannot call method `{method}` on enum"
                ))))
            }
            other => Err(Signal::Error(EvalError::Trap(format!(
                "cannot call method `{method}` on {}",
                other.type_name()
            )))),
        }
    }

    pub(super) fn invoke_callback(
        &mut self,
        callback: RuntimeValue,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match callback {
            RuntimeValue::Closure { func, captures } => {
                self.invoke_closure(func, captures, args, RuntimeValue::Undefined)
            }
            RuntimeValue::BoundMethod { receiver, slots } => {
                self.invoke_bound(*receiver, slots, args)
            }
            _ => Err(Signal::Error(EvalError::Trap(
                "callback is not callable".to_string(),
            ))),
        }
    }

    fn invoke_bound(
        &mut self,
        receiver: RuntimeValue,
        slots: Vec<String>,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        if let [slot] = slots.as_slice() {
            return self.call_method_value(receiver, slot, args, false);
        }
        if let [RuntimeValue::Int(index)] = args.as_slice() {
            if let Some(slot) = usize::try_from(*index)
                .ok()
                .and_then(|index| slots.get(index))
            {
                return Ok(RuntimeValue::bound_method(receiver, vec![slot.clone()]));
            }
        }
        Err(Signal::Error(EvalError::Trap(
            "invalid overload projection".into(),
        )))
    }

    pub(super) fn eval_member_get(
        &mut self,
        frame: &mut Frame,
        object: &CoreExpr,
        member: &str,
        optional: bool,
    ) -> EvalResult<RuntimeValue> {
        let receiver = self.eval_expr(frame, object)?;
        if optional && receiver.is_nullish() {
            return Ok(RuntimeValue::Undefined);
        }
        if let Some(InternalState::Super {
            receiver: this,
            class,
        }) = receiver.internal_state()
        {
            if let Some(class) = class {
                let getter = format!("get_{member}");
                let is_static = this.is_class_ref();
                if let Some(func) = self.find_method(class, &getter, is_static, 0) {
                    return self.invoke_closure(func, Vec::new(), Vec::new(), this);
                }
                let field = if is_static {
                    self.static_field(class, member)?
                } else {
                    this.get_field(member)
                };
                if let Some(value) = field {
                    return Ok(value);
                }
                if self.has_method(class, member, is_static) {
                    return Ok(RuntimeValue::bound_method(receiver, vec![member.into()]));
                }
            }
            return Ok(RuntimeValue::Undefined);
        }
        if let RuntimeValue::Object(handle) = &receiver {
            if let Some(node) = receiver.ast_handle() {
                return node
                    .borrow()
                    .get_member(&receiver, member)
                    .map_err(ast_error);
            }
            if receiver.is_class_ref() {
                let class = handle.borrow().class;
                if let Some(class) = class {
                    if let Some(value) = self.static_field(class, member)? {
                        return Ok(value);
                    }
                }
            } else {
                match receiver.internal_state() {
                    Some(InternalState::Builtin { module, name, .. }) => {
                        if module == "std/ast" {
                            return self.get_std_ast_member(&receiver, &name, member);
                        }
                        if let Some(value) = self.builtin_constant(&module, &name, member) {
                            return Ok(value);
                        }
                    }
                    Some(InternalState::Map(_) | InternalState::Set(_)) if member == "size" => {
                        return Ok(RuntimeValue::Int(self.collection_size(handle)));
                    }
                    _ => {}
                }
            }
            if let Some(value) = handle.borrow().get(member) {
                return Ok(value);
            }
            let getter = format!("get_{member}");
            let class = handle.borrow().class;
            if let Some(class) = class {
                let is_static = receiver.is_class_ref();
                if let Some(func) = self.find_method(class, &getter, is_static, 0) {
                    return self.invoke_closure(func, Vec::new(), Vec::new(), receiver);
                }
                if self.has_method(class, member, is_static) {
                    return Ok(RuntimeValue::bound_method(receiver, vec![member.into()]));
                }
            }
            return Ok(RuntimeValue::Undefined);
        }
        match receiver {
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => match member {
                "length" => Ok(RuntimeValue::Int(items.borrow().len() as i64)),
                _ => Ok(RuntimeValue::Undefined),
            },
            RuntimeValue::String(text) => match member {
                "length" => Ok(RuntimeValue::Int(utf16_len(&text) as i64)),
                _ => Ok(RuntimeValue::Undefined),
            },
            other => Err(Signal::Error(EvalError::Trap(format!(
                "cannot read member `{member}` of {}",
                other.type_name()
            )))),
        }
    }

    pub(super) fn eval_index_get(
        &mut self,
        frame: &mut Frame,
        object: &CoreExpr,
        index: &CoreExpr,
        optional: bool,
    ) -> EvalResult<RuntimeValue> {
        let receiver = self.eval_expr(frame, object)?;
        if optional && receiver.is_nullish() {
            return Ok(RuntimeValue::Undefined);
        }
        let index = self.eval_expr(frame, index)?;
        reject_ast_index(&receiver)?;
        match (&receiver, &index) {
            (RuntimeValue::Array(items), RuntimeValue::Int(index))
            | (RuntimeValue::Tuple(items), RuntimeValue::Int(index)) => {
                if *index < 0 {
                    return Ok(RuntimeValue::Undefined);
                }
                Ok(items
                    .borrow()
                    .get(*index as usize)
                    .cloned()
                    .unwrap_or(RuntimeValue::Undefined))
            }
            (RuntimeValue::String(text), RuntimeValue::Int(index)) => {
                if *index < 0 {
                    return Ok(RuntimeValue::Undefined);
                }
                Ok(utf16_code_unit_at(text, *index as usize)
                    .map(RuntimeValue::String)
                    .unwrap_or(RuntimeValue::Undefined))
            }
            (RuntimeValue::Object(handle), RuntimeValue::String(name)) => {
                Ok(handle.borrow().get(name).unwrap_or(RuntimeValue::Undefined))
            }
            (RuntimeValue::Object(_), RuntimeValue::Int(_)) => Ok(RuntimeValue::Undefined),
            _ => Ok(RuntimeValue::Undefined),
        }
    }
}

fn for_in_keys(receiver: &RuntimeValue) -> RuntimeValue {
    let keys: Vec<RuntimeValue> = match receiver {
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            (0..items.borrow().len()).map(index_key).collect()
        }
        RuntimeValue::String(text) => (0..utf16_len(text)).map(index_key).collect(),
        RuntimeValue::Object(handle) => {
            let object = handle.borrow();
            let mut names: Vec<String> = object.fields.keys().cloned().collect();
            names.sort();
            names.into_iter().map(RuntimeValue::String).collect()
        }
        _ => Vec::new(),
    };
    RuntimeValue::array(keys)
}

fn index_key(index: usize) -> RuntimeValue {
    RuntimeValue::String(index.to_string())
}
