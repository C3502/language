//! Shared runtime regressions exercised in the evaluator and both code generators.

use tsp_diagnostics::render_all;
use tsp_ir::lower_program;
use tsp_macro::{EvalCapabilities, Evaluator, RuntimeValue};
use tsp_sema::{MemoryFs, SemanticModel};

fn main_returns(model: &SemanticModel, value: RuntimeValue) {
    assert!(
        !model.has_errors(),
        "{}",
        render_all(&model.diagnostics(), model.sources())
    );
    let program = lower_program(model);
    assert!(
        !program.diagnostics.has_errors(),
        "{:?}",
        program.diagnostics
    );
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::macro_runtime());
    assert_eq!(
        evaluator.call_function_by_name("main", vec![]).unwrap(),
        value
    );
}

#[test]
fn namespace_exports_are_live_bindings() {
    let model =
        SemanticModel::analyze_file("/main.tsp", include_str!("fixtures/round7/namespaces.tsp"));
    main_returns(&model, RuntimeValue::Int(219));
}

#[test]
fn imported_namespace_exports_share_live_bindings() {
    let fs = MemoryFs::new()
        .with("/main.tsp", include_str!("fixtures/round7/imported.tsp"))
        .with(
            "/exported.tsp",
            include_str!("fixtures/round7/exported.tsp"),
        );
    main_returns(
        &SemanticModel::analyze_project("/main.tsp", &fs),
        RuntimeValue::Int(920),
    );
}

#[test]
fn overloaded_values_bind_the_exact_slots() {
    let model =
        SemanticModel::analyze_file("/main.tsp", include_str!("fixtures/round7/overloads.tsp"));
    main_returns(
        &model,
        RuntimeValue::String(
            "12,2,2,ok,3,4,4,6,5,5,4,11,14,21,22,31,36,32,36,46,56,3,4,4,true".into(),
        ),
    );
}

#[test]
fn parenthesized_arrows_defaults_and_initialized_receiver_capture() {
    let model =
        SemanticModel::analyze_file("/main.tsp", include_str!("fixtures/round7/arrows.tsp"));
    main_returns(
        &model,
        RuntimeValue::PromiseResolved(Box::new(RuntimeValue::String(
            "41,42,42,7,42,2,17,1,42,8,6".into(),
        ))),
    );
}
