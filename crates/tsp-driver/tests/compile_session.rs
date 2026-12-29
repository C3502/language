use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tsp_driver::{CompileError, CompileSession};
use tsp_sema::SemanticModel;

#[test]
fn compile_session_caches_preparation_and_honors_interrupts() {
    let model = SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let mut session = CompileSession::new(&model);
    let first = session
        .prepare_for_codegen()
        .expect("first preparation should succeed") as *const _;
    let second = session
        .prepare_for_codegen()
        .expect("second preparation should use the cache") as *const _;
    assert_eq!(first, second);
    let compiled = session.compile().expect("lowering should succeed");
    assert!(!compiled.has_errors());

    let interrupt = Arc::new(AtomicBool::new(true));
    let mut interrupted = CompileSession::with_interrupt(&model, Some(&interrupt));
    assert!(matches!(
        interrupted.prepare_for_codegen(),
        Err(CompileError::Interrupted)
    ));
    assert!(interrupt.load(Ordering::SeqCst));
}
