//! Regression coverage for evaluator state sharing, resource limits, and
//! value-cycle safety.

use tsp_diagnostics::{SourceId, Span};
use tsp_ir::{lower_program, CoreExpr, CoreExprKind, CoreProgram};
use tsp_macro::{eval_named, EvalCapabilities, EvalError, Evaluator, RuntimeValue};
use tsp_sema::{ty::TypeId, SemanticModel};

fn lower_ok(source: &str) -> CoreProgram {
    let model = SemanticModel::analyze_file("regressions.tsp", source);
    assert!(
        !model.has_errors(),
        "unexpected semantic errors: {:?}",
        model.diagnostics()
    );
    let program = lower_program(&model);
    assert!(program
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity != tsp_diagnostics::Severity::Error));
    program
}

fn eval(program: &CoreProgram, name: &str) -> Result<RuntimeValue, EvalError> {
    eval_named(program, name, vec![], EvalCapabilities::compile_time())
}

#[test]
fn mutable_closure_captures_share_a_live_cell() {
    let program = lower_ok(
        r#"
interface IntFn { (): Int; }

function run(): Int {
  let value = 0;
  const increment: IntFn = (): Int => { value = value + 1; return value; };
  const observe: IntFn = (): Int => value;
  increment();
  increment();
  return observe() * 10 + value;
}
"#,
    );
    assert_eq!(eval(&program, "run").unwrap(), RuntimeValue::Int(22));
}

#[test]
fn failed_class_static_initialization_is_not_marked_successful() {
    let program = lower_ok(
        r#"
class Broken {
  static { let value: Int = 1 / 0; }
}

function run(): Int {
  Broken();
  return 1;
}
"#,
    );
    let mut evaluator = Evaluator::new(&program);
    let first = evaluator.call_function_by_name("run", vec![]);
    let second = evaluator.call_function_by_name("run", vec![]);
    for result in [first, second] {
        match result {
            Err(EvalError::Trap(message)) => assert!(message.contains("division by zero")),
            other => panic!("expected repeated static-init trap, got {other:?}"),
        }
    }
}

#[test]
fn stringify_handles_self_referential_sequences() {
    let value = RuntimeValue::array(Vec::new());
    if let RuntimeValue::Array(items) = &value {
        items.borrow_mut().push(value.clone());
    } else {
        unreachable!();
    }
    assert_eq!(value.stringify(), "[[Circular]]");
}

#[test]
fn tuple_mutators_trap_while_read_methods_remain_available() {
    let program = lower_ok("function marker(): Int { return 0; }");
    let tuple = CoreExpr {
        kind: CoreExprKind::MakeTuple {
            is_readonly: false,
            elements: vec![
                CoreExpr {
                    kind: CoreExprKind::Const(tsp_ir::CoreConst::Int(1)),
                    ty: TypeId::UNKNOWN,
                    span: Span::new(SourceId(0), 0, 0),
                },
                CoreExpr {
                    kind: CoreExprKind::Const(tsp_ir::CoreConst::Int(2)),
                    ty: TypeId::UNKNOWN,
                    span: Span::new(SourceId(0), 0, 0),
                },
            ],
        },
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    let call = CoreExpr {
        kind: CoreExprKind::CallMethod {
            object: Box::new(tuple.clone()),
            method: "push".to_string(),
            optional: false,
            args: vec![CoreExpr {
                kind: CoreExprKind::Const(tsp_ir::CoreConst::Int(3)),
                ty: TypeId::UNKNOWN,
                span: Span::new(SourceId(0), 0, 0),
            }],
        },
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    let mut evaluator = Evaluator::new(&program);
    match evaluator.eval_expr_in_module(program.entry, &call) {
        Err(EvalError::Trap(message)) => assert!(message.contains("cannot mutate Tuple")),
        other => panic!("expected tuple mutation trap, got {other:?}"),
    }

    let read = CoreExpr {
        kind: CoreExprKind::CallMethod {
            object: Box::new(tuple),
            method: "at".to_string(),
            optional: false,
            args: vec![CoreExpr {
                kind: CoreExprKind::Const(tsp_ir::CoreConst::Int(1)),
                ty: TypeId::UNKNOWN,
                span: Span::new(SourceId(0), 0, 0),
            }],
        },
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    assert_eq!(
        evaluator.eval_expr_in_module(program.entry, &read).unwrap(),
        RuntimeValue::Int(2)
    );
}

#[test]
fn string_and_array_growth_limits_are_enforced() {
    let program = lower_ok(
        r#"
function oversizedString(): String {
  const text: String = "a";
  return text.repeat(16_777_216) + "x";
}
"#,
    );
    assert!(matches!(
        eval(&program, "oversizedString"),
        Err(EvalError::Trap(_))
    ));

    let int_expr = |value| CoreExpr {
        kind: CoreExprKind::Const(tsp_ir::CoreConst::Int(value)),
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    let array_call = CoreExpr {
        kind: CoreExprKind::Call {
            callee: Box::new(CoreExpr {
                kind: CoreExprKind::StdBuiltin {
                    module: "std".to_string(),
                    name: "Array".to_string(),
                },
                ty: TypeId::UNKNOWN,
                span: Span::new(SourceId(0), 0, 0),
            }),
            args: vec![int_expr(1_000_000)],
        },
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    let push = CoreExpr {
        kind: CoreExprKind::CallMethod {
            object: Box::new(array_call),
            method: "push".to_string(),
            optional: false,
            args: vec![int_expr(0)],
        },
        ty: TypeId::UNKNOWN,
        span: Span::new(SourceId(0), 0, 0),
    };
    let mut evaluator = Evaluator::new(&program);
    assert!(matches!(
        evaluator.eval_expr_in_module(program.entry, &push),
        Err(EvalError::Trap(_))
    ));
}

#[test]
fn checked_stringification_rejects_exponential_shared_graphs() {
    let mut value = RuntimeValue::array(Vec::new());
    for _ in 0..30 {
        value = RuntimeValue::array(vec![value.clone(), value]);
    }
    assert!(value.stringify_checked(1024, 64).is_err());
}
