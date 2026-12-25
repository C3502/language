//! Calls, method dispatch, callbacks, and member/index reads.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::*;

impl Evaluator<'_> {
    pub(super) fn eval_call(
        &mut self,
        frame: &mut Frame,
        callee: &CoreExpr,
        args: &[CoreExpr],
    ) -> EvalResult<RuntimeValue> {
        let callee = self.eval_expr(frame, callee)?;
        let args = self.eval_args(frame, args)?;
        match callee {
            RuntimeValue::Closure { func, captures } => {
                self.invoke_closure(func, captures, args, RuntimeValue::Undefined)
            }
            RuntimeValue::Object(handle) if handle.borrow().class.is_some() => {
                let class = handle.borrow().class;
                if let Some(class) = class {
                    let class =
                        self.program
                            .class(class)
                            .map(|class| class.id)
                            .ok_or_else(|| {
                                Signal::Error(EvalError::Trap(
                                    "unknown class reference".to_string(),
                                ))
                            })?;
                    let ctor = self
                        .select_constructor(class, args.len())
                        .map_err(Signal::Error)?;
                    self.construct(class, ctor, args).map_err(Signal::Error)
                } else {
                    unreachable!()
                }
            }
            RuntimeValue::Object(handle) => {
                let (name, module) = {
                    let object = handle.borrow();
                    let name = match object.get("__builtin") {
                        Some(RuntimeValue::String(name)) => name,
                        _ => {
                            return Err(Signal::Error(EvalError::Trap(
                                "value is not callable".to_string(),
                            )))
                        }
                    };
                    let module = match object.get("__builtin_module") {
                        Some(RuntimeValue::String(module)) => module,
                        _ => String::new(),
                    };
                    (name, module)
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
        if let Some(super_receiver) = receiver.get_field("__super_receiver") {
            let base = match receiver.get_field("__super_class") {
                Some(RuntimeValue::Int(id)) => Some(ClassId(id as u32)),
                _ => None,
            };
            return self.call_instance_method(super_receiver, method, args, base);
        }
        if let RuntimeValue::Object(handle) = &receiver {
            if receiver.is_class_ref() {
                let class = handle.borrow().class.ok_or_else(|| {
                    Signal::Error(EvalError::Trap("invalid class reference".to_string()))
                })?;
                if let Some(func) = self.find_method(class, method, true, args.len()) {
                    return self.invoke_closure(func, Vec::new(), args, receiver);
                }
                return Err(Signal::Error(EvalError::Trap(format!(
                    "class has no static method `{method}`"
                ))));
            }
            if let Some(name) = receiver.builtin_name() {
                let module = receiver.builtin_module().unwrap_or_default();
                if module == "std/ast"
                    && matches!(name.as_str(), "Diagnostic" | "Identifier" | "MacroContext")
                {
                    return self.call_std_ast_method(&receiver, &name, method, args);
                }
                if matches!(name.as_str(), "Map" | "Set") {
                    return self.collection_method(handle, &name, method, args);
                }
                return self.call_builtin_method(&module, &name, method, args);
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
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                self.array_method(items, method, args)
            }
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
            _ => Err(Signal::Error(EvalError::Trap(
                "callback is not callable".to_string(),
            ))),
        }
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
        if let Some(super_receiver) = receiver.get_field("__super_receiver") {
            return Ok(super_receiver
                .get_field(member)
                .unwrap_or(RuntimeValue::Undefined));
        }
        if let RuntimeValue::Object(handle) = &receiver {
            if receiver.is_class_ref() {
                let class = handle.borrow().class;
                if let Some(class) = class {
                    if let Some(value) = self.static_field(class, member) {
                        return Ok(value);
                    }
                }
            } else if let Some(name) = receiver.builtin_name() {
                let module = receiver.builtin_module().unwrap_or_default();
                if let Some(value) = self.builtin_constant(&module, &name, member) {
                    return Ok(value);
                }
                if matches!(name.as_str(), "Map" | "Set") && member == "size" {
                    return Ok(RuntimeValue::Int(self.collection_size(handle)));
                }
            }
            if let Some(value) = handle.borrow().get(member) {
                return Ok(value);
            }
            let getter = format!("get_{member}");
            let class = handle.borrow().class;
            if let Some(class) = class {
                if let Some(func) = self.find_method(class, &getter, false, 0) {
                    return self.invoke_closure(func, Vec::new(), Vec::new(), receiver.clone());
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
                "length" => Ok(RuntimeValue::Int(text.chars().count() as i64)),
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
                Ok(text
                    .chars()
                    .nth(*index as usize)
                    .map(|ch| RuntimeValue::String(ch.to_string()))
                    .unwrap_or(RuntimeValue::Undefined))
            }
            (RuntimeValue::Object(handle), RuntimeValue::String(name)) => {
                Ok(handle.borrow().get(name).unwrap_or(RuntimeValue::Undefined))
            }
            (RuntimeValue::Object(handle), RuntimeValue::Int(index)) => {
                let array = handle.borrow().get("__array");
                if let Some(RuntimeValue::Array(items)) = array {
                    Ok(items
                        .borrow()
                        .get(*index as usize)
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined))
                } else {
                    Ok(RuntimeValue::Undefined)
                }
            }
            _ => Ok(RuntimeValue::Undefined),
        }
    }
}

fn for_in_keys(receiver: &RuntimeValue) -> RuntimeValue {
    let keys: Vec<RuntimeValue> = match receiver {
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            (0..items.borrow().len()).map(index_key).collect()
        }
        RuntimeValue::String(text) => (0..text.chars().count()).map(index_key).collect(),
        RuntimeValue::Object(handle) => {
            let object = handle.borrow();
            let mut names: Vec<String> = object
                .fields
                .keys()
                .filter(|name| !name.starts_with("__"))
                .cloned()
                .collect();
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
