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
        code: emit::emit_program(program, None),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Lowers `model` to Core IR and emits ESM JavaScript for it.
///
/// If `model` declares user macros, compile-time expansion runs first and the
/// emitted module is produced from the expanded semantic model.
pub fn compile_model(model: &SemanticModel) -> JsEmitOutput {
    if tsp_ir::has_user_macros(model) {
        let expanded = tsp_ir::expand_model(model);
        if expanded.has_errors() {
            let mut diagnostics = DiagnosticBag::new();
            diagnostics.extend(expanded.all_diagnostics_in_raw_coordinates());
            return JsEmitOutput {
                code: String::new(),
                diagnostics,
            };
        }
        let program = tsp_ir::lower_program(&expanded.model);
        let mut output = JsEmitOutput {
            code: emit::emit_program(&program, Some(&expanded.model)),
            diagnostics: program.diagnostics.clone(),
        };
        let mut diagnostics = DiagnosticBag::new();
        let lowering_diagnostics = std::mem::take(&mut output.diagnostics);
        let lowering_diagnostics = expanded.map_diagnostics_to_raw(lowering_diagnostics.into_vec());
        diagnostics.extend(expanded.diagnostics);
        diagnostics.extend(lowering_diagnostics);
        output.diagnostics = diagnostics;
        return output;
    }
    let program = tsp_ir::lower_program(model);
    JsEmitOutput {
        code: emit::emit_program(&program, Some(model)),
        diagnostics: program.diagnostics.clone(),
    }
}
