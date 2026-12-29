//! Contract coverage for `MemberExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let object = crate::identifier("obj");
    let prop = crate::identifier("value");
    let node = factory
        .create("MemberExpression", &[object.clone(), prop.clone()])
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::MemberExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getObject", &[]), object);
    assert_runtime_eq!(crate::call_node(&node, "getIdentifier", &[]), prop);
    assert_runtime_eq!(
        crate::get_property(&node, "isOptional"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("obj.value".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getIdentifier", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("other".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("obj.other".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("obj.value".into())
    );

    crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isOptional"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("obj?.other".into())
    );

    let fluent = crate::call_node(&node, "setObject", &[crate::identifier("record")]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setIdentifier", &[crate::identifier("field")]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("record?.field".into())
    );
}

#[test]
fn precedence_bridged_receivers_and_invalid_arguments() {
    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let node = crate::make_node("MemberExpression", &[binary, crate::identifier("field")]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(a == b).field".into())
    );

    let call = crate::make_node("CallExpression", &[crate::identifier("make")]);
    let from_call = crate::make_node("MemberExpression", &[call, crate::identifier("field")]);
    assert_runtime_eq!(
        crate::call_node(&from_call, "toString", &[]),
        RuntimeValue::String("make().field".into())
    );

    let opaque = crate::bridged_node(AstNodeKind::Expression, "opaque.receiver", 0, 15);
    let bridged = crate::make_node("MemberExpression", &[opaque, crate::identifier("field")]);
    assert_runtime_eq!(
        crate::call_node(&bridged, "toString", &[]),
        RuntimeValue::String("opaque.receiver.field".into())
    );

    crate::assert_invalid(
        crate::make_result(
            "MemberExpression",
            &[crate::identifier("obj"), crate::int_literal(1)],
        ),
        "MemberExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "MemberExpression",
            &[
                crate::type_reference("Int", &[]),
                crate::identifier("field"),
            ],
        ),
        "MemberExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "MemberExpression",
            &[
                crate::identifier("obj"),
                crate::identifier("field"),
                RuntimeValue::Int(1),
            ],
        ),
        "MemberExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("MemberExpression", &[crate::identifier("obj")]),
        "MemberExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setIdentifier",
            &[crate::identifier("ok"), crate::identifier("extra")],
        ),
        "MemberExpression.setIdentifier",
    );
    assert!(matches!(
        crate::set_property(&node, "isOptional", RuntimeValue::String("yes".into())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getIsOptional", &[]),
        "MemberExpression",
        "getIsOptional",
    );
}
