//! Contract coverage for `ClassFieldDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn class_field_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("count");
    let type_node = crate::type_reference("Int", &[]);
    let initializer = crate::int_literal(1);
    let node = factory
        .create(
            "ClassFieldDeclaration",
            &[identifier.clone(), type_node.clone(), initializer.clone()],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassFieldDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), type_node.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "getInitializer", &[]),
        initializer.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    for property in [
        "isOptional",
        "isReadonly",
        "isStatic",
        "isAbstract",
        "isOverride",
    ] {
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
        RuntimeValue::String("count: Int = 1;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("total".into())],
    )
    .unwrap();
    crate::call_node(&type_node, "setTarget", &[crate::identifier("Long")]).unwrap();
    crate::call_node(&initializer, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("total: Long = 2;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("count: Int = 1;".into())
    );
}

#[test]
fn class_field_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node("ClassFieldDeclaration", &[crate::identifier("value")]);
    assert_runtime_eq!(
        crate::call_node(&bare, "getType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getInitializer", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("value;".into())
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
    assert_runtime_eq!(
        crate::call_node(&bare, "getIdentifier", &[]),
        next_identifier
    );
    let next_type = crate::type_reference("String", &[]);
    assert_runtime_eq!(
        crate::call_node(&bare, "setType", std::slice::from_ref(&next_type)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getType", &[]), next_type);
    let next_initializer = crate::string_literal("hello");
    assert_runtime_eq!(
        crate::call_node(
            &bare,
            "setInitializer",
            std::slice::from_ref(&next_initializer)
        ),
        bare.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getInitializer", &[]),
        next_initializer
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("total: String = \"hello\";".into())
    );

    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Int(0)]).unwrap();
    crate::set_property(&bare, "isOptional", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isReadonly", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isStatic", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAbstract", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isOverride", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String(
            "public static abstract override readonly total?: String = \"hello\";".into()
        )
    );

    crate::call_node(&bare, "setAccessModifier", &[]).unwrap();
    crate::call_node(&bare, "setType", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setInitializer", &[RuntimeValue::Undefined]).unwrap();
    crate::set_property(&bare, "isOptional", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&bare, "isOverride", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("static abstract readonly total;".into())
    );
}

#[test]
fn class_field_invalid_usage_traps() {
    for result in [
        crate::make_result("ClassFieldDeclaration", &[]),
        crate::make_result(
            "ClassFieldDeclaration",
            &[
                crate::identifier("x"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ClassFieldDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "ClassFieldDeclaration",
            &[crate::identifier("x"), crate::int_literal(1)],
        ),
    ] {
        crate::assert_invalid(result, "ClassFieldDeclaration.create");
    }

    let node = crate::make_node("ClassFieldDeclaration", &[crate::identifier("value")]);
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Int(1)]),
        "ClassFieldDeclaration.getIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "ClassFieldDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[crate::int_literal(1)]),
        "ClassFieldDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setType", &[crate::identifier("x")]),
        "ClassFieldDeclaration.setType",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setInitializer",
            &[crate::type_reference("Int", &[])],
        ),
        "ClassFieldDeclaration.setInitializer",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(9)]),
        "ClassFieldDeclaration.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getType", &[RuntimeValue::Int(1)]),
        "ClassFieldDeclaration.getType",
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
        crate::call_node(&node, "addAnnotation", &[]),
        "ClassFieldDeclaration",
        "addAnnotation",
    );
    assert!(matches!(
        crate::get_property(&node, "name"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
