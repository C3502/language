//! Contract coverage for `ArrowFunctionExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn arrow_function_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let pattern = crate::identifier_pattern("value", false);
    let parameter = crate::make_node(
        "Parameter",
        &[pattern.clone(), crate::type_reference("Int", &[])],
    );
    let type_parameter = crate::make_node("TypeParameter", &[crate::identifier("T")]);
    let body = crate::identifier("result");
    let node = factory
        .create(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![parameter.clone()]),
                body.clone(),
                RuntimeValue::array(vec![type_parameter.clone()]),
                RuntimeValue::Bool(true),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ArrowFunctionExpression
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![type_parameter])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAsync"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async <T>(value: Int) => result".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&pattern, "setIdentifier", &[crate::identifier("next")]).unwrap();
    crate::call_node(&body, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async <T>(next: Int) => changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("async <T>(value: Int) => result".into())
    );

    let return_type = crate::type_reference("Int", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setReturnType", std::slice::from_ref(&return_type)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getReturnType", &[]), return_type);
    let block = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(2)],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&block)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), block);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async <T>(next: Int): Int => { return 2; }".into())
    );
    crate::set_property(&node, "isAsync", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("<T>(next: Int): Int => { return 2; }".into())
    );
}

#[test]
fn arrow_function_defaults_optional_clearing_and_invalid_usage() {
    let empty = crate::make_node("ArrowFunctionExpression", &[]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("() => {}".into())
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "parameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "typeParameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "isAsync"),
        RuntimeValue::Bool(false)
    );

    let defaulted = crate::make_node(
        "ArrowFunctionExpression",
        &[
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&defaulted, "toString", &[]),
        RuntimeValue::String("() => {}".into())
    );

    crate::call_node(&empty, "setReturnType", &[]).unwrap();
    crate::call_node(&empty, "setReturnType", &[RuntimeValue::Undefined]).unwrap();
    let body = crate::identifier("answer");
    crate::call_node(&empty, "setBody", std::slice::from_ref(&body)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("() => answer".into())
    );

    for result in [
        crate::make_result(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("not-effects".into()),
            ],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[RuntimeValue::String("parameters".into())],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-parameter",
            )])],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                crate::type_reference("Int", &[]),
            ],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::array(vec![crate::identifier("not-a-type-parameter")]),
            ],
        ),
        crate::make_result(
            "ArrowFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ArrowFunctionExpression.create");
    }

    crate::assert_invalid(
        crate::call_node(&empty, "setBody", &[crate::type_reference("Int", &[])]),
        "ArrowFunctionExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setBody", &[]),
        "ArrowFunctionExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setReturnType", &[crate::identifier("not-a-type")]),
        "ArrowFunctionExpression.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "getBody", &[RuntimeValue::Undefined]),
        "ArrowFunctionExpression.getBody",
    );
    assert!(matches!(
        crate::set_property(&empty, "isAsync", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&empty, "parameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&empty, "getParameters", &[]),
        "ArrowFunctionExpression",
        "getParameters",
    );
}
