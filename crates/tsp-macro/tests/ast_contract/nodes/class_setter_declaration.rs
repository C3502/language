//! Contract coverage for `ClassSetterDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn class_setter_create_members_render_and_clone_detaches_children() {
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
    let expression = crate::make_node("ExpressionStatement", std::slice::from_ref(&statement));
    let body = crate::make_node("BlockStatement", &[RuntimeValue::array(vec![expression])]);
    let node = factory
        .create(
            "ClassSetterDeclaration",
            &[
                identifier.clone(),
                RuntimeValue::array(vec![parameter.clone()]),
                body.clone(),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassSetterDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter.clone()])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    for property in ["isStatic", "isAbstract"] {
        assert_runtime_eq!(
            crate::get_property(&node, property),
            RuntimeValue::Bool(false)
        );
    }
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
fn class_setter_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node("ClassSetterDeclaration", &[crate::identifier("value")]);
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
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ExpressionStatement",
            &[crate::identifier("store")],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "setBody", std::slice::from_ref(&body)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getBody", &[]), body);
    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Int(1)]).unwrap();
    crate::set_property(&bare, "isStatic", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAbstract", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Int(1)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("protected static abstract set total() { store; }".into())
    );

    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setBody", &[]).unwrap();
    for property in ["isStatic", "isAbstract"] {
        crate::set_property(&bare, property, RuntimeValue::Bool(false)).unwrap();
    }
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("set total();".into())
    );
}

#[test]
fn class_setter_invalid_usage_traps() {
    for result in [
        crate::make_result("ClassSetterDeclaration", &[]),
        crate::make_result(
            "ClassSetterDeclaration",
            &[
                crate::identifier("setter"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ClassSetterDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "ClassSetterDeclaration",
            &[crate::identifier("setter"), RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "ClassSetterDeclaration",
            &[
                crate::identifier("setter"),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ClassSetterDeclaration.create");
    }

    let node = crate::make_node("ClassSetterDeclaration", &[crate::identifier("setter")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "ClassSetterDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::type_reference("Int", &[])]),
        "ClassSetterDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(9)]),
        "ClassSetterDeclaration.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Int(1)]),
        "ClassSetterDeclaration.getIdentifier",
    );
    assert!(matches!(
        crate::set_property(&node, "isAbstract", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "parameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getValue", &[]),
        "ClassSetterDeclaration",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&node, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
