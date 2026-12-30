//! Module initialization and function/closure invocation.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;

impl Evaluator<'_> {
    /// Finds a module that declares or owns `func`.
    pub(super) fn module_of_function(&self, func: FuncId) -> ModuleId {
        self.function_modules
            .get(&func)
            .copied()
            .unwrap_or(self.program.entry)
    }

    /// Ensures a module's imports, globals, and init statements have run.
    pub(super) fn ensure_module(&mut self, module: ModuleId, _explicit: bool) -> EvalResult<()> {
        if let Some(error) = self.failed_modules.get(&module) {
            return Err(initializer_signal(error));
        }
        if self.initialized_modules.contains(&module) || self.initializing_modules.contains(&module)
        {
            return Ok(());
        }
        let program = self.program;
        let Some(core_module) = program.module(module) else {
            return Ok(());
        };
        self.initializing_modules.insert(module);
        let result: EvalResult<()> = (|| {
            for import in &core_module.imports {
                if import.is_type_only {
                    continue;
                }
                if let Some(target) = import.module {
                    if target != module && program.module(target).is_some() {
                        self.ensure_module(target, false)?;
                    }
                }
            }
            for global in &core_module.globals {
                self.ensure_global(*global, false)?;
            }
            let mut frame = Frame::new(RuntimeValue::Undefined);
            self.exec_stmts(&mut frame, &core_module.init_stmts)?;
            Ok(())
        })();
        self.initializing_modules.remove(&module);
        if let Err(signal) = result {
            self.failed_modules
                .insert(module, signal_error(signal.clone()));
            return Err(signal);
        }
        self.initialized_modules.insert(module);
        Ok(())
    }

    /// Lazily initializes one global.
    pub(super) fn ensure_global(
        &mut self,
        global: GlobalId,
        _explicit: bool,
    ) -> EvalResult<RuntimeValue> {
        if let Some(error) = self.failed_globals.get(&global) {
            return Err(initializer_signal(error));
        }
        if let Some(value) = self.globals.get(&global) {
            return Ok(value.clone());
        }
        if !self.initializing_globals.insert(global) {
            return Err(Signal::Error(EvalError::Trap(format!(
                "cyclic initialization of global {}",
                global.0
            ))));
        }
        let program = self.program;
        let Some(core) = program.global(global) else {
            self.initializing_globals.remove(&global);
            return Err(Signal::Error(EvalError::Trap(format!(
                "unknown global {}",
                global.0
            ))));
        };
        let value = if let Some(init) = &core.init {
            let mut frame = Frame::new(RuntimeValue::Undefined);
            self.eval_expr(&mut frame, init)
        } else {
            Ok(RuntimeValue::Undefined)
        };
        self.initializing_globals.remove(&global);
        let value = value.inspect_err(|signal| {
            self.failed_globals
                .insert(global, signal_error(signal.clone()));
        })?;
        self.globals.insert(global, value.clone());
        Ok(value)
    }

    /// Runs one function body and converts signals into a public result.
    pub(super) fn invoke_function(
        &mut self,
        func: FuncId,
        args: Vec<RuntimeValue>,
        this: RuntimeValue,
        captures: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        if self.depth >= self.capabilities.max_call_depth {
            return Err(EvalError::DepthLimitExceeded);
        }
        let program = self.program;
        let Some(core) = program.function(func) else {
            return Err(EvalError::Trap(format!("unknown function {}", func.0)));
        };
        if core.is_async && !self.capabilities.allow_async {
            return Err(EvalError::CapabilityDenied("async"));
        }
        self.depth += 1;
        let result = self.invoke_function_inner(core, args, this, captures);
        self.depth -= 1;
        result
    }

    pub(super) fn invoke_function_inner(
        &mut self,
        core: &CoreFunction,
        args: Vec<RuntimeValue>,
        this: RuntimeValue,
        captures: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        let this = if core.lexical_receiver.is_some() {
            captures
                .get(core.captures.len())
                .cloned()
                .unwrap_or(RuntimeValue::Undefined)
        } else {
            this
        };
        let mut frame = Frame::new(this);
        frame.owner = core
            .lexical_receiver
            .map(|receiver| receiver.class)
            .or_else(|| self.function_classes.get(&core.id).copied());
        if core.is_generator {
            frame.yields = Some(Vec::new());
        }
        for (index, capture) in core.captures.iter().enumerate() {
            frame.bind_capture(
                capture.local,
                captures
                    .get(index)
                    .cloned()
                    .unwrap_or(RuntimeValue::Undefined),
            );
        }
        let mut arg_index = 0usize;
        for param in &core.params {
            if param.is_rest {
                let rest = args
                    .get(arg_index..)
                    .map(<[RuntimeValue]>::to_vec)
                    .unwrap_or_default();
                frame.set_local(param.local, RuntimeValue::array(rest));
                arg_index = args.len();
                continue;
            }
            let mut value = args
                .get(arg_index)
                .cloned()
                .unwrap_or(RuntimeValue::Undefined);
            arg_index += 1;
            if matches!(value, RuntimeValue::Undefined) {
                if let Some(default) = &param.default {
                    value = match self.eval_expr(&mut frame, default) {
                        Ok(value) => value,
                        Err(Signal::Throw(value)) => {
                            return reject_async(core, value);
                        }
                        Err(Signal::Error(error)) => return Err(error),
                        Err(other) => return Err(signal_error(other)),
                    };
                }
            }
            frame.set_local(param.local, value);
        }
        let body_result = self.exec_stmts(&mut frame, &core.body);
        let value = match body_result {
            Ok(()) => {
                if core.is_generator {
                    RuntimeValue::array(frame.yields.take().unwrap_or_default())
                } else {
                    RuntimeValue::Undefined
                }
            }
            Err(Signal::Return(value)) => {
                if core.is_generator {
                    RuntimeValue::array(frame.yields.take().unwrap_or_default())
                } else {
                    value
                }
            }
            Err(Signal::Throw(value)) => return reject_async(core, value),
            Err(Signal::Error(error)) => return Err(error),
            Err(other) => return Err(signal_error(other)),
        };
        if core.is_async {
            match value {
                RuntimeValue::PromiseResolved(_) | RuntimeValue::PromiseRejected(_) => Ok(value),
                other => Ok(RuntimeValue::PromiseResolved(Box::new(other))),
            }
        } else {
            Ok(value)
        }
    }

    pub(super) fn invoke_closure(
        &mut self,
        func: FuncId,
        captures: Vec<RuntimeValue>,
        args: Vec<RuntimeValue>,
        this: RuntimeValue,
    ) -> EvalResult<RuntimeValue> {
        self.invoke_function(func, args, this, captures)
            .map_err(Signal::Error)
    }
}

/// Converts an internal thrown rejection into an async rejection or a public
/// unhandled-rejection error depending on the enclosing function kind.
fn reject_async(core: &CoreFunction, value: RuntimeValue) -> Result<RuntimeValue, EvalError> {
    if core.is_async {
        Ok(RuntimeValue::PromiseRejected(Box::new(value)))
    } else {
        Err(EvalError::UnhandledRejection(value))
    }
}

// Keep rejected awaits catchable on repeat reads, just as on first execution.
fn initializer_signal(error: &EvalError) -> Signal {
    match error {
        EvalError::UnhandledRejection(value) => Signal::Throw(value.clone()),
        _ => Signal::Error(error.clone()),
    }
}
