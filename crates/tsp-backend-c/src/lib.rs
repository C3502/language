//! C11 native backend for TSP.
//!
//! The emitter consumes only [`tsp_ir::CoreProgram`] and emits clean,
//! human-readable C11 paired with a modular C11 runtime compiled by the host C
//! compiler (`cc`/`clang`). Model entry points use `tsp-macro` to prepare
//! compile-time expansion before lowering to that Core IR.

mod driver;
mod emit;
mod runtime_lib;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tsp_diagnostics::{render_all, DiagnosticBag};
use tsp_ir::CoreProgram;
use tsp_macro::{CompileError, CompileSession};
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
    /// Cooperative cancellation flag polled while external compiler or Cargo
    /// subprocesses are running.
    pub interrupt: Option<Arc<AtomicBool>>,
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

fn lower_model(model: &SemanticModel) -> (Option<CoreProgram>, DiagnosticBag) {
    lower_session(CompileSession::new(model))
        .expect("a compile session without an interrupt cannot be interrupted")
}

fn lower_session(
    mut session: CompileSession,
) -> Result<(Option<CoreProgram>, DiagnosticBag), CompileError> {
    let prepared = session.prepare_for_codegen()?;
    let has_user_macros = prepared.had_user_macros();
    if has_user_macros && prepared.has_errors() {
        let mut diagnostics = DiagnosticBag::new();
        diagnostics.extend(prepared.all_diagnostics_in_raw_coordinates());
        return Ok((None, diagnostics));
    }

    let compiled = session.compile()?;
    let diagnostics = compiled.c_codegen_diagnostics();
    Ok((Some(compiled.program), diagnostics))
}

/// Lowers a checked semantic model and emits its C11 translation unit.
///
/// If `model` declares user macros, compile-time expansion runs first and the
/// emitted unit is produced from the expanded semantic model.
pub fn compile_model_to_c(model: &SemanticModel) -> CEmitOutput {
    let (program, diagnostics) = lower_model(model);
    let code = program.as_ref().map(emit::emit_program).unwrap_or_default();
    CEmitOutput { code, diagnostics }
}

/// Lowers a checked semantic model and compiles it to a native executable,
/// linking against the cached, modular C runtime archive.
///
/// Diagnostics are rendered with the shared [`tsp_diagnostics`] renderer when
/// lowering fails.
pub fn compile_model_to_binary(
    model: &SemanticModel,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    if options
        .interrupt
        .as_ref()
        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
    {
        return Err(driver::INTERRUPTED_MESSAGE.to_owned());
    }
    let (program, diagnostics) = lower_session(CompileSession::with_interrupt(
        model,
        options.interrupt.as_ref(),
    ))
    .map_err(|_| driver::INTERRUPTED_MESSAGE.to_owned())?;
    let Some(program) = program.filter(|_| !diagnostics.has_errors()) else {
        return Err(render_all(&diagnostics.into_vec(), model.sources()));
    };
    compile_program_to_binary(&program, output_bin, options)
}

/// Compiles an already lowered Core program to a native executable.
pub fn compile_program_to_binary(
    program: &CoreProgram,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let user_source = emit::emit_user_program(program);
    driver::compile_user_source_to_binary(&user_source, output_bin, options)
}

/// Convenience wrapper writing a C11 translation unit into a native binary.
pub fn compile_source_to_binary(
    source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let model = SemanticModel::analyze_file("<native>", source);
    if !tsp_macro::has_user_macros(&model) && model.has_errors() {
        return Err(render_all(&model.diagnostics(), model.sources()));
    }
    compile_model_to_binary(&model, output_bin, options)
}
