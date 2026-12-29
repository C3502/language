//! Contract coverage for `WhileStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_while_statements() {
    let condition = crate::identifier("running");
    let body = crate::make_node("BlockStatement", &[]);
    let node = crate::make_node("WhileStatement", &[condition.clone(), body.clone()]);
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::WhileStatement);
    assert_runtime_eq!(crate::call_node(&node, "getCondition", &[]), condition);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("while (running) {}".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_condition = crate::call_node(&node, "getCondition", &[]).unwrap();
    crate::call_node(
        &original_condition,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("while (running) {}".into())
    );

    let label = crate::identifier("outer");
    assert_runtime_eq!(
        crate::call_node(&node, "setLabel", std::slice::from_ref(&label)),
        node.clone()
    );
    crate::call_node(
        &node,
        "setBody",
        &[crate::make_node(
            "BlockStatement",
            &[RuntimeValue::array(vec![crate::make_node(
                "ContinueStatement",
                &[label],
            )])],
        )],
    )
    .unwrap();
    crate::call_node(&node, "setCondition", &[crate::identifier("next")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("outer: while (next) { continue outer; }".into())
    );
}

#[test]
fn while_rejects_invalid_label_body_condition_and_arity() {
    let node = crate::make_node(
        "WhileStatement",
        &[
            crate::identifier("ok"),
            crate::make_node("BlockStatement", &[]),
        ],
    );
    for result in [
        crate::make_result("WhileStatement", &[crate::identifier("ok")]),
        crate::make_result(
            "WhileStatement",
            &[
                crate::make_node("BlockStatement", &[]),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "WhileStatement",
            &[crate::identifier("ok"), crate::identifier("not-statement")],
        ),
    ] {
        crate::assert_invalid(result, "WhileStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setLabel", &[crate::identifier_pattern("x", false)]),
        "WhileStatement.setLabel",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("x")]),
        "WhileStatement.setBody",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setCondition",
            &[crate::make_node("ReturnStatement", &[])],
        ),
        "WhileStatement.setCondition",
    );
    assert!(matches!(
        crate::get_property(&node, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
