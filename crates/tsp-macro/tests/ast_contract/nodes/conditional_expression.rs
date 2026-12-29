//! Contract coverage for `ConditionalExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let condition = crate::identifier("a");
    let then_expression = crate::identifier("b");
    let else_expression = crate::identifier("c");
    let node = factory
        .create(
            "ConditionalExpression",
            &[
                condition.clone(),
                then_expression.clone(),
                else_expression.clone(),
            ],
        )
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ConditionalExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getCondition", &[]), condition);
    assert_runtime_eq!(crate::call_node(&node, "getThen", &[]), then_expression);
    assert_runtime_eq!(crate::call_node(&node, "getElse", &[]), else_expression);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("a ? b : c".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getCondition", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("x".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("x ? b : c".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("a ? b : c".into())
    );

    let fluent = crate::call_node(&node, "setCondition", &[crate::int_literal(1)]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setThen", &[crate::int_literal(2)]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setElse", &[crate::int_literal(3)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("1 ? 2 : 3".into())
    );
}

#[test]
fn nesting_associativity_and_invalid_arguments() {
    let inner = crate::make_node(
        "ConditionalExpression",
        &[
            crate::identifier("a"),
            crate::identifier("b"),
            crate::identifier("c"),
        ],
    );
    let condition_nested = crate::make_node(
        "ConditionalExpression",
        &[
            inner.clone(),
            crate::identifier("d"),
            crate::identifier("e"),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&condition_nested, "toString", &[]),
        RuntimeValue::String("(a ? b : c) ? d : e".into())
    );

    let else_nested = crate::make_node(
        "ConditionalExpression",
        &[
            crate::identifier("a"),
            crate::identifier("b"),
            crate::make_node(
                "ConditionalExpression",
                &[
                    crate::identifier("c"),
                    crate::identifier("d"),
                    crate::identifier("e"),
                ],
            ),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&else_nested, "toString", &[]),
        RuntimeValue::String("a ? b : c ? d : e".into())
    );

    let assignment = crate::make_node(
        "AssignmentExpression",
        &[
            crate::identifier("x"),
            RuntimeValue::Int(0),
            crate::int_literal(1),
        ],
    );
    let then_assignment = crate::make_node(
        "ConditionalExpression",
        &[crate::identifier("a"), assignment, crate::identifier("c")],
    );
    assert_runtime_eq!(
        crate::call_node(&then_assignment, "toString", &[]),
        RuntimeValue::String("a ? x = 1 : c".into())
    );

    crate::assert_invalid(
        crate::make_result("ConditionalExpression", &[]),
        "ConditionalExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ConditionalExpression",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "ConditionalExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ConditionalExpression",
            &[
                crate::identifier("a"),
                crate::type_reference("Int", &[]),
                crate::identifier("c"),
            ],
        ),
        "ConditionalExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&else_nested, "setThen", &[RuntimeValue::Bool(true)]),
        "ConditionalExpression.setThen",
    );
    crate::assert_invalid(
        crate::call_node(&else_nested, "setElse", &[]),
        "ConditionalExpression.setElse",
    );
    crate::assert_undeclared(
        crate::call_node(&else_nested, "getElseExpression", &[]),
        "ConditionalExpression",
        "getElseExpression",
    );
    assert!(matches!(
        crate::call_node(&else_nested, "getCondition", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
