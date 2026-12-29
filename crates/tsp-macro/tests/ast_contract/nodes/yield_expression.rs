//! Contract coverage for `YieldExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn yield_expression_create_members_render_and_clone_detachment() {
    let mut factory = AstFactoryContext::default();
    let value = crate::identifier("value");
    let node = factory
        .create("YieldExpression", std::slice::from_ref(&value))
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::YieldExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getValue", &[]), value.clone());
    assert_runtime_eq!(
        crate::get_property(&node, "isDelegate"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("yield value".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&value, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("yield changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("yield value".into())
    );

    crate::set_property(&node, "isDelegate", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isDelegate"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("yield* changed".into())
    );

    let type_value = crate::type_reference("Int", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setValue", std::slice::from_ref(&type_value)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getValue", &[]), type_value);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("yield* Int".into())
    );
    crate::set_property(&node, "isDelegate", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("yield Int".into())
    );
}

#[test]
fn yield_expression_defaults_clearing_and_invalid_usage() {
    let empty = crate::make_node("YieldExpression", &[]);
    assert_runtime_eq!(
        crate::call_node(&empty, "getValue", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("yield".into())
    );
    let undefined = crate::make_node(
        "YieldExpression",
        &[RuntimeValue::Undefined, RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&undefined, "toString", &[]),
        RuntimeValue::String("yield".into())
    );

    let expression = crate::identifier("value");
    crate::call_node(&empty, "setValue", std::slice::from_ref(&expression)).unwrap();
    crate::call_node(&empty, "setValue", &[RuntimeValue::Undefined]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&empty, "getValue", &[]),
        RuntimeValue::Undefined
    );
    crate::call_node(&empty, "setValue", std::slice::from_ref(&expression)).unwrap();
    crate::call_node(&empty, "setValue", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("yield".into())
    );

    for result in [
        crate::make_result(
            "YieldExpression",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Bool(false),
                RuntimeValue::Bool(false),
            ],
        ),
        crate::make_result(
            "YieldExpression",
            &[RuntimeValue::String("not-a-node".into())],
        ),
        crate::make_result(
            "YieldExpression",
            &[crate::identifier_pattern("not-an-expression", false)],
        ),
        crate::make_result(
            "YieldExpression",
            &[RuntimeValue::Undefined, RuntimeValue::Int(1)],
        ),
    ] {
        crate::assert_invalid(result, "YieldExpression.create");
    }

    crate::assert_invalid(
        crate::call_node(
            &empty,
            "setValue",
            &[crate::identifier_pattern("not-an-expression", false)],
        ),
        "YieldExpression.setValue",
    );
    crate::assert_invalid(
        crate::call_node(
            &empty,
            "setValue",
            &[expression.clone(), expression.clone()],
        ),
        "YieldExpression.setValue",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "getValue", &[RuntimeValue::Undefined]),
        "YieldExpression.getValue",
    );
    assert!(matches!(
        crate::set_property(&empty, "isDelegate", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&empty, "getDelegate", &[]),
        "YieldExpression",
        "getDelegate",
    );
}
