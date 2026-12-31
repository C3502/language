//! Native scalar fast paths emitted alongside the runtime-backed functions.
//!
//! A fast function has a raw C ABI (`int64_t`, `double`, `bool`) and contains
//! no heap-object, global, closure, or exception operations.  The ordinary
//! `TspValue` function remains as a thunk, so indirect calls and runtime
//! metadata keep working while direct calls and scalar recursion stay entirely
//! on native values.

mod analyze;
mod emit;

pub(crate) use analyze::{analyse, FastFunction};
pub(crate) use emit::{emit_direct_call, emit_function};
