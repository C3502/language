use tsp_diagnostics::render_all;
use tsp_ir::lower_program;
use tsp_macro::{Evaluator, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn widened_constructor_values_select_the_class_overload_and_initialize_fields() {
    let model = SemanticModel::analyze_file(
        "main.tsp",
        include_str!("fixtures/round8/construct-values.tsp"),
    );
    assert!(
        !model.has_errors(),
        "{}",
        render_all(&model.diagnostics(), model.sources())
    );
    let program = lower_program(&model);
    let value = Evaluator::new(&program)
        .call_function_by_name("main", vec![])
        .unwrap();
    assert_eq!(value, RuntimeValue::String("15,15,102,33,205,41,42".into()));
}
