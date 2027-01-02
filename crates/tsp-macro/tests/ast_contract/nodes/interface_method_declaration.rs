//! Contract coverage for `InterfaceMethodDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn interface_method_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("compute");
    let parameter = crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern("value", false),
            crate::type_reference("Int", &[]),
        ],
    );
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("value")]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![returned.clone()])],
    );
    let return_type = crate::type_reference("Bool", &[]);
    let node = factory
        .create(
            "InterfaceMethodDeclaration",
            &[
                identifier.clone(),
                RuntimeValue::array(vec![parameter.clone()]),
                return_type.clone(),
                body.clone(),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceMethodDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        return_type.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    for property in ["isOptional", "isAsync", "isGenerator"] {
        assert_runtime_eq!(
            crate::get_property(&node, property),
            RuntimeValue::Bool(false)
        );
    }
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("compute(value: Int): Bool { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    crate::call_node(&parameter, "setType", &[crate::type_reference("Long", &[])]).unwrap();
    crate::call_node(&returned, "setValue", &[crate::identifier("other")]).unwrap();
    crate::call_node(&return_type, "setTarget", &[crate::identifier("Flag")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("changed(value: Long): Flag { return other; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("compute(value: Int): Bool { return value; }".into())
    );
}

#[test]
fn interface_method_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node(
        "InterfaceMethodDeclaration",
        &[crate::identifier("compute")],
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getReturnType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("compute();".into())
    );

    let next_identifier = crate::identifier("go");
    assert_runtime_eq!(
        crate::call_node(
            &bare,
            "setIdentifier",
            std::slice::from_ref(&next_identifier)
        ),
        bare.clone()
    );
    let next_return_type = crate::type_reference("Int", &[]);
    assert_runtime_eq!(
        crate::call_node(
            &bare,
            "setReturnType",
            std::slice::from_ref(&next_return_type)
        ),
        bare.clone()
    );
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("value")]);
    let block = crate::make_node("BlockStatement", &[RuntimeValue::array(vec![returned])]);
    assert_runtime_eq!(
        crate::call_node(&bare, "setBody", std::slice::from_ref(&block)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getBody", &[]), block);
    crate::set_property(&bare, "isOptional", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAsync", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isGenerator", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("async *go?(): Int { return value; }".into())
    );

    crate::call_node(&bare, "setReturnType", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setBody", &[]).unwrap();
    for property in ["isOptional", "isAsync", "isGenerator"] {
        crate::set_property(&bare, property, RuntimeValue::Bool(false)).unwrap();
    }
    assert_runtime_eq!(
        crate::call_node(&bare, "getReturnType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("go();".into())
    );

    let parameter = crate::make_node("Parameter", &[crate::identifier_pattern("value", false)]);
    let with_body = crate::make_node(
        "InterfaceMethodDeclaration",
        &[
            crate::identifier("compute"),
            RuntimeValue::array(vec![parameter.clone()]),
            crate::type_reference("Int", &[]),
            crate::make_node("BlockStatement", &[]),
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&with_body, "parameters"),
        RuntimeValue::array(vec![parameter])
    );
    assert_runtime_eq!(
        crate::call_node(&with_body, "toString", &[]),
        RuntimeValue::String("compute(value): Int {}".into())
    );
}

#[test]
fn interface_method_invalid_usage_traps() {
    for result in [
        crate::make_result("InterfaceMethodDeclaration", &[]),
        crate::make_result(
            "InterfaceMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("not-effects".into()),
            ],
        ),
        crate::make_result(
            "InterfaceMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("InterfaceMethodDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "InterfaceMethodDeclaration",
            &[crate::identifier("m"), RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "InterfaceMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                crate::int_literal(1),
            ],
        ),
        crate::make_result(
            "InterfaceMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceMethodDeclaration.create");
    }

    let node = crate::make_node("InterfaceMethodDeclaration", &[crate::identifier("m")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "InterfaceMethodDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::int_literal(1)]),
        "InterfaceMethodDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::type_reference("Int", &[])]),
        "InterfaceMethodDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getReturnType", &[RuntimeValue::Int(1)]),
        "InterfaceMethodDeclaration.getReturnType",
    );
    assert!(matches!(
        crate::set_property(&node, "isOptional", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "typeParameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "setTypeParameters", &[]),
        "InterfaceMethodDeclaration",
        "setTypeParameters",
    );
    assert!(matches!(
        crate::get_property(&node, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
