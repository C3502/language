//! Contract coverage for `BinaryExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let left = crate::identifier("a");
    let right = crate::identifier("b");
    let node = factory
        .create(
            "BinaryExpression",
            &[left.clone(), RuntimeValue::Int(0), right.clone()],
        )
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::BinaryExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getLeft", &[]), left);
    assert_runtime_eq!(crate::call_node(&node, "getRight", &[]), right);
    assert_runtime_eq!(
        crate::call_node(&node, "getOperator", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isStrict"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("a == b".into())
    );

    crate::set_property(&node, "isStrict", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isStrict"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("a === b".into())
    );
    crate::call_node(&node, "setOperator", &[RuntimeValue::Int(1)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("a !== b".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner_left = crate::call_node(&node, "getLeft", &[]).unwrap();
    crate::call_node(&inner_left, "setName", &[RuntimeValue::String("x".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("x !== b".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("a !== b".into())
    );

    let fluent = crate::call_node(&node, "setLeft", &[crate::int_literal(1)]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setRight", &[crate::int_literal(2)]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("1 !== 2".into())
    );
}

#[test]
fn precedence_strictness_defaults_and_invalid_arguments() {
    let conditional = crate::make_node(
        "ConditionalExpression",
        &[
            crate::identifier("a"),
            crate::identifier("b"),
            crate::identifier("c"),
        ],
    );
    let strict = crate::make_node(
        "BinaryExpression",
        &[
            conditional.clone(),
            RuntimeValue::Int(0),
            crate::identifier("d"),
            RuntimeValue::Bool(true),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&strict, "toString", &[]),
        RuntimeValue::String("(a ? b : c) === d".into())
    );
    let right_nested = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::make_node(
                "BinaryExpression",
                &[
                    crate::identifier("b"),
                    RuntimeValue::Int(0),
                    crate::identifier("c"),
                ],
            ),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&right_nested, "toString", &[]),
        RuntimeValue::String("a == (b == c)".into())
    );
    let left_nested = crate::make_node(
        "BinaryExpression",
        &[
            crate::make_node(
                "BinaryExpression",
                &[
                    crate::identifier("a"),
                    RuntimeValue::Int(0),
                    crate::identifier("b"),
                ],
            ),
            RuntimeValue::Int(1),
            crate::identifier("c"),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&left_nested, "toString", &[]),
        RuntimeValue::String("a == b != c".into())
    );
    let defaulted = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&defaulted, "isStrict"),
        RuntimeValue::Bool(false)
    );

    for operator in [2, 3, -1] {
        crate::assert_invalid(
            crate::make_result(
                "BinaryExpression",
                &[
                    crate::identifier("a"),
                    RuntimeValue::Int(operator),
                    crate::identifier("b"),
                ],
            ),
            "BinaryExpression.create",
        );
    }
    crate::assert_invalid(
        crate::make_result(
            "BinaryExpression",
            &[
                crate::type_reference("Int", &[]),
                RuntimeValue::Int(0),
                crate::identifier("b"),
            ],
        ),
        "BinaryExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "BinaryExpression",
            &[
                crate::identifier("a"),
                RuntimeValue::Int(0),
                crate::identifier("b"),
                RuntimeValue::Int(1),
            ],
        ),
        "BinaryExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "BinaryExpression",
            &[crate::identifier("a"), RuntimeValue::Int(0)],
        ),
        "BinaryExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&strict, "setOperator", &[RuntimeValue::Int(8)]),
        "BinaryExpression.setOperator",
    );
    crate::assert_invalid(
        crate::call_node(&strict, "setLeft", &[RuntimeValue::Int(1)]),
        "BinaryExpression.setLeft",
    );
    assert!(matches!(
        crate::set_property(&strict, "isStrict", RuntimeValue::String("true".into())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&strict, "getIsStrict", &[]),
        "BinaryExpression",
        "getIsStrict",
    );
}
