//! C11 native backend for TSP.

mod driver;
mod emit;
mod runtime_lib;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tsp_diagnostics::{render_all, DiagnosticBag};
use tsp_ir::{lower_program, CoreProgram};
use tsp_sema::SemanticModel;

pub use driver::compile_c_to_binary;

#[derive(Clone, Debug, Default)]
pub struct NativeOptions {
    pub opt_level: u8,
    pub sanitize: bool,
    pub interrupt: Option<Arc<AtomicBool>>,
}

#[derive(Clone, Debug)]
pub struct CEmitOutput {
    pub code: String,
    pub diagnostics: DiagnosticBag,
}

/// Emits a complete C11 translation unit for a lowered Core program.
pub fn emit_program(program: &CoreProgram) -> CEmitOutput {
    CEmitOutput {
        code: emit::emit_program(program),
        diagnostics: program.diagnostics.clone(),
    }
}

/// Lowers a semantic model without macro expansion and emits C11.
pub fn compile_model_no_macros(model: &SemanticModel) -> CEmitOutput {
    let program = lower_program(model);
    let output = emit_program(&program);
    CEmitOutput {
        code: output.code,
        diagnostics: {
            let mut diagnostics = DiagnosticBag::new();
            diagnostics.extend(model.diagnostics());
            diagnostics.extend(output.diagnostics.iter().cloned());
            diagnostics
        },
    }
}

/// Compatibility alias for the no-macro backend entry point.
pub fn compile_model_to_c(model: &SemanticModel) -> CEmitOutput {
    compile_model_no_macros(model)
}

pub fn compile_model_to_binary(
    model: &SemanticModel,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let output = compile_model_no_macros(model);
    if output.diagnostics.has_errors() {
        return Err(render_all(&output.diagnostics.into_vec(), model.sources()));
    }
    let program = lower_program(model);
    compile_program_to_binary(&program, output_bin, options)
}

pub fn compile_program_to_binary(
    program: &CoreProgram,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let user_source = emit::emit_user_program(program);
    driver::compile_user_source_to_binary(&user_source, output_bin, options)
}

pub fn compile_source_to_binary(
    source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let model = SemanticModel::analyze_file("<native>", source);
    compile_model_to_binary(&model, output_bin, options)
}
