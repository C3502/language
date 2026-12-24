//! Canonical module layout for the v0.1.62 standard library.
//!
//! The frontend uses these tables for import validation and for assigning
//! type-argument arity to imported standard-library symbols. Runtime
//! implementations live outside the compiler.

mod ast;

pub(super) use ast::exports as ast_exports;

mod contracts;
mod exports;
mod model;

pub use contracts::*;
pub use exports::*;
pub use model::*;
