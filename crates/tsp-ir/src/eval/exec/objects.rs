//! Class instantiation, constructors, method lookup, and runtime type tests.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;
use crate::ir::{CoreClass, DispatchType};

impl Evaluator<'_> {
    // ------------------------------------------------------------------
    // Classes, instances, and methods
    // ------------------------------------------------------------------

    pub(super) fn ensure_class_static(&mut self, class: ClassId) -> EvalResult<()> {
        if !self.initialized_classes.insert(class) {
            return Ok(());
        }
        let program = self.program;
        let Some(core) = program.class(class) else {
            return Ok(());
        };
        let this = RuntimeValue::class_ref(class);
        let mut frame = Frame::new(this);
        for block in &core.static_blocks {
            self.exec_stmts(&mut frame, block)?;
        }
        Ok(())
    }

    pub(super) fn construct(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        let program = self.program;
        let Some(core) = program.class(class) else {
            return Err(EvalError::Trap(format!("unknown class {}", class.0)));
        };
        self.ensure_class_static(class).map_err(signal_error)?;
        let instance = RuntimeValue::object(Some(class));
        let chain = self.class_chain(class);
        for id in chain.into_iter().rev() {
            let Some(class_info) = program.class(id) else {
                continue;
            };
            for field in &class_info.fields {
                if field.is_static {
                    continue;
                }
                let value = if let Some(default) = &field.default {
                    let mut frame = Frame::new(instance.clone());
                    self.eval_expr(&mut frame, default).map_err(signal_error)?
                } else {
                    RuntimeValue::Undefined
                };
                instance.set_field(&field.name, value);
            }
        }
        let selected = match ctor {
            Some(func) => Some(func),
            None => self.select_constructor(class, args.len())?,
        };
        if let Some(func) = selected {
            self.invoke_function(func, args, instance.clone(), Vec::new())?;
        } else if !args.is_empty() && !core.constructors.is_empty() {
            return Err(EvalError::Trap(format!(
                "no matching constructor for class `{}`",
                core.name
            )));
        }
        Ok(instance)
    }

    pub(super) fn select_constructor(
        &self,
        class: ClassId,
        arg_count: usize,
    ) -> Result<Option<FuncId>, EvalError> {
        let Some(core) = self.program.class(class) else {
            return Err(EvalError::Trap(format!("unknown class {}", class.0)));
        };
        if core.constructors.is_empty() {
            return Ok(None);
        }
        core.constructors
            .iter()
            .copied()
            .find(|func| self.arity_matches(*func, arg_count))
            .map(Some)
            .ok_or_else(|| {
                EvalError::Trap(format!(
                    "no matching constructor for `{}` with {arg_count} argument(s)",
                    core.name
                ))
            })
    }

    pub(super) fn arity_matches(&self, func: FuncId, arg_count: usize) -> bool {
        let Some(core) = self.program.function(func) else {
            return true;
        };
        let has_rest = core.params.iter().any(|param| param.is_rest);
        let required = core
            .params
            .iter()
            .filter(|param| !param.is_rest && param.default.is_none())
            .count();
        let total = core.params.len();
        arg_count >= required && (has_rest || arg_count <= total)
    }

    pub(super) fn class_chain(&self, class: ClassId) -> Vec<ClassId> {
        let mut chain = Vec::new();
        let mut current = Some(class);
        let mut guard = 0usize;
        while let Some(id) = current {
            guard += 1;
            if guard > 256 {
                break;
            }
            let Some(core) = self.program.class(id) else {
                break;
            };
            chain.push(core.id);
            current = core.base;
        }
        chain
    }

    pub(super) fn find_method(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        arg_count: usize,
    ) -> Option<FuncId> {
        self.find_method_with_args(
            class,
            name,
            is_static,
            &vec![RuntimeValue::Undefined; arg_count],
        )
    }

    pub(super) fn find_method_with_args(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        args: &[RuntimeValue],
    ) -> Option<FuncId> {
        // Start at `class`; the caller passes a base class for `super` calls.
        for id in self.class_chain(class) {
            let Some(core) = self.program.class(id) else {
                continue;
            };
            if let Some(func) = core
                .methods
                .iter()
                .filter(|method| method.name == name && method.is_static == is_static)
                .map(|method| method.func)
                .find(|func| {
                    self.arity_matches(*func, args.len())
                        && self.method_dispatch_matches(core, *func, args)
                })
            {
                return Some(func);
            }
            if !is_static {
                if let Some(func) = core
                    .default_methods
                    .iter()
                    .filter(|method| method.name == name)
                    .map(|method| method.func)
                    .find(|func| {
                        self.arity_matches(*func, args.len())
                            && self.method_dispatch_matches(core, *func, args)
                    })
                {
                    return Some(func);
                }
            }
        }
        None
    }

    fn method_dispatch_matches(
        &self,
        class: &CoreClass,
        func: FuncId,
        args: &[RuntimeValue],
    ) -> bool {
        let Some(method) = class
            .methods
            .iter()
            .chain(&class.default_methods)
            .find(|method| method.func == func)
        else {
            return true;
        };
        method.dispatch.is_empty()
            || method.dispatch.len() != args.len()
            || method.dispatch.iter().zip(args).all(|(expected, actual)| {
                matches!(expected, DispatchType::Any)
                    || matches!(
                        (expected, actual),
                        (DispatchType::Int, RuntimeValue::Int(_))
                            | (DispatchType::Float, RuntimeValue::Float(_))
                            | (DispatchType::String, RuntimeValue::String(_))
                            | (DispatchType::Boolean, RuntimeValue::Bool(_))
                            | (
                                DispatchType::Nullish,
                                RuntimeValue::Null | RuntimeValue::Undefined
                            )
                    )
            })
    }

    pub(super) fn call_instance_method(
        &mut self,
        receiver: RuntimeValue,
        method: &str,
        args: Vec<RuntimeValue>,
        start_class: Option<ClassId>,
    ) -> EvalResult<RuntimeValue> {
        let Some(start_class) = start_class else {
            return Err(Signal::Error(EvalError::Trap(format!(
                "cannot call method `{method}` on untyped object"
            ))));
        };
        if let Some(func) = self.find_method_with_args(start_class, method, false, &args) {
            return self.invoke_closure(func, Vec::new(), args, receiver);
        }
        let setter = format!("set_{method}");
        if args.len() == 1 {
            if let Some(func) = self.find_method(start_class, &setter, false, 1) {
                return self.invoke_closure(func, Vec::new(), args, receiver);
            }
        }
        Err(Signal::Error(EvalError::Trap(format!(
            "no method `{method}` on class starting at {}",
            start_class.0
        ))))
    }

    pub(super) fn static_field(&mut self, class: ClassId, name: &str) -> Option<RuntimeValue> {
        let program = self.program;
        let core = program.class(class)?;
        let field = core
            .fields
            .iter()
            .find(|field| field.is_static && field.name == name)?;
        let holder = RuntimeValue::class_ref(class);
        if let RuntimeValue::Object(handle) = &holder {
            if let InternalState::ClassRef { statics } = &handle.borrow().internal {
                if let Some(value) = statics.get(name) {
                    return Some(value.clone());
                }
            }
        }
        let value = if let Some(default) = &field.default {
            let mut frame = Frame::new(holder.clone());
            self.eval_expr(&mut frame, default).ok()?
        } else {
            RuntimeValue::Undefined
        };
        if let RuntimeValue::Object(handle) = &holder {
            if let InternalState::ClassRef { statics } = &mut handle.borrow_mut().internal {
                statics.insert(name.to_string(), value.clone());
            }
        }
        Some(value)
    }

    pub(super) fn super_value(&self, this: &RuntimeValue) -> RuntimeValue {
        let Some(class) = this.as_object().and_then(|handle| handle.borrow().class) else {
            return this.clone();
        };
        let base = self.program.class(class).and_then(|core| core.base);
        RuntimeValue::with_internal(
            None,
            InternalState::Super {
                receiver: this.clone(),
                class: base,
            },
        )
    }

    pub(super) fn matches_type(&self, value: &RuntimeValue, target: &RuntimeTypeDesc) -> bool {
        match target {
            RuntimeTypeDesc::Int => matches!(value, RuntimeValue::Int(_)),
            RuntimeTypeDesc::Float => matches!(value, RuntimeValue::Float(_)),
            RuntimeTypeDesc::String => matches!(value, RuntimeValue::String(_)),
            RuntimeTypeDesc::Bool => matches!(value, RuntimeValue::Bool(_)),
            RuntimeTypeDesc::Null => matches!(value, RuntimeValue::Null),
            RuntimeTypeDesc::Undefined => matches!(value, RuntimeValue::Undefined),
            RuntimeTypeDesc::Unknown => true,
            RuntimeTypeDesc::Union(members) => members
                .iter()
                .any(|member| self.matches_type(value, member)),
            RuntimeTypeDesc::Intersection(members) => members
                .iter()
                .all(|member| self.matches_type(value, member)),
            RuntimeTypeDesc::Enum(enum_id, _) => matches!(
                value,
                RuntimeValue::Enum { enum_id: id, .. } if id == enum_id
            ),
            RuntimeTypeDesc::Class(class_id, name) => {
                let Some(handle) = value.as_object() else {
                    return false;
                };
                if value.is_class_ref() {
                    return false;
                }
                let Some(actual) = handle.borrow().class else {
                    return false;
                };
                self.class_chain(actual).contains(class_id)
                    || self
                        .program
                        .class(actual)
                        .is_some_and(|core| core.name == *name)
            }
            RuntimeTypeDesc::Interface(symbol, _) => {
                let Some(handle) = value.as_object() else {
                    return false;
                };
                let Some(actual) = handle.borrow().class else {
                    return false;
                };
                self.class_chain(actual).iter().any(|id| {
                    self.program
                        .class(*id)
                        .is_some_and(|core| core.interfaces.contains(symbol))
                })
            }
        }
    }
}
