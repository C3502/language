//! Shared desugared Core IR, the single IR lowering pass, and its printer.
//!
//! Downstream backends consume [`ir::CoreProgram`] only; they never inspect the
//! original syntax tree. The lowering pass in [`lower`] is the compiler's
//! single desugaring center, and [`printer`] provides a stable textual dump.

pub mod ir;
pub mod lower;
pub mod printer;

pub use ir::*;
pub use lower::lower_program;
pub use printer::format_program;
