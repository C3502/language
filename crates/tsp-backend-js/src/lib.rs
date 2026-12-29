//! JavaScript (ESM) backend for TSP.

mod emit;
mod runtime;

use tsp_diagnostics::DiagnosticBag;
use tsp_ir::{lower_program, CoreProgram};
use tsp_sema::SemanticModel;

/// Result of compiling a TSP program to JavaScript.
pub struct JsEmitOutput {
    pub code: String,
    pub diagnostics: DiagnosticBag,
}

/// Emits ESM JavaScript for an already lowered [`CoreProgram`].
pub fn emit_program(program: &CoreProgram) -> JsEmitOutput {
    JsEmitOutput {
        code: emit::emit_program(program, None),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Emits an already lowered program with semantic-model runtime classification.
pub fn emit_program_with_model(program: &CoreProgram, model: &SemanticModel) -> JsEmitOutput {
    JsEmitOutput {
        code: emit::emit_program(program, Some(model)),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Lowers a semantic model without macro expansion and emits JavaScript.
pub fn compile_model_no_macros(model: &SemanticModel) -> JsEmitOutput {
    let program = lower_program(model);
    emit_program_with_model(&program, model)
}

/// Compatibility alias for the no-macro backend entry point.
pub fn compile_model(model: &SemanticModel) -> JsEmitOutput {
    compile_model_no_macros(model)
}
