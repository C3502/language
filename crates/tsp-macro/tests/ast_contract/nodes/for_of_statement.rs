//! Contract coverage for `ForOfStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_for_of_statements() {
    let binding = crate::identifier_pattern("item", true);
    let expression = crate::identifier("items");
    let body = crate::make_node("BlockStatement", &[]);
    let node = crate::make_node(
        "ForOfStatement",
        &[binding.clone(), expression.clone(), body.clone()],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::ForOfStatement);
    assert_runtime_eq!(crate::call_node(&node, "getBinding", &[]), binding);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::get_property(&node, "isAwait"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (let item of items) {}".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_binding = crate::call_node(&node, "getBinding", &[]).unwrap();
    let original_name = crate::call_node(&original_binding, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_name,
        "setName",
        &[RuntimeValue::String("element".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("for (let item of items) {}".into())
    );

    let label = crate::identifier("outer");
    crate::call_node(&node, "setLabel", std::slice::from_ref(&label)).unwrap();
    crate::set_property(&node, "isAwait", RuntimeValue::Bool(true)).unwrap();
    crate::call_node(
        &node,
        "setBody",
        &[crate::make_node("BreakStatement", &[label])],
    )
    .unwrap();
    crate::call_node(&node, "setExpression", &[crate::identifier("stream")]).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isAwait"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("outer: for await (let element of stream) break outer;".into())
    );
}

#[test]
fn for_of_validates_await_binding_expression_body_and_arity() {
    let node = crate::make_node(
        "ForOfStatement",
        &[
            crate::identifier_pattern("item", false),
            crate::identifier("items"),
            crate::make_node("BlockStatement", &[]),
            RuntimeValue::Bool(false),
        ],
    );
    for result in [
        crate::make_result(
            "ForOfStatement",
            &[
                crate::identifier_pattern("item", false),
                crate::identifier("items"),
            ],
        ),
        crate::make_result(
            "ForOfStatement",
            &[
                crate::wildcard_pattern(),
                crate::identifier("items"),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForOfStatement",
            &[
                crate::identifier_pattern("item", false),
                crate::make_node("ReturnStatement", &[]),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForOfStatement",
            &[
                crate::identifier_pattern("item", false),
                crate::identifier("items"),
                crate::make_node("BlockStatement", &[]),
                RuntimeValue::Int(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ForOfStatement.create");
    }
    assert!(matches!(
        crate::set_property(&node, "isAwait", RuntimeValue::String("yes".into())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setBinding",
            &[crate::literal_pattern(crate::int_literal(1))],
        ),
        "ForOfStatement.setBinding",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getAwait", &[]),
        "ForOfStatement",
        "getAwait",
    );
}
