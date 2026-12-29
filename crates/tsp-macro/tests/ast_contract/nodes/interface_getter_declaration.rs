//! Contract coverage for `InterfaceGetterDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn interface_getter_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("value");
    let return_type = crate::type_reference("Int", &[]);
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("field")]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![returned.clone()])],
    );
    let node = factory
        .create(
            "InterfaceGetterDeclaration",
            &[identifier.clone(), return_type.clone(), body.clone()],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceGetterDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        return_type.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("get value(): Int { return field; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("next".into())],
    )
    .unwrap();
    crate::call_node(&return_type, "setTarget", &[crate::identifier("Long")]).unwrap();
    crate::call_node(&returned, "setValue", &[crate::identifier("other")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("get next(): Long { return other; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("get value(): Int { return field; }".into())
    );
}

#[test]
fn interface_getter_setters_optional_parts_and_invalid_usage() {
    let bare = crate::make_node("InterfaceGetterDeclaration", &[crate::identifier("value")]);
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
        RuntimeValue::String("get value();".into())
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
    let next_return_type = crate::type_reference("String", &[]);
    assert_runtime_eq!(
        crate::call_node(
            &bare,
            "setReturnType",
            std::slice::from_ref(&next_return_type)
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
        RuntimeValue::String("get total(): String {}".into())
    );
    crate::call_node(&bare, "setReturnType", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setBody", &[]).unwrap();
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
        RuntimeValue::String("get total();".into())
    );

    for result in [
        crate::make_result("InterfaceGetterDeclaration", &[]),
        crate::make_result(
            "InterfaceGetterDeclaration",
            &[
                crate::identifier("getter"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("InterfaceGetterDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "InterfaceGetterDeclaration",
            &[crate::identifier("getter"), crate::int_literal(1)],
        ),
        crate::make_result(
            "InterfaceGetterDeclaration",
            &[
                crate::identifier("getter"),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceGetterDeclaration.create");
    }
    crate::assert_invalid(
        crate::call_node(&bare, "setIdentifier", &[crate::int_literal(1)]),
        "InterfaceGetterDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setReturnType", &[crate::int_literal(1)]),
        "InterfaceGetterDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setBody", &[crate::type_reference("Int", &[])]),
        "InterfaceGetterDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getBody", &[RuntimeValue::Int(1)]),
        "InterfaceGetterDeclaration.getBody",
    );
    assert!(matches!(
        crate::set_property(&bare, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&bare, "getValue", &[]),
        "InterfaceGetterDeclaration",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&bare, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
