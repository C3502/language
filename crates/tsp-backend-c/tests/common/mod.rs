use tsp_backend_c::CEmitOutput;
use tsp_diagnostics::DiagnosticBag;
use tsp_ir::lower_program;
use tsp_sema::SemanticModel;

pub fn compile_model_to_c(model: &SemanticModel) -> CEmitOutput {
    let expanded = tsp_macro::expand_model(model);
    let program = lower_program(&expanded.model);
    let mut diagnostics = DiagnosticBag::new();
    diagnostics.extend(expanded.all_diagnostics_in_raw_coordinates());
    diagnostics.extend(expanded.map_diagnostics_to_raw(program.diagnostics.clone()));
    let output = tsp_backend_c::emit_program(&program);
    CEmitOutput {
        code: output.code,
        diagnostics,
    }
}

#[allow(dead_code)]
pub fn compile_model_to_js(model: &SemanticModel) -> tsp_backend_js::JsEmitOutput {
    let expanded = tsp_macro::expand_model(model);
    let program = lower_program(&expanded.model);
    let mut diagnostics = DiagnosticBag::new();
    diagnostics.extend(expanded.all_diagnostics_in_raw_coordinates());
    diagnostics.extend(expanded.map_diagnostics_to_raw(program.diagnostics.clone()));
    let output = tsp_backend_js::emit_program(&program);
    tsp_backend_js::JsEmitOutput {
        code: output.code,
        diagnostics,
    }
}
