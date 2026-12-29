//! Contract coverage for `InterfaceFieldDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn interface_field_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("value");
    let type_node = crate::type_reference("Int", &[]);
    let node = factory
        .create(
            "InterfaceFieldDeclaration",
            &[identifier.clone(), type_node.clone()],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceFieldDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), type_node.clone());
    for property in ["isOptional", "isReadonly"] {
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
        RuntimeValue::String("value: Int;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("total".into())],
    )
    .unwrap();
    crate::call_node(&type_node, "setTarget", &[crate::identifier("Long")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("total: Long;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value: Int;".into())
    );
}

#[test]
fn interface_field_setters_modifiers_and_invalid_usage() {
    let node = crate::make_node(
        "InterfaceFieldDeclaration",
        &[
            crate::identifier("value"),
            crate::type_reference("Int", &[]),
        ],
    );
    let next_identifier = crate::identifier("next");
    assert_runtime_eq!(
        crate::call_node(
            &node,
            "setIdentifier",
            std::slice::from_ref(&next_identifier)
        ),
        node.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        next_identifier
    );
    let next_type = crate::type_reference("String", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setType", std::slice::from_ref(&next_type)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), next_type);
    crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isReadonly", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("readonly next?: String;".into())
    );
    crate::set_property(&node, "isOptional", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("readonly next: String;".into())
    );

    for result in [
        crate::make_result("InterfaceFieldDeclaration", &[]),
        crate::make_result("InterfaceFieldDeclaration", &[crate::identifier("value")]),
        crate::make_result(
            "InterfaceFieldDeclaration",
            &[
                crate::identifier("value"),
                crate::type_reference("Int", &[]),
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "InterfaceFieldDeclaration",
            &[crate::int_literal(1), crate::type_reference("Int", &[])],
        ),
        crate::make_result(
            "InterfaceFieldDeclaration",
            &[crate::identifier("value"), crate::int_literal(1)],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceFieldDeclaration.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "InterfaceFieldDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setType", &[crate::int_literal(1)]),
        "InterfaceFieldDeclaration.setType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getType", &[RuntimeValue::Int(1)]),
        "InterfaceFieldDeclaration.getType",
    );
    assert!(matches!(
        crate::set_property(&node, "isReadonly", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getOptional", &[]),
        "InterfaceFieldDeclaration",
        "getOptional",
    );
    assert!(matches!(
        crate::get_property(&node, "type"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
