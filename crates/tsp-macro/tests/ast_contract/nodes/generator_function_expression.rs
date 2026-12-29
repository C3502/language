//! Contract coverage for `GeneratorFunctionExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn generator_function_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let pattern = crate::identifier_pattern("value", false);
    let parameter = crate::make_node(
        "Parameter",
        &[pattern.clone(), crate::type_reference("Int", &[])],
    );
    let type_parameter = crate::make_node("TypeParameter", &[crate::identifier("T")]);
    let returned = crate::int_literal(1);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            std::slice::from_ref(&returned),
        )])],
    );
    let node = factory
        .create(
            "GeneratorFunctionExpression",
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
        AstNodeKind::GeneratorFunctionExpression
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
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async function* <T>(value: Int) { return 1; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&pattern, "setIdentifier", &[crate::identifier("next")]).unwrap();
    crate::call_node(&returned, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async function* <T>(next: Int) { return 2; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("async function* <T>(value: Int) { return 1; }".into())
    );

    let return_type = crate::type_reference("Int", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setReturnType", std::slice::from_ref(&return_type)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getReturnType", &[]), return_type);
    let replacement = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(3)],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&replacement)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("async function* <T>(next: Int): Int { return 3; }".into())
    );
    crate::set_property(&node, "isAsync", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("function* <T>(next: Int): Int { return 3; }".into())
    );
}

#[test]
fn generator_function_defaults_optional_clearing_and_invalid_usage() {
    let empty = crate::make_node("GeneratorFunctionExpression", &[]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("function* () {}".into())
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "isAsync"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "parameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&empty, "typeParameters"),
        RuntimeValue::array(vec![])
    );

    let defaulted = crate::make_node(
        "GeneratorFunctionExpression",
        &[
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&defaulted, "toString", &[]),
        RuntimeValue::String("function* () {}".into())
    );
    crate::call_node(&empty, "setReturnType", &[]).unwrap();
    crate::call_node(&empty, "setReturnType", &[RuntimeValue::Undefined]).unwrap();

    for result in [
        crate::make_result(
            "GeneratorFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "GeneratorFunctionExpression",
            &[RuntimeValue::String("parameters".into())],
        ),
        crate::make_result(
            "GeneratorFunctionExpression",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-parameter",
            )])],
        ),
        crate::make_result(
            "GeneratorFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                crate::identifier("not-a-block"),
            ],
        ),
        crate::make_result(
            "GeneratorFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::array(vec![crate::identifier("not-a-type-parameter")]),
            ],
        ),
        crate::make_result(
            "GeneratorFunctionExpression",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("true".into()),
            ],
        ),
    ] {
        crate::assert_invalid(result, "GeneratorFunctionExpression.create");
    }

    crate::assert_invalid(
        crate::call_node(&empty, "setBody", &[crate::identifier("not-a-block")]),
        "GeneratorFunctionExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setBody", &[RuntimeValue::Undefined]),
        "GeneratorFunctionExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setReturnType", &[crate::identifier("not-a-type")]),
        "GeneratorFunctionExpression.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "getReturnType", &[RuntimeValue::Undefined]),
        "GeneratorFunctionExpression.getReturnType",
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
        crate::call_node(&empty, "getBodyBlock", &[]),
        "GeneratorFunctionExpression",
        "getBodyBlock",
    );
}
