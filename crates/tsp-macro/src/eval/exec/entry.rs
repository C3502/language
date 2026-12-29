//! Public one-shot entry points for the Core IR evaluator.
//!
//! Input: a Core program, function identity or name, arguments, and an
//! [`EvalCapabilities`] profile.
//! Output: the function result or an [`EvalError`].

use super::prelude::*;
use super::Evaluator;

/// Evaluates one lowered function with explicit capabilities.
pub fn eval_function(
    program: &CoreProgram,
    func: FuncId,
    args: Vec<RuntimeValue>,
    capabilities: EvalCapabilities,
) -> Result<RuntimeValue, EvalError> {
    let mut evaluator = Evaluator::with_capabilities(program, capabilities);
    evaluator.call_function(func, args)
}

/// Evaluates the first lowered function whose name matches `name`.
pub fn eval_named(
    program: &CoreProgram,
    name: &str,
    args: Vec<RuntimeValue>,
    capabilities: EvalCapabilities,
) -> Result<RuntimeValue, EvalError> {
    let mut evaluator = Evaluator::with_capabilities(program, capabilities);
    evaluator.call_function_by_name(name, args)
}
