//! Contract coverage for `InstanceOfExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("value");
    let type_node = crate::type_reference("Int", &[]);
    let node = factory
        .create(
            "InstanceOfExpression",
            &[expression.clone(), type_node.clone()],
        )
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InstanceOfExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), type_node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("value instanceof Int".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("other".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("other instanceof Int".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value instanceof Int".into())
    );

    let fluent = crate::call_node(&node, "setExpression", &[crate::identifier("item")]).unwrap();
    assert_eq!(fluent, node);
    let fluent =
        crate::call_node(&node, "setType", &[crate::type_reference("String", &[])]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("item instanceof String".into())
    );
}

#[test]
fn precedence_and_invalid_arguments() {
    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let node = crate::make_node(
        "InstanceOfExpression",
        &[binary, crate::type_reference("Int", &[])],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(a == b) instanceof Int".into())
    );

    let chained = crate::make_node(
        "InstanceOfExpression",
        &[node.clone(), crate::type_reference("String", &[])],
    );
    assert_runtime_eq!(
        crate::call_node(&chained, "toString", &[]),
        RuntimeValue::String("(a == b) instanceof Int instanceof String".into())
    );

    crate::assert_invalid(
        crate::make_result(
            "InstanceOfExpression",
            &[crate::identifier("value"), crate::identifier("Int")],
        ),
        "InstanceOfExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "InstanceOfExpression",
            &[
                crate::type_reference("Int", &[]),
                crate::type_reference("Int", &[]),
            ],
        ),
        "InstanceOfExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("InstanceOfExpression", &[crate::identifier("value")]),
        "InstanceOfExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setType", &[crate::identifier("String")]),
        "InstanceOfExpression.setType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[RuntimeValue::Int(1)]),
        "InstanceOfExpression.setExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getTypeNode", &[]),
        "InstanceOfExpression",
        "getTypeNode",
    );
    assert!(matches!(
        crate::call_node(&node, "getType", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
