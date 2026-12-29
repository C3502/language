//! Contract coverage for `ClassConstructorDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn class_constructor_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let type_parameter = crate::make_node("TypeParameter", &[crate::identifier("T")]);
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
    let node = factory
        .create(
            "ClassConstructorDeclaration",
            &[
                RuntimeValue::array(vec![parameter.clone()]),
                body.clone(),
                RuntimeValue::array(vec![type_parameter.clone()]),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassConstructorDeclaration
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![type_parameter.clone()])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter.clone()])
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("constructor<T>(value: Int) { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&type_parameter, "setIdentifier", &[crate::identifier("U")]).unwrap();
    crate::call_node(&parameter, "setType", &[crate::type_reference("Long", &[])]).unwrap();
    crate::call_node(&returned, "setValue", &[crate::identifier("other")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("constructor<U>(value: Long) { return other; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("constructor<T>(value: Int) { return value; }".into())
    );
}

#[test]
fn class_constructor_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node("ClassConstructorDeclaration", &[]);
    assert_runtime_eq!(
        crate::get_property(&bare, "typeParameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "parameters"),
        RuntimeValue::array(vec![])
    );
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
        RuntimeValue::String("constructor();".into())
    );

    let body = crate::make_node("BlockStatement", &[]);
    assert_runtime_eq!(
        crate::call_node(&bare, "setBody", std::slice::from_ref(&body)),
        bare.clone()
    );
    assert_runtime_eq!(crate::call_node(&bare, "getBody", &[]), body);
    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Int(2)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("private constructor() {}".into())
    );

    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setBody", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getBody", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("constructor();".into())
    );
}

#[test]
fn class_constructor_invalid_usage_traps() {
    for result in [
        crate::make_result(
            "ClassConstructorDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ClassConstructorDeclaration", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "ClassConstructorDeclaration",
            &[RuntimeValue::Undefined, crate::type_reference("Int", &[])],
        ),
        crate::make_result(
            "ClassConstructorDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::array(vec![crate::identifier("T")]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ClassConstructorDeclaration.create");
    }

    let node = crate::make_node("ClassConstructorDeclaration", &[]);
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::type_reference("Int", &[])]),
        "ClassConstructorDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(9)]),
        "ClassConstructorDeclaration.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getBody", &[RuntimeValue::Int(1)]),
        "ClassConstructorDeclaration.getBody",
    );
    assert!(matches!(
        crate::set_property(&node, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "typeParameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "setIdentifier", &[]),
        "ClassConstructorDeclaration",
        "setIdentifier",
    );
    assert!(matches!(
        crate::get_property(&node, "body"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
