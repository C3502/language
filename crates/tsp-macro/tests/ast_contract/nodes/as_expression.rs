//! Contract coverage for `AsExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("value");
    let type_node = crate::type_reference("Int", &[]);
    let node = factory
        .create("AsExpression", &[expression.clone(), type_node.clone()])
        .unwrap();
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::AsExpression);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), type_node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("value as Int".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("other".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("other as Int".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value as Int".into())
    );

    let fluent = crate::call_node(&node, "setExpression", &[crate::identifier("item")]).unwrap();
    assert_eq!(fluent, node);
    let fluent =
        crate::call_node(&node, "setType", &[crate::type_reference("String", &[])]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("item as String".into())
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
    let node = crate::make_node("AsExpression", &[binary, crate::type_reference("Int", &[])]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(a == b) as Int".into())
    );

    let chained = crate::make_node(
        "AsExpression",
        &[node.clone(), crate::type_reference("String", &[])],
    );
    assert_runtime_eq!(
        crate::call_node(&chained, "toString", &[]),
        RuntimeValue::String("(a == b) as Int as String".into())
    );

    crate::assert_invalid(
        crate::make_result(
            "AsExpression",
            &[crate::identifier("value"), crate::identifier("Int")],
        ),
        "AsExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "AsExpression",
            &[
                crate::type_reference("Int", &[]),
                crate::type_reference("Int", &[]),
            ],
        ),
        "AsExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("AsExpression", &[crate::identifier("value")]),
        "AsExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setType", &[crate::identifier("String")]),
        "AsExpression.setType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[RuntimeValue::Int(1)]),
        "AsExpression.setExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getTypeNode", &[]),
        "AsExpression",
        "getTypeNode",
    );
    assert!(matches!(
        crate::call_node(&node, "getExpression", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
