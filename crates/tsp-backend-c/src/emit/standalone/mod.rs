//! Self-contained C11 backend for programs that need no TSP runtime.
//!
//! This module unifies the former scalar-only and extended (POD class and
//! monomorphic array) emitters behind one type solver and one body emitter.
//! Any construct outside the subset makes [`try_emit_standalone`] return
//! `None`, which selects the regular runtime-backed emitter instead.

mod analyze;
mod body;
mod constraints;
mod emit_c;
mod prelude;
mod resolve;
mod types;
mod validate;

#[cfg(test)]
mod tests;

use tsp_ir::CoreProgram;

/// A self-contained C11 translation unit together with the link facts the
/// driver needs.  `needs_math` replaces sniffing the generated source for a
/// marker macro.
pub(crate) struct StandaloneUnit {
    pub(crate) source: String,
    pub(crate) needs_math: bool,
}

/// Attempts to emit `program` as a self-contained C11 translation unit.
///
/// Returns `None` when the program uses a construct outside the standalone
/// subset; the caller must then fall back to the runtime-backed emitter.
pub(crate) fn try_emit_standalone(program: &CoreProgram) -> Option<StandaloneUnit> {
    let (plan, owners, solution) = analyze::analyze(program)?;
    let (source, needs_math) = emit_c::emit_c_program(program, &plan, &owners, &solution)?;
    Some(StandaloneUnit { source, needs_math })
}
