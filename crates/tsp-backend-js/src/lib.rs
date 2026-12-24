//! JavaScript (ESM) backend for TSP.
//!
//! The backend lowers a checked [`tsp_sema::SemanticModel`] into the Core IR and
//! then emits one self-contained ES module. Generated modules begin with a
//! compact runtime (see `runtime`) and keep a direct, human-readable mapping
//! between Core IR declarations and JavaScript declarations.

mod emit;
mod runtime;

use tsp_diagnostics::DiagnosticBag;
use tsp_ir::ir::CoreProgram;
use tsp_sema::SemanticModel;

/// Result of compiling a TSP program to JavaScript.
pub struct JsEmitOutput {
    /// Generated ES module source.
    pub code: String,
    /// Diagnostics collected while lowering and emitting.
    pub diagnostics: DiagnosticBag,
}

/// Emits ESM JavaScript for an already lowered [`CoreProgram`].
pub fn emit_program(program: &CoreProgram) -> JsEmitOutput {
    JsEmitOutput {
        code: emit::emit_program(program),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Lowers `model` to Core IR and emits ESM JavaScript for it.
pub fn compile_model(model: &SemanticModel) -> JsEmitOutput {
    let program = tsp_ir::lower_program(model);
    emit_program(&program)
}
