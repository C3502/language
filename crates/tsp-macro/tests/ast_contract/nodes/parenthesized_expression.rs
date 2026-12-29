//! Contract coverage for `ParenthesizedExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let inner = crate::identifier("x");
    let node = factory
        .create("ParenthesizedExpression", std::slice::from_ref(&inner))
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ParenthesizedExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), inner.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(x)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getSourcePosition", &[]),
        RuntimeValue::Undefined
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_inner,
        "setName",
        &[RuntimeValue::String("y".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(y)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("(x)".into())
    );

    let replacement = crate::int_literal(1);
    let fluent =
        crate::call_node(&node, "setExpression", std::slice::from_ref(&replacement)).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(1)".into())
    );
}

#[test]
fn nested_precedence_and_invalid_arguments() {
    let condition = crate::make_node(
        "ConditionalExpression",
        &[
            crate::identifier("a"),
            crate::identifier("b"),
            crate::identifier("c"),
        ],
    );
    let wrapped = crate::make_node("ParenthesizedExpression", std::slice::from_ref(&condition));
    assert_runtime_eq!(
        crate::call_node(&wrapped, "toString", &[]),
        RuntimeValue::String("(a ? b : c)".into())
    );

    crate::assert_invalid(
        crate::make_result("ParenthesizedExpression", &[]),
        "ParenthesizedExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ParenthesizedExpression",
            &[crate::identifier("x"), crate::identifier("y")],
        ),
        "ParenthesizedExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ParenthesizedExpression",
            &[crate::type_reference("Int", &[])],
        ),
        "ParenthesizedExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ParenthesizedExpression",
            &[RuntimeValue::String("not a node".into())],
        ),
        "ParenthesizedExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(
            &wrapped,
            "setExpression",
            &[crate::type_reference("Int", &[])],
        ),
        "ParenthesizedExpression.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&wrapped, "setExpression", &[]),
        "ParenthesizedExpression.setExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&wrapped, "getChild", &[]),
        "ParenthesizedExpression",
        "getChild",
    );
    assert!(matches!(
        crate::call_node(&wrapped, "toString", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
