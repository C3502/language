//! Top-level orchestration for TSP compilation.

mod session;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use tsp_backend_c::{CEmitOutput, NativeOptions};
use tsp_backend_js::JsEmitOutput;
use tsp_diagnostics::DiagnosticBag;
use tsp_ir::CoreProgram;
use tsp_sema::SemanticModel;

pub use session::{CompileError, CompileSession, CompiledProgram, PreparedModel};
pub use tsp_backend_dtsp::{
    emit_declaration_file, emit_declaration_graph, emit_entry_declaration_file,
    EmittedDeclarationFile,
};

/// Emits the declaration graph for a model that has already completed macro
/// expansion and final semantic analysis.
///
/// Callers that have prepared a [`CompileSession`] should use this entry point
/// instead of passing [`PreparedModel::model`] to [`emit_declaration_graph`]
/// directly; the prepared model is the exact semantic snapshot whose expanded
/// source map matches the declaration emitter's AST spans.
pub fn emit_prepared_declaration_graph(
    prepared: &PreparedModel,
    entry_output_dtsp_path: &Path,
) -> Result<Vec<EmittedDeclarationFile>, String> {
    let model = prepared.model();
    emit_declaration_graph(model, model.modules().entry, entry_output_dtsp_path)
}

pub fn compile_js_model(model: &SemanticModel) -> JsEmitOutput {
    compile_js_session(CompileSession::new(model))
}

pub fn compile_js_prepared(prepared: PreparedModel) -> JsEmitOutput {
    compile_js_session(CompileSession::from_prepared(prepared))
}

pub fn compile_js_session(session: CompileSession<'_>) -> JsEmitOutput {
    let compiled = match session.compile() {
        Ok(compiled) => compiled,
        Err(CompileError::Interrupted) => return empty_js_output(),
    };
    if compiled.has_errors() {
        return JsEmitOutput {
            code: String::new(),
            diagnostics: compiled.full_diagnostics(),
        };
    }
    let mut output = tsp_backend_js::emit_program_with_model(&compiled.program, compiled.model());
    output.diagnostics = compiled.diagnostics;
    output
}

pub fn compile_c_model(model: &SemanticModel) -> CEmitOutput {
    compile_c_with_session(CompileSession::new(model)).unwrap_or_else(|_| CEmitOutput {
        code: String::new(),
        diagnostics: DiagnosticBag::new(),
    })
}

pub fn compile_c_with_interrupt(
    model: &SemanticModel,
    interrupt: Option<&AtomicBool>,
) -> Result<CEmitOutput, CompileError> {
    let session = CompileSession::with_atomic_interrupt(model, interrupt);
    compile_c_with_session(session)
}

fn compile_c_with_session(session: CompileSession<'_>) -> Result<CEmitOutput, CompileError> {
    let compiled = session.compile()?;
    let diagnostics = compiled.full_diagnostics();
    let code = if diagnostics.has_errors() {
        String::new()
    } else {
        tsp_backend_c::emit_program(&compiled.program).code
    };
    Ok(CEmitOutput { code, diagnostics })
}

pub fn build_native_model(
    model: &SemanticModel,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let session = CompileSession::with_interrupt(model, options.interrupt.as_ref());
    let compiled = session
        .compile()
        .map_err(|_| "native compilation interrupted".to_owned())?;
    if compiled.has_errors() {
        return Err(tsp_diagnostics::render_all(
            &compiled.full_diagnostics().into_vec(),
            compiled.codegen_sources(),
        ));
    }
    tsp_backend_c::compile_program_to_binary(&compiled.program, output_bin, options)
}

pub fn build_native_prepared(
    prepared: PreparedModel,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let session =
        CompileSession::from_prepared_with_interrupt(prepared, options.interrupt.as_ref());
    let compiled = session
        .compile()
        .map_err(|_| "native compilation interrupted".to_owned())?;
    if compiled.has_errors() {
        return Err(tsp_diagnostics::render_all(
            &compiled.full_diagnostics().into_vec(),
            compiled.codegen_sources(),
        ));
    }
    tsp_backend_c::compile_program_to_binary(&compiled.program, output_bin, options)
}

fn empty_js_output() -> JsEmitOutput {
    JsEmitOutput {
        code: String::new(),
        diagnostics: DiagnosticBag::new(),
    }
}

#[allow(dead_code)]
fn _emit_core(program: &CoreProgram) -> JsEmitOutput {
    tsp_backend_js::emit_program(program)
}
