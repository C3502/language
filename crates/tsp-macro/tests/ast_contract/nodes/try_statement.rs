//! Contract coverage for `TryStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_try_statements() {
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(1)],
        )])],
    );
    let pattern = crate::identifier_pattern("error", false);
    let guard = crate::identifier("retry");
    let catch_body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(2)],
        )])],
    );
    let catch = crate::make_node("CatchClause", &[catch_body, pattern, guard]);
    let finally_block = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ExpressionStatement",
            &[crate::identifier("cleanup")],
        )])],
    );
    let node = crate::make_node(
        "TryStatement",
        &[
            body.clone(),
            RuntimeValue::array(vec![catch.clone()]),
            finally_block.clone(),
        ],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::TryStatement);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::get_property(&node, "catches"),
        RuntimeValue::array(vec![catch])
    );
    assert_runtime_eq!(crate::call_node(&node, "getFinally", &[]), finally_block);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "try { return 1; } catch (error) if (retry) { return 2; } finally { cleanup; }".into()
        )
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let catches = crate::get_property(&node, "catches").unwrap();
    let original_catch = catches.as_sequence().unwrap().borrow()[0].clone();
    let original_guard = crate::call_node(&original_catch, "getGuard", &[]).unwrap();
    crate::call_node(
        &original_guard,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String(
            "try { return 1; } catch (error) if (retry) { return 2; } finally { cleanup; }".into()
        )
    );
    assert!(crate::call_node(&node, "toString", &[])
        .unwrap()
        .stringify()
        .contains("if (changed)"));

    let replacement = crate::make_node("BlockStatement", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&replacement),),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "setFinally", &[]), node.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "getFinally", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), replacement);
}

#[test]
fn try_validates_blocks_catches_finally_and_readonly_collections() {
    let body = crate::make_node("BlockStatement", &[]);
    let node = crate::make_node("TryStatement", &[body]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("try {}".into())
    );
    for result in [
        crate::make_result("TryStatement", &[]),
        crate::make_result("TryStatement", &[crate::identifier("not-a-block")]),
        crate::make_result(
            "TryStatement",
            &[
                crate::make_node("BlockStatement", &[]),
                RuntimeValue::array(vec![crate::make_node("BlockStatement", &[])]),
            ],
        ),
        crate::make_result(
            "TryStatement",
            &[
                crate::make_node("BlockStatement", &[]),
                RuntimeValue::Undefined,
                crate::identifier("not-a-block"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "TryStatement.create");
    }
    assert!(matches!(
        crate::set_property(&node, "catches", RuntimeValue::array(Vec::new())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("x")]),
        "TryStatement.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setFinally", &[crate::identifier("x")]),
        "TryStatement.setFinally",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getCatches", &[]),
        "TryStatement",
        "getCatches",
    );
}
