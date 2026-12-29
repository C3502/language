//! Contract coverage for `UnaryExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let operand = crate::identifier("x");
    let node = factory
        .create("UnaryExpression", &[RuntimeValue::Int(1), operand.clone()])
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::UnaryExpression
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getOperator", &[]),
        RuntimeValue::Int(1)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getExpression", &[]),
        operand.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("-x".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("y".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("-y".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("-x".into())
    );

    let fluent = crate::call_node(&node, "setOperator", &[RuntimeValue::Int(2)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("!y".into())
    );
    let fluent = crate::call_node(&node, "setExpression", &[crate::int_literal(7)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("!7".into())
    );
}

#[test]
fn operators_precedence_and_invalid_arguments() {
    for (operator, symbol) in [(0, "+"), (1, "-"), (2, "!"), (3, "~")] {
        let node = crate::make_node(
            "UnaryExpression",
            &[RuntimeValue::Int(operator), crate::identifier("x")],
        );
        assert_runtime_eq!(
            crate::call_node(&node, "toString", &[]),
            RuntimeValue::String(format!("{symbol}x"))
        );
    }

    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let negated = crate::make_node("UnaryExpression", &[RuntimeValue::Int(2), binary]);
    assert_runtime_eq!(
        crate::call_node(&negated, "toString", &[]),
        RuntimeValue::String("!(a == b)".into())
    );

    let double_negation = crate::make_node(
        "UnaryExpression",
        &[
            RuntimeValue::Int(1),
            crate::make_node(
                "UnaryExpression",
                &[RuntimeValue::Int(1), crate::identifier("x")],
            ),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&double_negation, "toString", &[]),
        RuntimeValue::String("- -x".into())
    );

    for operator in [4, 5, -1] {
        crate::assert_invalid(
            crate::make_result(
                "UnaryExpression",
                &[RuntimeValue::Int(operator), crate::identifier("x")],
            ),
            "UnaryExpression.create",
        );
    }
    crate::assert_invalid(
        crate::make_result(
            "UnaryExpression",
            &[RuntimeValue::String("!".into()), crate::identifier("x")],
        ),
        "UnaryExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "UnaryExpression",
            &[RuntimeValue::Int(2), crate::type_reference("Int", &[])],
        ),
        "UnaryExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("UnaryExpression", &[RuntimeValue::Int(2)]),
        "UnaryExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&negated, "setOperator", &[RuntimeValue::Int(9)]),
        "UnaryExpression.setOperator",
    );
    crate::assert_invalid(
        crate::call_node(&negated, "setExpression", &[RuntimeValue::Int(1)]),
        "UnaryExpression.setExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&negated, "getOperand", &[]),
        "UnaryExpression",
        "getOperand",
    );
    assert!(matches!(
        crate::call_node(&negated, "getOperator", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
