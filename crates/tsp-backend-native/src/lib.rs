//! Native code generation backend for the TSP language.
//!
//! The first milestone targets `aarch64-apple-darwin` and emits AT&T-syntax
//! assembly for the same deliberately small subset as the JavaScript backend;
//! anything outside that subset produces a `backend-unsupported` diagnostic
//! instead of being silently dropped.
//!
//! Pipeline: macro-expanded AST -> [`mir`] -> [`aarch64`] emitter -> `.s`
//! text. Linking and code signing are left to the system `cc` toolchain.

pub mod aarch64;
pub mod emit;
pub mod mir;
pub mod names;
pub mod regs;
mod runtime;

pub use emit::{emit_module, emit_module_with_options, emit_project, EmitOptions};
pub use mir::{LowerOptions, LowerResult, MirExpression, MirModule, MirStatement};
