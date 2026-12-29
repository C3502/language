//! Contract coverage for `AwaitExpression`.

use tsp_macro::macro_ast::{AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn await_expression_create_members_precedence_and_clone_detachment() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("task");
    let node = factory
        .create("AwaitExpression", std::slice::from_ref(&expression))
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::AwaitExpression
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getExpression", &[]),
        expression.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("await task".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &expression,
        "setName",
        &[RuntimeValue::String("later".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("await later".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("await task".into())
    );

    let call = crate::make_node("CallExpression", &[crate::identifier("load")]);
    assert_runtime_eq!(
        crate::call_node(&node, "setExpression", std::slice::from_ref(&call)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), call);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("await load()".into())
    );

    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("left"),
            RuntimeValue::Int(0),
            crate::identifier("right"),
        ],
    );
    let awaited_binary = crate::make_node("AwaitExpression", std::slice::from_ref(&binary));
    assert_runtime_eq!(
        crate::call_node(&awaited_binary, "toString", &[]),
        RuntimeValue::String("await (left == right)".into())
    );
}

#[test]
fn await_expression_invalid_arguments_and_unknown_members() {
    for result in [
        crate::make_result("AwaitExpression", &[]),
        crate::make_result(
            "AwaitExpression",
            &[crate::identifier("task"), crate::identifier("extra")],
        ),
        crate::make_result("AwaitExpression", &[crate::type_reference("Int", &[])]),
    ] {
        crate::assert_invalid(result, "AwaitExpression.create");
    }

    let node = crate::make_node("AwaitExpression", &[crate::identifier("task")]);
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[]),
        "AwaitExpression.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[crate::type_reference("Int", &[])]),
        "AwaitExpression.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getExpression", &[RuntimeValue::Undefined]),
        "AwaitExpression.getExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getOperand", &[]),
        "AwaitExpression",
        "getOperand",
    );
}
