//! Contract coverage for `ClassMethodDeclaration`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn class_method_create_members_render_and_clone_detaches_children() {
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
            "ClassMethodDeclaration",
            &[
                identifier.clone(),
                RuntimeValue::array(vec![parameter.clone()]),
                body.clone(),
                return_type.clone(),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassMethodDeclaration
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
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    for property in [
        "isStatic",
        "isAbstract",
        "isOverride",
        "isAsync",
        "isGenerator",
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
fn class_method_setters_modifiers_and_optional_parts() {
    let bare = crate::make_node("ClassMethodDeclaration", &[crate::identifier("run")]);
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
        RuntimeValue::String("run();".into())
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
    assert_runtime_eq!(
        crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Int(1)]),
        bare.clone()
    );
    crate::set_property(&bare, "isStatic", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAbstract", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isOverride", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isAsync", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&bare, "isGenerator", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Int(1)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String(
            "protected static abstract override async *go(): Int { return value; }".into()
        )
    );

    crate::call_node(&bare, "setAccessModifier", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&bare, "setReturnType", &[]).unwrap();
    crate::call_node(&bare, "setBody", &[RuntimeValue::Undefined]).unwrap();
    for property in [
        "isStatic",
        "isAbstract",
        "isOverride",
        "isAsync",
        "isGenerator",
    ] {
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
        crate::call_node(&bare, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("go();".into())
    );

    let parameter = crate::make_node("Parameter", &[crate::identifier_pattern("value", false)]);
    let with_body = crate::make_node(
        "ClassMethodDeclaration",
        &[
            crate::identifier("compute"),
            RuntimeValue::array(vec![parameter.clone()]),
            crate::make_node("BlockStatement", &[]),
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&with_body, "parameters"),
        RuntimeValue::array(vec![parameter])
    );
    assert_runtime_eq!(
        crate::call_node(&with_body, "toString", &[]),
        RuntimeValue::String("compute(value) {}".into())
    );
}

#[test]
fn class_method_invalid_usage_traps() {
    for result in [
        crate::make_result("ClassMethodDeclaration", &[]),
        crate::make_result(
            "ClassMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("not-effects".into()),
            ],
        ),
        crate::make_result(
            "ClassMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ClassMethodDeclaration", &[crate::int_literal(1)]),
        crate::make_result(
            "ClassMethodDeclaration",
            &[crate::identifier("m"), RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "ClassMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
        crate::make_result(
            "ClassMethodDeclaration",
            &[
                crate::identifier("m"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::int_literal(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ClassMethodDeclaration.create");
    }

    let node = crate::make_node("ClassMethodDeclaration", &[crate::identifier("m")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "ClassMethodDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::int_literal(1)]),
        "ClassMethodDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::type_reference("Int", &[])]),
        "ClassMethodDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(9)]),
        "ClassMethodDeclaration.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getBody", &[RuntimeValue::Int(1)]),
        "ClassMethodDeclaration.getBody",
    );
    assert!(matches!(
        crate::set_property(&node, "isAsync", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "typeParameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "parameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "addTypeParameter", &[]),
        "ClassMethodDeclaration",
        "addTypeParameter",
    );
    assert!(matches!(
        crate::get_property(&node, "returnType"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
