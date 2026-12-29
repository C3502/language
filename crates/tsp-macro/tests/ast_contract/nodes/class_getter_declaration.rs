//! Contract coverage for `ClassGetterDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn class_getter_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("value");
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("field")]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![returned.clone()])],
    );
    let return_type = crate::type_reference("Int", &[]);
    let node = factory
        .create(
            "ClassGetterDeclaration",
            &[identifier.clone(), body.clone(), return_type.clone()],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassGetterDeclaration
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
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    for property in ["isStatic", "isAbstract", "isAsync"] {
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
        RuntimeValue::String("get value(): Int { return field; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("next".into())],
    )
    .unwrap();
    crate::call_node(&returned, "setValue", &[crate::identifier("other")]).unwrap();
    crate::call_node(&return_type, "setTarget", &[crate::identifier("Long")]).unwrap();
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
fn class_getter_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node("ClassGetterDeclaration", &[crate::identifier("value")]);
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
    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Int(2)]).unwrap();
    crate::set_property(&bare, "isStatic", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAbstract", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAsync", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Int(2)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("private static abstract async get total(): String {}".into())
    );

    crate::call_node(&bare, "setAccessModifier", &[]).unwrap();
    crate::call_node(&bare, "setReturnType", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setBody", &[RuntimeValue::Undefined]).unwrap();
    for property in ["isStatic", "isAbstract", "isAsync"] {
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
        RuntimeValue::String("get total();".into())
    );
}

#[test]
fn class_getter_invalid_usage_traps() {
    for result in [
        crate::make_result("ClassGetterDeclaration", &[]),
        crate::make_result(
            "ClassGetterDeclaration",
            &[
                crate::identifier("getter"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ClassGetterDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "ClassGetterDeclaration",
            &[
                crate::identifier("getter"),
                crate::type_reference("Int", &[]),
            ],
        ),
        crate::make_result(
            "ClassGetterDeclaration",
            &[
                crate::identifier("getter"),
                RuntimeValue::Undefined,
                crate::int_literal(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ClassGetterDeclaration.create");
    }

    let node = crate::make_node("ClassGetterDeclaration", &[crate::identifier("getter")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[crate::int_literal(1)]),
        "ClassGetterDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::int_literal(1)]),
        "ClassGetterDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::type_reference("Int", &[])]),
        "ClassGetterDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(9)]),
        "ClassGetterDeclaration.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Int(1)]),
        "ClassGetterDeclaration.getIdentifier",
    );
    assert!(matches!(
        crate::set_property(&node, "isStatic", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getValue", &[]),
        "ClassGetterDeclaration",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&node, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
