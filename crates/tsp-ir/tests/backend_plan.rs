use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tsp_diagnostics::{DiagnosticBag, SourceId, Span};
use tsp_ir::{
    expr_contains_await, ClassId, CoreCapture, CoreClass, CoreConst, CoreExpr, CoreExprKind,
    CoreField, CoreFunction, CoreGlobal, CoreImport, CoreModule, CoreProgram, CoreStmt, FuncId,
    GlobalId, LocalId, ModuleInitItem, StaticInitItem,
};
use tsp_sema::ty::TypeId;
use tsp_sema::{ModuleId, SemanticModel, SymbolId};

fn span(start: u32) -> Span {
    Span::new(SourceId(0), start, start.saturating_add(1))
}

fn expr(kind: CoreExprKind, start: u32) -> CoreExpr {
    CoreExpr {
        kind,
        ty: TypeId::ERROR,
        span: span(start),
    }
}

fn empty_module(id: u32) -> CoreModule {
    CoreModule {
        id: ModuleId(id),
        path: format!("module{id}.tsp"),
        is_stdlib: false,
        imports: Vec::new(),
        exports: Vec::new(),
        init_stmts: Vec::new(),
        functions: Vec::new(),
        classes: Vec::new(),
        enums: Vec::new(),
        globals: Vec::new(),
    }
}

fn program(
    modules: Vec<CoreModule>,
    functions: Vec<CoreFunction>,
    classes: Vec<CoreClass>,
    globals: Vec<CoreGlobal>,
) -> CoreProgram {
    CoreProgram {
        entry: ModuleId(0),
        modules,
        functions,
        classes,
        enums: Vec::new(),
        globals,
        diagnostics: DiagnosticBag::new(),
    }
}

fn function(id: u32, body: Vec<CoreStmt>) -> CoreFunction {
    CoreFunction {
        id: FuncId(id),
        symbol: None,
        name: format!("function{id}"),
        mangled_name: format!("function{id}"),
        is_async: false,
        is_generator: false,
        is_macro: false,
        params: Vec::new(),
        captures: Vec::new(),
        lexical_receiver: None,
        calls_super: false,
        body,
        return_type: TypeId::ERROR,
        span: span(0),
    }
}

fn static_class(fields: Vec<CoreField>, static_blocks: Vec<Vec<CoreStmt>>) -> CoreClass {
    CoreClass {
        id: ClassId(0),
        symbol: SymbolId(0),
        name: "PlanClass".to_string(),
        base: None,
        interfaces: Vec::new(),
        fields,
        constructors: Vec::new(),
        methods: Vec::new(),
        default_methods: Vec::new(),
        method_aliases: Vec::new(),
        static_blocks,
    }
}

fn static_field(name: &str, start: u32) -> CoreField {
    CoreField {
        name: name.to_string(),
        ty: TypeId::ERROR,
        is_static: true,
        is_readonly: false,
        default: Some(expr(
            CoreExprKind::Const(CoreConst::Int(start as i64)),
            start,
        )),
    }
}

#[test]
fn module_order_is_dependency_first_cycle_safe_and_stdlib_bounded() {
    let mut entry = empty_module(0);
    entry.imports = vec![
        CoreImport {
            source: "./one".to_string(),
            module: Some(ModuleId(1)),
            names: Vec::new(),
            is_type_only: false,
        },
        CoreImport {
            source: "./stdlib".to_string(),
            module: Some(ModuleId(3)),
            names: Vec::new(),
            is_type_only: false,
        },
    ];

    let mut one = empty_module(1);
    one.imports.push(CoreImport {
        source: "./two".to_string(),
        module: Some(ModuleId(2)),
        names: Vec::new(),
        is_type_only: false,
    });

    let mut two = empty_module(2);
    two.imports.push(CoreImport {
        source: "./one".to_string(),
        module: Some(ModuleId(1)),
        names: Vec::new(),
        is_type_only: false,
    });

    let mut stdlib = empty_module(3);
    stdlib.is_stdlib = true;
    stdlib.imports.push(CoreImport {
        source: "./ignored".to_string(),
        module: Some(ModuleId(4)),
        names: Vec::new(),
        is_type_only: false,
    });
    let ignored = empty_module(4);

    let plan = program(
        vec![entry, one, two, stdlib, ignored],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .backend_plan();

    // The entry traversal is started first, while the DFS still emits every
    // dependency before the importer. The cycle is cut by the early visited
    // mark, and the standard-library node does not traverse its import.
    assert_eq!(plan.module_order, vec![2, 1, 3, 0, 4]);
}

#[test]
fn class_and_static_initializer_order_preserve_source_ties_and_empty_blocks() {
    let base = CoreClass {
        id: ClassId(1),
        symbol: SymbolId(1),
        name: "Base".to_string(),
        base: None,
        interfaces: Vec::new(),
        fields: Vec::new(),
        constructors: Vec::new(),
        methods: Vec::new(),
        default_methods: Vec::new(),
        method_aliases: Vec::new(),
        static_blocks: Vec::new(),
    };
    let derived = CoreClass {
        id: ClassId(0),
        symbol: SymbolId(0),
        name: "Derived".to_string(),
        base: Some(ClassId(1)),
        interfaces: Vec::new(),
        fields: Vec::new(),
        constructors: Vec::new(),
        methods: Vec::new(),
        default_methods: Vec::new(),
        method_aliases: Vec::new(),
        static_blocks: Vec::new(),
    };

    let mut class = static_class(
        vec![
            static_field("late", 20),
            CoreField {
                name: "instance".to_string(),
                ty: TypeId::ERROR,
                is_static: false,
                is_readonly: false,
                default: None,
            },
            static_field("early", 10),
            static_field("tie", 15),
        ],
        vec![
            vec![CoreStmt::Expr(expr(
                CoreExprKind::Const(CoreConst::Undefined),
                15,
            ))],
            Vec::new(),
            vec![CoreStmt::Break(None)],
        ],
    );
    class.id = ClassId(2);
    class.symbol = SymbolId(2);

    let mut module = empty_module(0);
    module.classes = vec![ClassId(2)];
    let plan = program(
        vec![module],
        Vec::new(),
        vec![derived, base, class],
        Vec::new(),
    )
    .backend_plan();

    // The class vector deliberately puts the derived class before its base;
    // the plan still emits the base first. The third class is independent and
    // follows the stable source/vector order.
    assert_eq!(plan.class_order, vec![ClassId(1), ClassId(0), ClassId(2)]);

    let class_plan = plan.class(ClassId(2)).expect("class plan");
    assert!(class_plan.has_static_blocks);
    let starts: Vec<_> = class_plan
        .static_initializers
        .iter()
        .map(StaticInitItem::start)
        .collect();
    assert_eq!(starts, vec![10, 15, 15, 20]);

    // Static fields are enumerated independently of recovered source order;
    // the field at 15 is inserted before the block at the same offset.
    let fields: Vec<_> = class_plan
        .static_initializers
        .iter()
        .filter_map(|item| match item {
            StaticInitItem::Field { index, name, .. } => Some((*index, name.as_str())),
            StaticInitItem::Block { .. } => None,
        })
        .collect();
    assert_eq!(fields, vec![(1, "early"), (2, "tie"), (0, "late")]);
    assert!(matches!(
        class_plan.static_initializers[2],
        StaticInitItem::Block { .. }
    ));
}

#[test]
fn module_initializers_interleave_globals_classes_and_spanless_statements() {
    let class = static_class(vec![static_field("value", 20)], Vec::new());
    let global = CoreGlobal {
        id: GlobalId(0),
        symbol: SymbolId(0),
        module: ModuleId(0),
        name: "global".to_string(),
        mutable: false,
        ty: TypeId::ERROR,
        init: Some(expr(CoreExprKind::Const(CoreConst::Int(30)), 30)),
    };
    let mut module = empty_module(0);
    module.classes = vec![ClassId(0)];
    module.globals = vec![GlobalId(0)];
    module.init_stmts = vec![
        CoreStmt::Expr(expr(CoreExprKind::Const(CoreConst::Int(10)), 10)),
        CoreStmt::Break(None),
    ];

    let plan = program(vec![module], Vec::new(), vec![class], vec![global]).backend_plan();
    let items = &plan.module(0).expect("module plan").init_items;
    assert_eq!(items.len(), 4);
    assert!(matches!(items[0], ModuleInitItem::Stmt { start: 10, .. }));
    assert!(matches!(
        items[1],
        ModuleInitItem::Class {
            start: 20,
            ordinal: 0,
            ..
        }
    ));
    assert!(matches!(items[2], ModuleInitItem::Global { start: 30, .. }));
    assert!(matches!(
        items[3],
        ModuleInitItem::Stmt {
            start: u32::MAX,
            ..
        }
    ));
}

#[test]
fn function_facts_cover_locals_mutable_captures_assignments_features_and_fields() {
    let inner_body = vec![
        CoreStmt::Assign {
            target: tsp_ir::CoreTarget::Local(LocalId(5)),
            value: expr(CoreExprKind::Const(CoreConst::Int(1)), 2),
        },
        CoreStmt::Expr(expr(
            CoreExprKind::Await(Box::new(expr(CoreExprKind::Const(CoreConst::Undefined), 3))),
            3,
        )),
        CoreStmt::Expr(expr(
            CoreExprKind::Yield {
                value: Some(Box::new(expr(CoreExprKind::Const(CoreConst::Int(2)), 4))),
                delegate: false,
            },
            4,
        )),
        CoreStmt::Expr(expr(CoreExprKind::This, 5)),
        CoreStmt::Expr(expr(CoreExprKind::Super, 6)),
    ];
    let mut inner = function(1, inner_body);
    inner.captures.push(CoreCapture {
        local: LocalId(5),
        name: "captured".to_string(),
        ty: TypeId::ERROR,
        mutable: true,
    });

    let closure = expr(
        CoreExprKind::MakeClosure {
            func: FuncId(1),
            captures: vec![LocalId(0)],
        },
        1,
    );
    let outer = function(0, vec![CoreStmt::Expr(closure)]);
    let field_closure = expr(
        CoreExprKind::MakeClosure {
            func: FuncId(2),
            captures: Vec::new(),
        },
        7,
    );
    let class = static_class(
        vec![CoreField {
            name: "instance".to_string(),
            ty: TypeId::ERROR,
            is_static: false,
            is_readonly: false,
            default: Some(field_closure),
        }],
        Vec::new(),
    );

    let mut module = empty_module(0);
    module.functions = vec![FuncId(0), FuncId(1), FuncId(2)];
    let plan = program(
        vec![module],
        vec![outer, inner, function(2, Vec::new())],
        vec![class],
        Vec::new(),
    )
    .backend_plan();

    let outer_facts = plan.function(FuncId(0)).expect("outer facts");
    assert_eq!(outer_facts.locals, 1);
    assert!(outer_facts.boxed_locals.contains(&LocalId(0)));
    assert!(outer_facts.assigned_locals.contains(&LocalId(0)));
    assert!(outer_facts.closure_functions.contains(&FuncId(1)));
    assert!(!outer_facts.contains_await);
    assert!(!outer_facts.contains_yield);
    assert!(!outer_facts.contains_this);
    assert!(!outer_facts.contains_super);

    let inner_facts = plan.function(FuncId(1)).expect("inner facts");
    assert_eq!(inner_facts.locals, 6);
    assert!(inner_facts.boxed_locals.contains(&LocalId(5)));
    assert!(inner_facts.assigned_locals.contains(&LocalId(5)));
    assert!(inner_facts.contains_await);
    assert!(inner_facts.contains_yield);
    assert!(inner_facts.contains_this);
    assert!(inner_facts.contains_super);

    // The closure in an instance-field default is not reachable from a
    // function body, but it is still emitted inline by the class initializer.
    assert!(plan.closure_functions.contains(&FuncId(1)));
    assert!(plan.closure_functions.contains(&FuncId(2)));
    assert!(!expr_contains_await(&expr(
        CoreExprKind::MakeClosure {
            func: FuncId(1),
            captures: Vec::new(),
        },
        8,
    )));
}

#[test]
fn compile_session_caches_preparation_and_honors_interrupts() {
    let model = SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let mut session = tsp_ir::CompileSession::new(&model);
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
    let mut interrupted = tsp_ir::CompileSession::with_interrupt(&model, Some(&interrupt));
    assert!(matches!(
        interrupted.prepare_for_codegen(),
        Err(tsp_ir::CompileError::Interrupted)
    ));
    assert!(interrupt.load(Ordering::SeqCst));
}
