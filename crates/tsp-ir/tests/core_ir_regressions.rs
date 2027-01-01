use tsp_diagnostics::{DiagnosticBag, SourceId, Span};
use tsp_ir::{
    format_program, lower_program, ClassId, CoreClass, CoreFunction, CoreMethod, CoreMethodAlias,
    CoreModule, CoreProgram, CoreStmt, DispatchType, FuncId,
};
use tsp_sema::SemanticModel;

fn span() -> Span {
    Span::new(SourceId(0), 0, 0)
}

fn model(source: &str) -> SemanticModel {
    let model = SemanticModel::analyze_file("main.tsp", source);
    assert!(
        !model.has_errors(),
        "unexpected semantic diagnostics: {:#?}",
        model.diagnostics()
    );
    model
}

fn lowered_function<'a>(program: &'a CoreProgram, name: &str) -> &'a CoreFunction {
    let id = program
        .find_function_by_name(name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    program.function(id).expect("function handle")
}

#[test]
fn assignment_expression_returns_cached_value_without_rereading_target() {
    let program = lower_program(&model(
        r#"
class Box {
  data: Int;
  constructor(data: Int) { this.data = data; }
  get value(): Int { return this.data; }
  set value(next: Int) { this.data = next; }
}
function assign(box: Box, rhs: Int): Int {
  return box.value = rhs;
}
"#,
    ));
    let function = lowered_function(&program, "assign");
    let CoreStmt::Return(Some(value)) = &function.body[0] else {
        panic!("expected return expression");
    };
    let tsp_ir::CoreExprKind::BlockExpr { stmts, tail } = &value.kind else {
        panic!("expected assignment block expression");
    };
    assert!(matches!(tail.kind, tsp_ir::CoreExprKind::Local(_)));
    assert_eq!(
        stmts
            .iter()
            .filter(|stmt| matches!(stmt, CoreStmt::Assign { .. }))
            .count(),
        1
    );
    assert!(
        !format_program(&program).contains("tail (local"),
        "printer output should remain readable"
    );
}

#[test]
fn logical_assignment_lowers_rhs_inside_short_circuit_branch() {
    let program = lower_program(&model(
        r#"
function rhs(): Boolean { return true; }
function assign(): Boolean {
  let slot: Boolean = true;
  return slot &&= rhs();
}
"#,
    ));
    let function = lowered_function(&program, "assign");
    let CoreStmt::Return(Some(value)) = &function.body[1] else {
        panic!("expected return expression");
    };
    let tsp_ir::CoreExprKind::BlockExpr { stmts, tail } = &value.kind else {
        panic!("expected logical assignment block expression");
    };
    assert!(matches!(tail.kind, tsp_ir::CoreExprKind::Local(_)));
    let Some(CoreStmt::If { then_branch, .. }) = stmts.last() else {
        panic!("expected short-circuit if");
    };
    assert!(
        then_branch.iter().any(|stmt| {
            matches!(
                stmt,
                CoreStmt::Assign {
                    value: tsp_ir::CoreExpr {
                        kind: tsp_ir::CoreExprKind::Call { .. },
                        ..
                    },
                    ..
                }
            )
        }),
        "rhs call must be inside the then branch"
    );
}

#[test]
fn module_array_destructuring_evaluates_initializer_once() {
    let program = lower_program(&model(
        r#"
function make(): [Int, Int] { return [1, 2]; }
const [a, b] = make();
"#,
    ));
    let module = program.module(program.entry).expect("entry module");
    assert!(
        module
            .init_stmts
            .iter()
            .any(|stmt| matches!(stmt, CoreStmt::Let { name, .. } if name == "$destructure")),
        "array destructuring should use ordered module initialization"
    );
    assert_eq!(
        module
            .init_stmts
            .iter()
            .filter(|stmt| {
                matches!(
                    stmt,
                    CoreStmt::Let {
                        init: Some(tsp_ir::CoreExpr {
                            kind: tsp_ir::CoreExprKind::Call { .. },
                            ..
                        }),
                        ..
                    }
                )
            })
            .count(),
        1,
        "make() must be lowered exactly once"
    );
}

#[test]
fn printer_includes_dispatch_alias_and_function_metadata() {
    let function = CoreFunction {
        id: FuncId(0),
        symbol: None,
        name: "method".into(),
        mangled_name: "method$0".into(),
        is_async: false,
        is_generator: false,
        effectful: false,
        is_macro: true,
        params: Vec::new(),
        captures: Vec::new(),
        lexical_receiver: Some(tsp_ir::CoreLexicalReceiver {
            class: ClassId(0),
            is_static: true,
        }),
        calls_super: true,
        capabilities: Vec::new(),
        body: Vec::new(),
        return_type: tsp_sema::ty::TypeId::VOID,
        span: span(),
    };
    let class = CoreClass {
        id: ClassId(0),
        symbol: tsp_sema::SymbolId(0),
        name: "Example".into(),
        base: None,
        builtin_base: None,
        interfaces: Vec::new(),
        fields: Vec::new(),
        constructors: Vec::new(),
        methods: vec![CoreMethod {
            func: FuncId(0),
            name: "method".into(),
            dispatch_name: "method:i:0:1".into(),
            is_static: false,
            is_abstract: false,
            dispatch: vec![DispatchType::Int, DispatchType::String],
        }],
        default_methods: Vec::new(),
        method_aliases: vec![CoreMethodAlias {
            slot: "Base.method".into(),
            owner: ClassId(0),
            implementation: "method:i:0:1".into(),
            func: FuncId(0),
            is_static: false,
        }],
        static_blocks: Vec::new(),
    };
    let program = CoreProgram {
        entry: tsp_sema::ModuleId(0),
        modules: vec![CoreModule {
            id: tsp_sema::ModuleId(0),
            path: "main.tsp".into(),
            is_stdlib: false,
            imports: Vec::new(),
            exports: Vec::new(),
            init_stmts: Vec::new(),
            functions: vec![FuncId(0)],
            classes: vec![ClassId(0)],
            enums: Vec::new(),
            globals: Vec::new(),
        }],
        functions: vec![function],
        classes: vec![class],
        enums: Vec::new(),
        globals: Vec::new(),
        diagnostics: DiagnosticBag::new(),
    };
    let output = format_program(&program);
    for expected in [
        "dispatch_name: method:i:0:1",
        "dispatch: [Int, String]",
        "method_alias Base.method -> class#0 method:i:0:1",
        "lexical_receiver=class#0 static",
        "calls_super",
        "macro",
    ] {
        assert!(
            output.contains(expected),
            "missing {expected} in:\n{output}"
        );
    }
}
