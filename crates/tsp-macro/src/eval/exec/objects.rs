//! Class instantiation, constructors, method lookup, and runtime type tests.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;
use tsp_ir::ir::DispatchType;

fn initializer_signal(error: &EvalError) -> Signal {
    Signal::Error(error.clone())
}

impl Evaluator<'_> {
    // ------------------------------------------------------------------
    // Classes, instances, and methods
    // ------------------------------------------------------------------

    pub(super) fn ensure_class_static(&mut self, class: ClassId) -> EvalResult<()> {
        if self.initialized_classes.contains(&class) {
            return Ok(());
        }
        if let Some(error) = self.failed_classes.get(&class) {
            return Err(initializer_signal(error));
        }
        if !self.initializing_classes.insert(class) {
            return Err(Signal::Error(EvalError::Trap(format!(
                "cyclic initialization of class {}",
                class.0
            ))));
        }
        let program = self.program;
        let Some(core) = program.class(class) else {
            self.initializing_classes.remove(&class);
            return Ok(());
        };
        if let Some(base) = core.base {
            self.ensure_class_static(base)?;
        }
        let this = self.class_ref(class);
        let mut frame = Frame::new(this);
        let result: EvalResult<()> = (|| {
            for block in &core.static_blocks {
                self.exec_stmts(&mut frame, block)?;
            }
            Ok(())
        })();
        self.initializing_classes.remove(&class);
        if let Err(signal) = result {
            self.failed_classes
                .insert(class, signal_error(signal.clone()));
            return Err(signal);
        }
        self.initialized_classes.insert(class);
        Ok(())
    }

    pub(super) fn construct(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        let program = self.program;
        let Some(_) = program.class(class) else {
            return Err(EvalError::Trap(format!("unknown class {}", class.0)));
        };
        self.ensure_class_static(class).map_err(signal_error)?;
        let instance = RuntimeValue::object(Some(class));
        self.invoke_constructor(class, ctor, args, &instance)?;
        Ok(instance)
    }

    pub(super) fn initialize_fields(
        &mut self,
        class: ClassId,
        receiver: &RuntimeValue,
    ) -> EvalResult<()> {
        if let Some(info) = self.program.class(class) {
            let mut frame = Frame::new(receiver.clone());
            frame.owner = Some(class);
            for field in info.fields.iter().filter(|field| !field.is_static) {
                let value = match &field.default {
                    Some(default) => self.eval_expr(&mut frame, default)?,
                    None => RuntimeValue::Undefined,
                };
                receiver.set_field(&field.name, value);
            }
        }
        Ok(())
    }

    pub(super) fn invoke_constructor(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: Vec<RuntimeValue>,
        receiver: &RuntimeValue,
    ) -> Result<(), EvalError> {
        let selected = match ctor {
            Some(func) => Some(func),
            None => self.select_constructor(class, args.len())?,
        };
        let explicit_super = selected
            .and_then(|func| self.program.function(func))
            .is_some_and(|function| function.calls_super);
        if !explicit_super {
            if let Some(base) = self.program.class(class).and_then(|info| info.base) {
                self.invoke_constructor(base, None, args.clone(), receiver)?;
            }
            self.initialize_fields(class, receiver)
                .map_err(signal_error)?;
        }
        if let Some(func) = selected {
            self.invoke_function(func, args, receiver.clone(), Vec::new())?;
        }
        Ok(())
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
            .filter(|param| !param.is_rest && !param.is_optional && param.default.is_none())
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

    pub(super) fn has_method(&self, class: ClassId, name: &str, is_static: bool) -> bool {
        self.lookup_method(class, name, is_static, |_| true)
            .is_some()
    }

    pub(super) fn find_method(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        arg_count: usize,
    ) -> Option<FuncId> {
        self.lookup_method(class, name, is_static, |func| {
            self.arity_matches(func, arg_count)
        })
    }

    pub(super) fn find_method_with_args(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        args: &[RuntimeValue],
    ) -> Option<FuncId> {
        self.lookup_method_entry(class, name, is_static, |method| {
            self.arity_matches(method.func, args.len())
                && (method.dispatch_name == name && method.name != name
                    || self.method_dispatch_matches(method, args))
        })
    }

    fn lookup_method(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        matches: impl Fn(FuncId) -> bool,
    ) -> Option<FuncId> {
        self.lookup_method_entry(class, name, is_static, |method| matches(method.func))
    }

    fn lookup_method_entry(
        &self,
        class: ClassId,
        name: &str,
        is_static: bool,
        matches: impl Fn(&tsp_ir::ir::CoreMethod) -> bool,
    ) -> Option<FuncId> {
        // The receiver's alias table already has the effective implementation.
        if let Some(alias) = self.program.class(class).and_then(|core| {
            core.method_aliases
                .iter()
                .find(|alias| alias.slot == name && alias.is_static == is_static)
        }) {
            return Some(alias.func);
        }
        let chain = self.class_chain(class);
        // Concrete implementations take priority over interface defaults;
        // each search includes all ancestors, starting at the lexical base for super.
        let classes = || chain.iter().filter_map(|id| self.program.class(*id));
        let suitable = |method: &&tsp_ir::ir::CoreMethod| {
            (method.dispatch_name == name || method.name == name)
                && method.is_static == is_static
                && !method.is_abstract
                && matches(method)
        };
        classes()
            .flat_map(|core| &core.methods)
            .find(suitable)
            .or_else(|| {
                classes()
                    .flat_map(|core| &core.default_methods)
                    .find(suitable)
            })
            .map(|method| method.func)
    }

    fn method_dispatch_matches(
        &self,
        method: &tsp_ir::ir::CoreMethod,
        args: &[RuntimeValue],
    ) -> bool {
        let Some(function) = self.program.function(method.func) else {
            return true;
        };
        if method.dispatch.is_empty() {
            return true;
        }
        for (index, (param, descriptor)) in function.params.iter().zip(&method.dispatch).enumerate()
        {
            if param.is_rest {
                return args[index.min(args.len())..]
                    .iter()
                    .all(|arg| self.dispatch_matches(arg, descriptor));
            }
            if let Some(arg) = args.get(index) {
                if matches!(arg, RuntimeValue::Undefined)
                    && (param.is_optional || param.default.is_some())
                {
                    continue;
                }
                if !self.dispatch_matches(arg, descriptor) {
                    return false;
                }
            } else if !param.is_optional && param.default.is_none() {
                return false;
            }
        }
        true
    }

    fn dispatch_matches(&self, value: &RuntimeValue, descriptor: &DispatchType) -> bool {
        match descriptor {
            DispatchType::Any => true,
            DispatchType::Int => matches!(value, RuntimeValue::Int(_)),
            DispatchType::Float => matches!(value, RuntimeValue::Float(_)),
            DispatchType::String => matches!(value, RuntimeValue::String(_)),
            DispatchType::Boolean => matches!(value, RuntimeValue::Bool(_)),
            DispatchType::Nullish => value.is_nullish(),
            DispatchType::Class(expected) => {
                !value.is_class_ref()
                    && value
                        .as_object()
                        .and_then(|handle| handle.borrow().class)
                        .is_some_and(|actual| self.class_chain(actual).contains(expected))
            }
            DispatchType::Interface(symbol) => {
                !value.is_class_ref()
                    && value
                        .as_object()
                        .and_then(|handle| handle.borrow().class)
                        .is_some_and(|actual| {
                            self.class_chain(actual).into_iter().any(|id| {
                                self.program
                                    .class(id)
                                    .is_some_and(|core| core.interfaces.contains(symbol))
                            })
                        })
            }
            DispatchType::Enum(expected) => {
                matches!(value, RuntimeValue::Enum { enum_id, .. } if enum_id == expected)
            }
            DispatchType::Union(members) => members
                .iter()
                .any(|member| self.dispatch_matches(value, member)),
            DispatchType::Intersection(members) => members
                .iter()
                .all(|member| self.dispatch_matches(value, member)),
        }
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

    pub(super) fn static_field(
        &mut self,
        class: ClassId,
        name: &str,
    ) -> EvalResult<Option<RuntimeValue>> {
        let mut current = Some(class);
        while let Some(id) = current {
            self.ensure_class_static(id)?;
            let Some(core) = self.program.class(id) else {
                break;
            };
            if let Some(field) = core
                .fields
                .iter()
                .find(|field| field.is_static && field.name == name)
            {
                let holder = self.class_ref(id);
                if let RuntimeValue::Object(handle) = &holder {
                    if let InternalState::ClassRef { statics } = &handle.borrow().internal {
                        if let Some(value) = statics.get(name) {
                            return Ok(Some(value.clone()));
                        }
                    }
                }
                let value = if let Some(default) = &field.default {
                    let mut frame = Frame::new(holder.clone());
                    self.eval_expr(&mut frame, default)?
                } else {
                    RuntimeValue::Undefined
                };
                if let RuntimeValue::Object(handle) = &holder {
                    if let InternalState::ClassRef { statics } = &mut handle.borrow_mut().internal {
                        statics.insert(name.to_string(), value.clone());
                    }
                }
                return Ok(Some(value));
            }
            current = core.base;
        }
        Ok(None)
    }

    pub(super) fn super_value(&self, this: &RuntimeValue, owner: Option<ClassId>) -> RuntimeValue {
        let Some(class) = this.as_object().and_then(|handle| handle.borrow().class) else {
            return this.clone();
        };
        let base = self
            .program
            .class(owner.unwrap_or(class))
            .and_then(|core| core.base);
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
            RuntimeTypeDesc::Interface(symbol, name) => {
                if let Some(handle) = value.ast_handle() {
                    let actual = handle.try_borrow().ok().map(|node| node.kind());
                    return actual.is_some_and(|actual| actual.implements_contract(name));
                }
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
