//! Contract coverage for `AssignmentExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let target = crate::identifier("x");
    let value = crate::int_literal(1);
    let node = factory
        .create(
            "AssignmentExpression",
            &[target.clone(), RuntimeValue::Int(0), value.clone()],
        )
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::AssignmentExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getTarget", &[]), target);
    assert_runtime_eq!(crate::call_node(&node, "getValue", &[]), value);
    assert_runtime_eq!(
        crate::call_node(&node, "getOperator", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("x = 1".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getTarget", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("y".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("y = 1".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("x = 1".into())
    );

    let fluent = crate::call_node(&node, "setOperator", &[RuntimeValue::Int(1)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("y += 1".into())
    );
    let fluent = crate::call_node(&node, "setValue", &[crate::identifier("z")]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setTarget", &[crate::identifier("total")]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("total += z".into())
    );
}

#[test]
fn all_assignment_operators_precedence_and_invalid_arguments() {
    let symbols = [
        "=", "+=", "-=", "*=", "/=", "%=", "**=", "&&=", "||=", "??=", "&=", "|=", "^=", "<<=",
        ">>=", ">>>=",
    ];
    for (operator, symbol) in symbols.iter().enumerate() {
        let node = crate::make_node(
            "AssignmentExpression",
            &[
                crate::identifier("x"),
                RuntimeValue::Int(operator as i64),
                crate::int_literal(1),
            ],
        );
        assert_runtime_eq!(
            crate::call_node(&node, "toString", &[]),
            RuntimeValue::String(format!("x {symbol} 1"))
        );
    }

    let conditional = crate::make_node(
        "ConditionalExpression",
        &[
            crate::identifier("a"),
            crate::identifier("b"),
            crate::identifier("c"),
        ],
    );
    let bad_target = crate::make_node(
        "AssignmentExpression",
        &[conditional, RuntimeValue::Int(0), crate::identifier("d")],
    );
    assert_runtime_eq!(
        crate::call_node(&bad_target, "toString", &[]),
        RuntimeValue::String("(a ? b : c) = d".into())
    );

    let nested = crate::make_node(
        "AssignmentExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::make_node(
                "AssignmentExpression",
                &[
                    crate::identifier("b"),
                    RuntimeValue::Int(0),
                    crate::identifier("c"),
                ],
            ),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&nested, "toString", &[]),
        RuntimeValue::String("a = b = c".into())
    );

    for operator in [16, 17, -1] {
        crate::assert_invalid(
            crate::make_result(
                "AssignmentExpression",
                &[
                    crate::identifier("x"),
                    RuntimeValue::Int(operator),
                    crate::identifier("y"),
                ],
            ),
            "AssignmentExpression.create",
        );
    }
    crate::assert_invalid(
        crate::make_result(
            "AssignmentExpression",
            &[
                crate::identifier("x"),
                RuntimeValue::Int(0),
                crate::type_reference("Int", &[]),
            ],
        ),
        "AssignmentExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "AssignmentExpression",
            &[crate::identifier("x"), RuntimeValue::Int(0)],
        ),
        "AssignmentExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&nested, "setOperator", &[RuntimeValue::Int(99)]),
        "AssignmentExpression.setOperator",
    );
    crate::assert_invalid(
        crate::call_node(&nested, "setValue", &[RuntimeValue::String("x".into())]),
        "AssignmentExpression.setValue",
    );
    crate::assert_undeclared(
        crate::call_node(&nested, "getLeft", &[]),
        "AssignmentExpression",
        "getLeft",
    );
    assert!(matches!(
        crate::call_node(&nested, "getValue", &[RuntimeValue::Int(0)]),
        Err(AstError::InvalidAstOperation { .. })
    ));
}
