use tsp_backend_js::JsEmitOutput;
use tsp_diagnostics::DiagnosticBag;
use tsp_ir::lower_program;
use tsp_sema::SemanticModel;

pub fn compile_model_with_macros(model: &SemanticModel) -> JsEmitOutput {
    let expanded = tsp_macro::expand_model(model);
    let program = lower_program(&expanded.model);
    let mut diagnostics = DiagnosticBag::new();
    diagnostics.extend(expanded.all_diagnostics_in_raw_coordinates());
    diagnostics.extend(expanded.map_diagnostics_to_raw(program.diagnostics.clone()));
    let mut output = tsp_backend_js::emit_program_with_model(&program, &expanded.model);
    output.diagnostics = diagnostics;
    output
}
