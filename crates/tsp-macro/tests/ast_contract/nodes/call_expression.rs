//! Contract coverage for `CallExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let callee = crate::identifier("fn");
    let first = crate::int_literal(1);
    let second = crate::identifier("x");
    let int = crate::type_reference("Int", &[]);
    let node = factory
        .create(
            "CallExpression",
            &[
                callee.clone(),
                RuntimeValue::array(vec![first.clone(), second.clone()]),
                RuntimeValue::array(vec![int.clone()]),
            ],
        )
        .unwrap();
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::CallExpression);
    assert_runtime_eq!(crate::call_node(&node, "getCallee", &[]), callee);
    assert_runtime_eq!(
        crate::get_property(&node, "arguments"),
        RuntimeValue::array(vec![first, second])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeArguments"),
        RuntimeValue::array(vec![int])
    );
    for property in ["isOptional", "isNew", "isTrailingClosure"] {
        assert_runtime_eq!(
            crate::get_property(&node, property),
            RuntimeValue::Bool(false)
        );
    }
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("fn<Int>(1, x)".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getCallee", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("g".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("g<Int>(1, x)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("fn<Int>(1, x)".into())
    );

    crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("g?.<Int>(1, x)".into())
    );
    crate::set_property(&node, "isOptional", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&node, "isTrailingClosure", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("g<Int>(1, x) {}".into())
    );
    crate::set_property(&node, "isNew", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("new g<Int>(1, x) {}".into())
    );

    let fluent = crate::call_node(&node, "setCallee", &[crate::identifier("make")]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("new make<Int>(1, x) {}".into())
    );
}

#[test]
fn defaults_nested_precedence_and_invalid_arguments() {
    let empty = crate::make_node("CallExpression", &[crate::identifier("fn")]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("fn()".into())
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "arguments"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "typeArguments"),
        RuntimeValue::array(vec![])
    );

    let member = crate::make_node(
        "MemberExpression",
        &[crate::identifier("obj"), crate::identifier("method")],
    );
    let method = crate::make_node(
        "CallExpression",
        &[member, RuntimeValue::array(vec![crate::int_literal(2)])],
    );
    assert_runtime_eq!(
        crate::call_node(&method, "toString", &[]),
        RuntimeValue::String("obj.method(2)".into())
    );

    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let called = crate::make_node(
        "CallExpression",
        &[binary, RuntimeValue::array(vec![crate::int_literal(1)])],
    );
    assert_runtime_eq!(
        crate::call_node(&called, "toString", &[]),
        RuntimeValue::String("(a == b)(1)".into())
    );

    let opaque = crate::bridged_node(AstNodeKind::Expression, "helpers.call", 0, 12);
    let bridged = crate::make_node(
        "CallExpression",
        &[opaque, RuntimeValue::array(vec![crate::int_literal(1)])],
    );
    assert_runtime_eq!(
        crate::call_node(&bridged, "toString", &[]),
        RuntimeValue::String("helpers.call(1)".into())
    );

    let spread = crate::make_node("SpreadExpression", &[crate::identifier("args")]);
    let spread_call = crate::make_node(
        "CallExpression",
        &[crate::identifier("fn"), RuntimeValue::array(vec![spread])],
    );
    assert_runtime_eq!(
        crate::call_node(&spread_call, "toString", &[]),
        RuntimeValue::String("fn(...args)".into())
    );

    crate::assert_invalid(
        crate::make_result("CallExpression", &[]),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[crate::identifier("fn"), RuntimeValue::Int(1)],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::identifier("fn"),
                RuntimeValue::array(vec![crate::type_reference("Int", &[])]),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::identifier("fn"),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![crate::int_literal(1)]),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::identifier("fn"),
                RuntimeValue::array(vec![]),
                RuntimeValue::String("Int".into()),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::type_reference("Int", &[]),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::identifier("fn"),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                RuntimeValue::String("Policy".into()),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "CallExpression",
            &[
                crate::identifier("fn"),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
            ],
        ),
        "CallExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setCallee", &[crate::type_reference("Int", &[])]),
        "CallExpression.setCallee",
    );
    assert!(matches!(
        crate::set_property(&empty, "isNew", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&empty, "arguments", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&empty, "typeArguments", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&empty, "getArguments", &[]),
        "CallExpression",
        "getArguments",
    );
    crate::assert_undeclared(
        crate::call_node(&empty, "setArguments", &[]),
        "CallExpression",
        "setArguments",
    );
}
