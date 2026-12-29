//! Contract coverage for `StaticBlockDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn static_block_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("value")]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![returned.clone()])],
    );
    let node = factory
        .create("StaticBlockDeclaration", std::slice::from_ref(&body))
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::StaticBlockDeclaration
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("static { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&returned, "setValue", &[crate::identifier("other")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("static { return other; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("static { return value; }".into())
    );
}

#[test]
fn static_block_defaults_set_body_and_invalid_usage() {
    let bare = crate::make_node("StaticBlockDeclaration", &[]);
    assert_eq!(
        crate::call_node(&bare, "getBody", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::BlockStatement
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("static {}".into())
    );
    let undefined_body = crate::make_node("StaticBlockDeclaration", &[RuntimeValue::Undefined]);
    assert_runtime_eq!(
        crate::call_node(&undefined_body, "toString", &[]),
        RuntimeValue::String("static {}".into())
    );

    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ExpressionStatement",
            &[crate::identifier("init")],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "setBody", std::slice::from_ref(&body)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("static { init; }".into())
    );

    for result in [
        crate::make_result(
            "StaticBlockDeclaration",
            &[RuntimeValue::Undefined, RuntimeValue::Undefined],
        ),
        crate::make_result(
            "StaticBlockDeclaration",
            &[crate::type_reference("Int", &[])],
        ),
    ] {
        crate::assert_invalid(result, "StaticBlockDeclaration.create");
    }
    crate::assert_invalid(
        crate::call_node(&bare, "setBody", &[]),
        "StaticBlockDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setBody", &[crate::identifier("x")]),
        "StaticBlockDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getBody", &[RuntimeValue::Int(1)]),
        "StaticBlockDeclaration.getBody",
    );
    assert!(matches!(
        crate::set_property(&bare, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&bare, "setIdentifier", &[]),
        "StaticBlockDeclaration",
        "setIdentifier",
    );
    assert!(matches!(
        crate::get_property(&bare, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
