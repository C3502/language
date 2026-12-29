//! Contract coverage for `DoWhileStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_do_while_statements() {
    let condition = crate::identifier("more");
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ExpressionStatement",
            &[crate::identifier("tick")],
        )])],
    );
    let node = crate::make_node("DoWhileStatement", &[condition.clone(), body.clone()]);
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::DoWhileStatement
    );
    assert_runtime_eq!(crate::call_node(&node, "getCondition", &[]), condition);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("do { tick; } while (more);".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_body = crate::call_node(&node, "getBody", &[]).unwrap();
    let original_statements = crate::get_property(&original_body, "statements").unwrap();
    let original_statement = original_statements.as_sequence().unwrap().borrow()[0].clone();
    let original_expression = crate::call_node(&original_statement, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("do { tick; } while (more);".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("do { changed; } while (more);".into())
    );

    let label = crate::identifier("poll");
    crate::call_node(&node, "setLabel", std::slice::from_ref(&label)).unwrap();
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
    crate::call_node(&node, "setCondition", &[crate::identifier("done")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("poll: do { continue poll; } while (done);".into())
    );
}

#[test]
fn do_while_rejects_invalid_values_and_reads_only_declared_members() {
    let node = crate::make_node(
        "DoWhileStatement",
        &[
            crate::identifier("ok"),
            crate::make_node("BlockStatement", &[]),
        ],
    );
    for result in [
        crate::make_result("DoWhileStatement", &[crate::identifier("ok")]),
        crate::make_result(
            "DoWhileStatement",
            &[crate::identifier("ok"), crate::identifier("not-statement")],
        ),
        crate::make_result(
            "DoWhileStatement",
            &[
                crate::type_reference("Int", &[]),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "DoWhileStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setLabel", &[crate::wildcard_pattern()]),
        "DoWhileStatement.setLabel",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setCondition",
            &[crate::make_node("ReturnStatement", &[])],
        ),
        "DoWhileStatement.setCondition",
    );
    assert!(matches!(
        crate::get_property(&node, "condition"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
