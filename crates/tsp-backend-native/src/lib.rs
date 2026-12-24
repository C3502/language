//! Native LLVM IR code generation backend for the TSP language.
//!
//! The backend emits target-independent LLVM IR (`.ll` text) for the supported
//! subset of the TSP language; anything outside that subset produces a
//! `backend-unsupported` diagnostic instead of being silently dropped.
//!
//! Pipeline: macro-expanded AST -> [`mir`] -> LLVM IR `.ll` text. Code
//! generation, optimization, linking, and platform signing are delegated to
//! `clang`.

mod capture;
pub mod emit;
pub mod mir;
mod modules;
pub mod names;
mod runtime;
mod runtime_collections;
mod runtime_encoding;
mod runtime_iterators;
mod runtime_math;
mod runtime_stdlib;
mod runtime_stdlib_extra;
mod runtime_stdlib_more;
mod runtime_time;
mod runtime_timer;
mod runtime_unicode_norm;

pub use emit::{
    emit_expanded_project_with_options, emit_module, emit_module_with_options, emit_project,
    emit_project_with_options, EmitOptions,
};
pub use mir::{LowerOptions, LowerResult, MirExpression, MirModule, MirStatement};
