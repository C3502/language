//! Shared desugared Core IR, the single IR lowering pass, and the unified
//! evaluator for TSP.
//!
//! Downstream backends consume [`ir::CoreProgram`] only; they never inspect the
//! original syntax tree.  The lowering pass in [`lower`] is the compiler's
//! single desugaring center, and [`eval`] is the single Core IR interpreter
//! used by compile-time evaluation, constant folding, and macro execution.

pub mod eval;
pub mod expand;
pub mod ir;
pub mod lower;
#[doc(hidden)] // Internal runtime, exposed for the per-node integration tests.
pub mod macro_ast;
pub mod pipeline;
pub mod printer;

pub use eval::capabilities::EvalCapabilities;
pub use eval::exec::{eval_function, eval_named, Evaluator};
pub use eval::host::MacroHost;
pub use eval::value::{EvalError, RuntimeValue};
pub use expand::{
    expand_file_with_target, expand_model, has_user_macros, map_expanded_offset, ExpandedModel,
    ExpansionSpanMapping,
};
pub use ir::*;
pub use lower::lower_program;
pub use pipeline::{CompileError, CompileSession, CompiledProgram, PreparedModel};
pub use printer::format_program;
