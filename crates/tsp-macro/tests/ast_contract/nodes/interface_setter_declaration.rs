//! Contract coverage for `InterfaceSetterDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn interface_setter_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("value");
    let parameter = crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern("next", false),
            crate::type_reference("Int", &[]),
        ],
    );
    let statement = crate::identifier("store");
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ExpressionStatement",
            std::slice::from_ref(&statement),
        )])],
    );
    let node = factory
        .create(
            "InterfaceSetterDeclaration",
            &[
                identifier.clone(),
                RuntimeValue::array(vec![parameter.clone()]),
                body.clone(),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceSetterDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter.clone()])
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("set value(next: Int) { store; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("total".into())],
    )
    .unwrap();
    crate::call_node(&parameter, "setType", &[crate::type_reference("Long", &[])]).unwrap();
    crate::call_node(
        &statement,
        "setName",
        &[RuntimeValue::String("save".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("set total(next: Long) { save; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("set value(next: Int) { store; }".into())
    );
}

#[test]
fn interface_setter_setters_optional_parts_and_invalid_usage() {
    let bare = crate::make_node("InterfaceSetterDeclaration", &[crate::identifier("value")]);
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "parameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("set value();".into())
    );

    let next_identifier = crate::identifier("total");
    assert_runtime_eq!(
        crate::call_node(
            &bare,
            "setIdentifier",
            std::slice::from_ref(&next_identifier)
        ),
        bare.clone()
    );
    let body = crate::make_node("BlockStatement", &[]);
    assert_runtime_eq!(
        crate::call_node(&bare, "setBody", std::slice::from_ref(&body)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("set total() {}".into())
    );
    crate::call_node(&bare, "setBody", &[RuntimeValue::Undefined]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("set total();".into())
    );

    for result in [
        crate::make_result("InterfaceSetterDeclaration", &[]),
        crate::make_result(
            "InterfaceSetterDeclaration",
            &[
                crate::identifier("setter"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("InterfaceSetterDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "InterfaceSetterDeclaration",
            &[crate::identifier("setter"), RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "InterfaceSetterDeclaration",
            &[
                crate::identifier("setter"),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceSetterDeclaration.create");
    }
    crate::assert_invalid(
        crate::call_node(&bare, "setIdentifier", &[]),
        "InterfaceSetterDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setBody", &[crate::type_reference("Int", &[])]),
        "InterfaceSetterDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getIdentifier", &[RuntimeValue::Int(1)]),
        "InterfaceSetterDeclaration.getIdentifier",
    );
    assert!(matches!(
        crate::set_property(&bare, "parameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&bare, "getValue", &[]),
        "InterfaceSetterDeclaration",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&bare, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
