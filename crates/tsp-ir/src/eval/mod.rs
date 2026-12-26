//! Unified Core IR interpreter.
//!
//! Input: an immutable [`crate::ir::CoreProgram`] plus an [`EvalCapabilities`]
//! permission profile.
//! Output: a [`RuntimeValue`] or an [`EvalError`], with strict 64-bit integer
//! semantics, IEEE-754 floats, closures, classes, enums, loops, and structured
//! exceptions.

pub mod capabilities;
pub mod collection;
mod error;
pub mod exec;
pub mod host;
pub mod utf16;
pub mod value;

pub use capabilities::EvalCapabilities;
pub use collection::{key_equals, MapState, SetState};
pub use exec::{eval_function, eval_named, Evaluator};
pub use host::MacroHost;
pub use value::{AstMeta, EvalError, InternalState, RuntimeObject, RuntimeValue};
