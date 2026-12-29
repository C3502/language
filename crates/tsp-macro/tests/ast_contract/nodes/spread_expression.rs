//! Contract coverage for `SpreadExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("args");
    let node = factory
        .create("SpreadExpression", std::slice::from_ref(&expression))
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::SpreadExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("...args".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("values".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("...values".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("...args".into())
    );

    let call = crate::make_node("CallExpression", &[crate::identifier("collect")]);
    let fluent = crate::call_node(&node, "setExpression", std::slice::from_ref(&call)).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("...collect()".into())
    );
}

#[test]
fn invalid_arguments_trap() {
    let node = crate::make_node("SpreadExpression", &[crate::identifier("args")]);
    crate::assert_invalid(
        crate::make_result("SpreadExpression", &[]),
        "SpreadExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "SpreadExpression",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "SpreadExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("SpreadExpression", &[crate::type_reference("Int", &[])]),
        "SpreadExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("SpreadExpression", &[RuntimeValue::String("args".into())]),
        "SpreadExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[RuntimeValue::Int(1)]),
        "SpreadExpression.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getExpression", &[RuntimeValue::Int(1)]),
        "SpreadExpression.getExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getSpread", &[]),
        "SpreadExpression",
        "getSpread",
    );
    assert!(matches!(
        crate::get_property(&node, "isSpread"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
