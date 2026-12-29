//! JavaScript (ESM) backend for TSP.
//!
//! The backend lowers a checked [`tsp_sema::SemanticModel`] into the Core IR and
//! then emits one self-contained ES module. Generated modules begin with a
//! compact runtime (see `runtime`) and keep a direct, human-readable mapping
//! between Core IR declarations and JavaScript declarations.

mod emit;
mod runtime;

use tsp_diagnostics::DiagnosticBag;
use tsp_ir::CoreProgram;
use tsp_macro::{CompileError, CompileSession, PreparedModel};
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

/// Emits an already lowered program while retaining the semantic model used
/// for runtime feature classification.
pub fn emit_program_with_model(program: &CoreProgram, model: &SemanticModel) -> JsEmitOutput {
    JsEmitOutput {
        code: emit::emit_program(program, Some(model)),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Lowers `model` to Core IR and emits ESM JavaScript for it.
///
/// If `model` declares user macros, compile-time expansion runs first and the
/// emitted module is produced from the expanded semantic model.
pub fn compile_model(model: &SemanticModel) -> JsEmitOutput {
    compile_session(CompileSession::new(model))
}

/// Emits JavaScript from a model prepared by [`tsp_macro::CompileSession`].
///
/// Taking ownership makes it possible for a CLI or another front end to
/// inspect expansion diagnostics and then hand the exact same snapshot to
/// this backend without expanding it again.
pub fn compile_prepared_model(prepared: PreparedModel) -> JsEmitOutput {
    compile_session(CompileSession::from_prepared(prepared))
}

fn compile_session(mut session: CompileSession) -> JsEmitOutput {
    let prepared = match session.prepare_for_codegen() {
        Ok(prepared) => prepared,
        Err(CompileError::Interrupted) => {
            // This helper is used by the legacy public API, which has no
            // interrupt parameter. The session constructors above therefore
            // cannot observe interruption here.
            return JsEmitOutput {
                code: String::new(),
                diagnostics: DiagnosticBag::new(),
            };
        }
    };
    if prepared.had_user_macros() && prepared.has_errors() {
        let mut diagnostics = DiagnosticBag::new();
        diagnostics.extend(prepared.all_diagnostics_in_raw_coordinates());
        return JsEmitOutput {
            code: String::new(),
            diagnostics,
        };
    }

    let compiled = match session.compile() {
        Ok(compiled) => compiled,
        Err(CompileError::Interrupted) => {
            return JsEmitOutput {
                code: String::new(),
                diagnostics: DiagnosticBag::new(),
            };
        }
    };
    JsEmitOutput {
        code: emit::emit_program(&compiled.program, Some(compiled.model())),
        diagnostics: compiled.diagnostics,
    }
}
