//! Shared desugared Core IR, the single IR lowering pass, and the unified
//! evaluator for TSP.
//!
//! Downstream backends consume [`ir::CoreProgram`] only; they never inspect the
//! original syntax tree.  The lowering pass in [`lower`] is the compiler's
//! single desugaring center, and [`eval`] is the single Core IR interpreter
//! used by compile-time evaluation, constant folding, and macro execution.

pub mod eval;
pub mod ir;
pub mod lower;
pub mod printer;

pub use eval::capabilities::EvalCapabilities;
pub use eval::exec::{eval_function, eval_named, Evaluator};
pub use eval::value::{EvalError, RuntimeValue};
pub use ir::*;
pub use lower::lower_program;
pub use printer::format_program;
