//! Contract coverage for `ForStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_classic_for_statements() {
    let initializer = crate::make_node(
        "VariableStatement",
        &[
            RuntimeValue::Int(0),
            crate::identifier_pattern("i", false),
            RuntimeValue::Undefined,
            crate::int_literal(0),
        ],
    );
    let condition = crate::identifier("ok");
    let update = crate::make_node(
        "UpdateExpression",
        &[RuntimeValue::Int(0), crate::identifier("i")],
    );
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "BreakStatement",
            &[],
        )])],
    );
    let node = crate::make_node(
        "ForStatement",
        &[
            initializer.clone(),
            condition.clone(),
            update.clone(),
            body.clone(),
        ],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::ForStatement);
    assert_runtime_eq!(crate::call_node(&node, "getInitializer", &[]), initializer);
    assert_runtime_eq!(crate::call_node(&node, "getCondition", &[]), condition);
    assert_runtime_eq!(crate::call_node(&node, "getUpdate", &[]), update);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (let i = 0; ok; i++) { break; }".into())
    );

    let empty = crate::make_node(
        "ForStatement",
        &[
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            crate::make_node("BlockStatement", &[]),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("for (; ; ) {}".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_initializer = crate::call_node(&node, "getInitializer", &[]).unwrap();
    let original_pattern = crate::call_node(&original_initializer, "getPattern", &[]).unwrap();
    let original_name = crate::call_node(&original_pattern, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_name,
        "setName",
        &[RuntimeValue::String("j".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("for (let i = 0; ok; i++) { break; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (let j = 0; ok; i++) { break; }".into())
    );

    let label = crate::identifier("outer");
    crate::call_node(&node, "setLabel", &[label]).unwrap();
    crate::call_node(&node, "setInitializer", &[crate::identifier("start")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("outer: for (start; ok; i++) { break; }".into())
    );
    crate::call_node(&node, "setCondition", &[]).unwrap();
    crate::call_node(&node, "setUpdate", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("outer: for (start; ; ) { break; }".into())
    );
}

#[test]
fn for_accepts_bridged_unions_and_rejects_incompatible_nodes() {
    let bridged_initializer =
        crate::bridged_node(AstNodeKind::ExpressionStatement, "Prepare();", 0, 10);
    let node = crate::make_node(
        "ForStatement",
        &[
            bridged_initializer,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            crate::make_node("BlockStatement", &[]),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (Prepare(); ; ) {}".into())
    );
    for result in [
        crate::make_result(
            "ForStatement",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "ForStatement",
            &[
                crate::type_reference("Int", &[]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForStatement",
            &[
                RuntimeValue::Undefined,
                crate::make_node("ReturnStatement", &[]),
                RuntimeValue::Undefined,
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForStatement",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-statement"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ForStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setInitializer",
            &[crate::type_reference("Int", &[])],
        ),
        "ForStatement.setInitializer",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setCondition",
            &[crate::identifier_pattern("x", false)],
        ),
        "ForStatement.setCondition",
    );
    assert!(matches!(
        crate::get_property(&node, "initializer"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
