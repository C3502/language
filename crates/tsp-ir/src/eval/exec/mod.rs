//! Core IR evaluator: statements, expressions, calls, and builtins.
//!
//! Input: a [`CoreProgram`], a [`EvalCapabilities`] profile, and a function or
//! module to run.
//! Output: [`RuntimeValue`] or [`EvalError`].
//!
//! The evaluator is intentionally shared by every compiler phase. It enforces
//! capability permissions and resource budgets at every step and implements
//! strict 64-bit integer arithmetic, IEEE-754 floats, lexical closures, class
//! instances with materialized default methods, enums, loops, and structured
//! exceptions.

/// Internal control-flow signal used while executing statements.
#[derive(Clone, Debug)]
enum Signal {
    Error(EvalError),
    /// A rejected promise propagating through `await` and `try`/`catch`.
    Throw(RuntimeValue),
    Return(RuntimeValue),
    Break(Option<LoopId>),
    Continue(Option<LoopId>),
}

impl From<EvalError> for Signal {
    fn from(error: EvalError) -> Self {
        Self::Error(error)
    }
}

type EvalResult<T> = Result<T, Signal>;

/// One activation record while executing a function, method, or module init.
struct Frame {
    locals: Vec<Option<RuntimeValue>>,
    this: RuntimeValue,
    owner: Option<ClassId>,
    yields: Option<Vec<RuntimeValue>>,
}

impl Frame {
    fn new(this: RuntimeValue) -> Self {
        Self {
            locals: Vec::new(),
            this,
            owner: None,
            yields: None,
        }
    }

    fn get_local(&self, local: LocalId) -> Result<RuntimeValue, EvalError> {
        match self.locals.get(local.0 as usize).and_then(Clone::clone) {
            Some(RuntimeValue::Uninitialized) | None => Err(EvalError::Trap(format!(
                "read of uninitialized local #{}",
                local.0
            ))),
            Some(value) => Ok(value),
        }
    }

    fn set_local(&mut self, local: LocalId, value: RuntimeValue) {
        let index = local.0 as usize;
        if self.locals.len() <= index {
            self.locals.resize(index + 1, None);
        }
        self.locals[index] = Some(value);
    }
}

/// Unified Core IR interpreter.
pub struct Evaluator<'a> {
    program: &'a CoreProgram,
    capabilities: EvalCapabilities,
    steps: u64,
    depth: u32,
    globals: HashMap<GlobalId, RuntimeValue>,
    failed_modules: HashMap<ModuleId, EvalError>,
    failed_globals: HashMap<GlobalId, EvalError>,
    function_classes: HashMap<FuncId, ClassId>,
    initializing_globals: HashSet<GlobalId>,
    initializing_modules: HashSet<ModuleId>,
    initialized_modules: HashSet<ModuleId>,
    initialized_classes: HashSet<ClassId>,
    output: Vec<String>,
    macro_host: Option<MacroHost>,
    ast_factory: crate::macro_ast::AstFactoryContext,
    function_modules: HashMap<FuncId, ModuleId>,
    globals_by_name: HashMap<String, GlobalId>,
}

impl<'a> Evaluator<'a> {
    /// Creates an evaluator with the permissive macro-runtime profile.
    pub fn new(program: &'a CoreProgram) -> Self {
        Self::with_capabilities(program, EvalCapabilities::macro_runtime())
    }

    /// Creates an evaluator with an explicit capability profile.
    pub fn with_capabilities(program: &'a CoreProgram, capabilities: EvalCapabilities) -> Self {
        let function_modules = program
            .modules
            .iter()
            .flat_map(|module| module.functions.iter().map(move |func| (*func, module.id)))
            .collect();
        let function_classes = program
            .classes
            .iter()
            .flat_map(|class| {
                class
                    .constructors
                    .iter()
                    .copied()
                    .chain(class.methods.iter().map(|method| method.func))
                    .map(move |func| (func, class.id))
            })
            .collect();
        let mut globals_by_name = HashMap::new();
        for global in &program.globals {
            globals_by_name
                .entry(global.name.clone())
                .or_insert(global.id);
        }
        Self {
            program,
            capabilities,
            steps: 0,
            depth: 0,
            globals: HashMap::new(),
            failed_modules: HashMap::new(),
            failed_globals: HashMap::new(),
            function_classes,
            initializing_globals: HashSet::new(),
            initializing_modules: HashSet::new(),
            initialized_modules: HashSet::new(),
            initialized_classes: HashSet::new(),
            output: Vec::new(),
            macro_host: None,
            ast_factory: Default::default(),
            function_modules,
            globals_by_name,
        }
    }

    /// Returns the active capability profile.
    pub fn capabilities(&self) -> &EvalCapabilities {
        &self.capabilities
    }

    /// Replaces the active capability profile.
    pub fn set_capabilities(&mut self, capabilities: EvalCapabilities) {
        self.capabilities = capabilities;
    }

    /// Installs or clears the compile-time macro host for this evaluator.
    pub fn set_macro_host(&mut self, host: Option<MacroHost>) {
        self.macro_host = host;
    }

    /// Supplies per-expansion identifier reservations to AST factory dispatch.
    pub(crate) fn set_ast_factory_context(&mut self, context: crate::macro_ast::AstFactoryContext) {
        self.ast_factory = context;
    }

    /// Returns the active compile-time macro host, if one is installed.
    pub fn macro_host(&self) -> Option<&MacroHost> {
        self.macro_host.as_ref()
    }

    /// Drains diagnostics reported by the active macro host.
    pub fn take_macro_diagnostics(&mut self) -> Vec<Diagnostic> {
        self.macro_host
            .as_mut()
            .map(|host| std::mem::take(&mut host.diagnostics))
            .unwrap_or_default()
    }

    /// Returns text emitted through `Console` during this evaluation.
    pub fn output(&self) -> &[String] {
        &self.output
    }

    /// Returns the number of evaluator steps consumed so far.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Initializes a module's globals and top-level statements.
    pub fn run_module_init(&mut self, module: ModuleId) -> Result<(), EvalError> {
        self.ensure_module(module, true).map_err(signal_error)
    }

    /// Calls one lowered function with the given arguments.
    pub fn call_function(
        &mut self,
        func: FuncId,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        self.call_function_with_this(func, args, RuntimeValue::Undefined)
    }

    /// Calls one lowered function with an explicit `this` value.
    pub fn call_function_with_this(
        &mut self,
        func: FuncId,
        args: Vec<RuntimeValue>,
        this: RuntimeValue,
    ) -> Result<RuntimeValue, EvalError> {
        let Some(core) = self.program.function(func) else {
            return Err(EvalError::Trap(format!("unknown function {}", func.0)));
        };
        let module = self.module_of_function(core.id);
        self.ensure_module(module, true).map_err(signal_error)?;
        self.invoke_function(func, args, this, Vec::new())
    }

    /// Calls the first lowered function whose source or mangled name matches
    /// `name`.
    pub fn call_function_by_name(
        &mut self,
        name: &str,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, EvalError> {
        let Some(func) = self.program.find_function_by_name(name) else {
            return Err(EvalError::Trap(format!("unknown function `{name}`")));
        };
        self.call_function(func, args)
    }

    /// Reads a module global by source name after ensuring it is initialized.
    pub fn get_global(&mut self, name: &str) -> Result<RuntimeValue, EvalError> {
        let Some(&id) = self.globals_by_name.get(name) else {
            return Err(EvalError::Trap(format!("unknown global `{name}`")));
        };
        let Some(global) = self.program.global(id) else {
            return Err(EvalError::Trap(format!("unknown global `{name}`")));
        };
        let module = global.module;
        self.ensure_module(module, true).map_err(signal_error)?;
        self.ensure_global(id, true).map_err(signal_error)
    }

    /// Evaluates one standalone lowered expression in the lexical context of
    /// `module` after preparing the module's imports.
    pub fn eval_expr_in_module(
        &mut self,
        module: ModuleId,
        expr: &CoreExpr,
    ) -> Result<RuntimeValue, EvalError> {
        self.ensure_module(module, true).map_err(signal_error)?;
        let mut frame = Frame::new(RuntimeValue::Undefined);
        self.eval_expr(&mut frame, expr).map_err(signal_error)
    }

    fn tick(&mut self) -> EvalResult<()> {
        self.steps += 1;
        if self.steps > self.capabilities.max_steps {
            return Err(Signal::Error(EvalError::StepLimitExceeded));
        }
        Ok(())
    }
}

pub use entry::{eval_function, eval_named};

mod builtins;
mod calls;
mod collections;
mod entry;
mod expressions;
mod helpers;
mod invoke;
mod json;
mod macros;
mod math;
mod numeric;
mod objects;
mod operators;
mod prelude;
mod primitives;
mod statements;

use self::prelude::*;
use helpers::*;
