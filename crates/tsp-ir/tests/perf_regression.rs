//! Performance regression tests for Core IR expansion, lowering, and evaluation.
//!
//! Each test prints its measured timing and enforces a generous upper bound
//! suitable for debug builds while still catching large-scale regressions.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tsp_ir::{eval_named, expand_model, lower_program, EvalCapabilities, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn expand_and_lower_hello_showcase_within_budget() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello.tsp");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    let path_text = path.to_string_lossy().into_owned();

    let started = Instant::now();
    let model = SemanticModel::analyze_file(&path_text, &text);
    assert!(model.symbols().symbol_count() > 0);
    let expanded = expand_model(&model);
    assert!(
        !expanded.has_errors(),
        "hello.tsp should expand cleanly: {:?}",
        expanded.all_diagnostics()
    );
    let program = lower_program(&expanded.model);
    let elapsed = started.elapsed();

    println!(
        "expand_lower_hello: {elapsed:?} ({} modules, {} functions, {} enums)",
        program.modules.len(),
        program.functions.len(),
        program.enums.len()
    );
    assert!(
        !program.modules.is_empty(),
        "hello.tsp should lower modules"
    );
    assert!(
        !program.functions.is_empty(),
        "hello.tsp should lower functions"
    );
    assert!(
        elapsed < Duration::from_secs(15),
        "expand + lower hello.tsp took {elapsed:?}, expected under 15s"
    );
}

#[test]
fn evaluator_ten_thousand_step_loop_within_budget() {
    let source = r#"
function sumTo(limit: Int): Int {
  let total = 0;
  for (let i = 0; i < limit; i++) {
    total += 1;
  }
  return total;
}
"#;
    let model = SemanticModel::analyze_file("/loop.tsp", source);
    assert!(
        !model.has_errors(),
        "loop source should analyze cleanly: {:?}",
        model.diagnostics()
    );
    let program = lower_program(&model);

    let capabilities = EvalCapabilities::compile_time().with_max_steps(10_000_000);
    let started = Instant::now();
    let result = eval_named(
        &program,
        "sumTo",
        vec![RuntimeValue::Int(10_000)],
        capabilities,
    )
    .unwrap_or_else(|error| panic!("evaluating 10,000-iteration loop failed: {error}"));
    let elapsed = started.elapsed();

    println!("evaluator_loop: 10,000 iterations in {elapsed:?}");
    assert_eq!(result, RuntimeValue::Int(10_000));
    assert!(
        elapsed < Duration::from_secs(10),
        "10,000-iteration loop took {elapsed:?}, expected under 10s"
    );
}
