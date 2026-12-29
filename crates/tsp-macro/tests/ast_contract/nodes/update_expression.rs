//! Contract coverage for `UpdateExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let operand = crate::identifier("x");
    let node = factory
        .create("UpdateExpression", &[RuntimeValue::Int(0), operand.clone()])
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::UpdateExpression
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getOperator", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isPrefix"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getExpression", &[]),
        operand.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("x++".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("y".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("y++".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("x++".into())
    );

    crate::set_property(&node, "isPrefix", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isPrefix"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("++y".into())
    );

    let fluent = crate::call_node(&node, "setOperator", &[RuntimeValue::Int(1)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("--y".into())
    );
    let fluent = crate::call_node(&node, "setExpression", &[crate::int_literal(3)]).unwrap();
    assert_eq!(fluent, node);
    crate::set_property(&node, "isPrefix", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("3--".into())
    );
}

#[test]
fn prefix_postfix_precedence_and_invalid_arguments() {
    let prefix = crate::make_node(
        "UpdateExpression",
        &[
            RuntimeValue::Int(0),
            crate::identifier("x"),
            RuntimeValue::Bool(true),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&prefix, "toString", &[]),
        RuntimeValue::String("++x".into())
    );

    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let wrapped = crate::make_node("UpdateExpression", &[RuntimeValue::Int(0), binary]);
    assert_runtime_eq!(
        crate::call_node(&wrapped, "toString", &[]),
        RuntimeValue::String("(a == b)++".into())
    );

    let member = crate::make_node(
        "MemberExpression",
        &[crate::identifier("obj"), crate::identifier("field")],
    );
    let member_update = crate::make_node(
        "UpdateExpression",
        &[RuntimeValue::Int(1), member, RuntimeValue::Bool(true)],
    );
    assert_runtime_eq!(
        crate::call_node(&member_update, "toString", &[]),
        RuntimeValue::String("--obj.field".into())
    );

    for operator in [2, 3, -1] {
        crate::assert_invalid(
            crate::make_result(
                "UpdateExpression",
                &[RuntimeValue::Int(operator), crate::identifier("x")],
            ),
            "UpdateExpression.create",
        );
    }
    crate::assert_invalid(
        crate::make_result(
            "UpdateExpression",
            &[
                RuntimeValue::Int(0),
                crate::identifier("x"),
                RuntimeValue::Int(1),
            ],
        ),
        "UpdateExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "UpdateExpression",
            &[RuntimeValue::Int(0), crate::type_reference("Int", &[])],
        ),
        "UpdateExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("UpdateExpression", &[crate::identifier("x")]),
        "UpdateExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&prefix, "setOperator", &[RuntimeValue::Int(2)]),
        "UpdateExpression.setOperator",
    );
    crate::assert_invalid(
        crate::call_node(&prefix, "setExpression", &[RuntimeValue::Bool(true)]),
        "UpdateExpression.setExpression",
    );
    assert!(matches!(
        crate::set_property(&prefix, "isPrefix", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&prefix, "getIsPrefix", &[]),
        "UpdateExpression",
        "getIsPrefix",
    );
}
