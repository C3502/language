//! C11 native backend for TSP.
//!
//! Consumes only [`tsp_ir::CoreProgram`] and emits clean, human-readable C11
//! paired with a modular C11 runtime compiled by the host C compiler (`cc`/`clang`).

mod driver;
mod emit;
mod runtime_lib;

use std::path::Path;

use tsp_diagnostics::{render_all, DiagnosticBag};
use tsp_ir::CoreProgram;
use tsp_sema::SemanticModel;

pub use driver::compile_c_to_binary;

/// Options controlling native compilation by the host C compiler.
#[derive(Clone, Debug, Default)]
pub struct NativeOptions {
    /// Optimization level passed as `-O{opt_level}` when greater than zero.
    pub opt_level: u8,
    /// Enables AddressSanitizer and UndefinedBehaviorSanitizer.
    pub sanitize: bool,
    /// Forces Boehm GC on/off; `None` probes `pkg-config bdw-gc`.
    pub use_boehm_gc: Option<bool>,
}

/// Result of lowering a semantic model or Core program to C11 source.
#[derive(Clone, Debug)]
pub struct CEmitOutput {
    /// Complete, self-contained C11 translation unit.
    pub code: String,
    /// Diagnostics collected during lowering and emission.
    pub diagnostics: DiagnosticBag,
}

/// Emits a complete C11 translation unit for a lowered Core program.
pub fn emit_program(program: &CoreProgram) -> CEmitOutput {
    let code = emit::emit_program(program);
    CEmitOutput {
        code,
        diagnostics: program.diagnostics.clone(),
    }
}

fn model_to_c_parts(model: &SemanticModel) -> (CEmitOutput, Option<String>) {
    if tsp_ir::has_user_macros(model) {
        let expanded = tsp_ir::expand_model(model);
        if expanded.has_errors() {
            let mut diagnostics = DiagnosticBag::new();
            diagnostics.extend(expanded.all_diagnostics());
            return (
                CEmitOutput {
                    code: String::new(),
                    diagnostics,
                },
                None,
            );
        }
        let program = tsp_ir::lower_program(&expanded.model);
        let (self_contained, user) = emit::emit_program_parts(&program);
        let mut diagnostics = DiagnosticBag::new();
        diagnostics.extend(expanded.diagnostics);
        diagnostics.extend(program.diagnostics.clone().into_vec());
        return (
            CEmitOutput {
                code: self_contained,
                diagnostics,
            },
            Some(user),
        );
    }
    let program = tsp_ir::lower_program(model);
    let (self_contained, user) = emit::emit_program_parts(&program);
    let mut diagnostics = program.diagnostics.clone();
    if model.has_errors() {
        diagnostics.extend(model.diagnostics());
    }
    (
        CEmitOutput {
            code: self_contained,
            diagnostics,
        },
        Some(user),
    )
}

/// Lowers a checked semantic model and emits its C11 translation unit.
///
/// If `model` declares user macros, compile-time expansion runs first and the
/// emitted unit is produced from the expanded semantic model.
pub fn compile_model_to_c(model: &SemanticModel) -> CEmitOutput {
    model_to_c_parts(model).0
}

/// Lowers a checked semantic model and compiles it to a native executable,
/// linking against the cached precompiled C runtime object.
///
/// Diagnostics are rendered with the shared [`tsp_diagnostics`] renderer when
/// lowering fails.
pub fn compile_model_to_binary(
    model: &SemanticModel,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let (output, user) = model_to_c_parts(model);
    if output.diagnostics.has_errors() {
        return Err(render_all(&output.diagnostics.into_vec(), model.sources()));
    }
    let user_source = user.unwrap_or(output.code);
    driver::compile_user_source_to_binary(&user_source, output_bin, options)
}

/// Convenience wrapper writing a C11 translation unit into a native binary.
pub fn compile_source_to_binary(
    source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let model = SemanticModel::analyze_file("<native>", source);
    if !tsp_ir::has_user_macros(&model) && model.has_errors() {
        return Err(render_all(&model.diagnostics(), model.sources()));
    }
    compile_model_to_binary(&model, output_bin, options)
}
