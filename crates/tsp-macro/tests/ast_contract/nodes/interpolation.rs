//! Contract coverage for `Interpolation`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn interpolation_create_members_render_and_clone_detaches_expression() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("value");
    let node = factory
        .create(
            "Interpolation",
            &[expression.clone(), RuntimeValue::Bool(false)],
        )
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::Interpolation);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(
        crate::get_property(&node, "isSpread"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("${value}".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_expression = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("items".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("${items}".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("${value}".into())
    );

    crate::set_property(&node, "isSpread", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isSpread"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("${...items}".into())
    );

    let call = crate::make_node("CallExpression", &[crate::identifier("load")]);
    assert_runtime_eq!(
        crate::call_node(&node, "setExpression", std::slice::from_ref(&call)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), call);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("${...load()}".into())
    );
}

#[test]
fn interpolation_defaults_and_invalid_usage() {
    let plain = crate::make_node("Interpolation", &[crate::identifier("x")]);
    assert_runtime_eq!(
        crate::get_property(&plain, "isSpread"),
        RuntimeValue::Bool(false)
    );
    let undefined_flag = crate::make_node(
        "Interpolation",
        &[crate::identifier("x"), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&undefined_flag, "toString", &[]),
        RuntimeValue::String("${x}".into())
    );

    for result in [
        crate::make_result("Interpolation", &[]),
        crate::make_result(
            "Interpolation",
            &[
                crate::identifier("x"),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(false),
            ],
        ),
        crate::make_result("Interpolation", &[crate::type_reference("Int", &[])]),
        crate::make_result(
            "Interpolation",
            &[crate::identifier("x"), RuntimeValue::Int(1)],
        ),
    ] {
        crate::assert_invalid(result, "Interpolation.create");
    }

    crate::assert_invalid(
        crate::call_node(&plain, "setExpression", &[RuntimeValue::String("x".into())]),
        "Interpolation.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&plain, "getExpression", &[RuntimeValue::Undefined]),
        "Interpolation.getExpression",
    );
    assert!(matches!(
        crate::set_property(&plain, "isSpread", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&plain, "getIsSpread", &[]),
        "Interpolation",
        "getIsSpread",
    );
}
