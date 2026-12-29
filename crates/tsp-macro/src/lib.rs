//! Compile-time macro AST, evaluator, expansion, and compilation pipeline.

pub mod eval;
pub mod expand;
#[doc(hidden)]
pub mod macro_ast;
pub mod pipeline;

pub use eval::capabilities::EvalCapabilities;
pub use eval::exec::{eval_function, eval_named, Evaluator};
pub use eval::host::MacroHost;
pub use eval::value::{EvalError, RuntimeValue};
pub use expand::{
    expand_file_with_target, expand_model, has_user_macros, map_expanded_offset, ExpandedModel,
    ExpansionSpanMapping,
};
pub use pipeline::{CompileError, CompileSession, CompiledProgram, PreparedModel};
