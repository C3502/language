//! Contract coverage for `InterfaceCallSignature`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

fn parameter(name: &str, type_name: &str) -> RuntimeValue {
    crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern(name, false),
            crate::type_reference(type_name, &[]),
        ],
    )
}

#[test]
fn interface_call_signature_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let type_parameter = crate::make_node("TypeParameter", &[crate::identifier("T")]);
    let parameter = parameter("value", "T");
    let return_type = crate::type_reference("T", &[]);
    let node = factory
        .create(
            "InterfaceCallSignature",
            &[
                RuntimeValue::array(vec![parameter.clone()]),
                return_type.clone(),
                RuntimeValue::array(vec![type_parameter.clone()]),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceCallSignature
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![type_parameter.clone()])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(vec![parameter.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        return_type.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("<T>(value: T): T;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&type_parameter, "setIdentifier", &[crate::identifier("U")]).unwrap();
    crate::call_node(&parameter, "setType", &[crate::type_reference("U", &[])]).unwrap();
    crate::call_node(&return_type, "setTarget", &[crate::identifier("U")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("<U>(value: U): U;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("<T>(value: T): T;".into())
    );
}

#[test]
fn interface_call_signature_defaults_implicit_unknown_and_setters() {
    let bare = crate::make_node("InterfaceCallSignature", &[]);
    assert_runtime_eq!(
        crate::get_property(&bare, "typeParameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "parameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("();".into())
    );

    let implicit = crate::call_node(&bare, "getReturnType", &[]).unwrap();
    assert_eq!(
        implicit.ast_node().unwrap().kind(),
        AstNodeKind::KeywordType
    );
    assert_runtime_eq!(
        crate::call_node(&implicit, "getKind", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(
        crate::call_node(&implicit, "toString", &[]),
        RuntimeValue::String("unknown".into())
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
    assert_runtime_eq!(
        crate::call_node(&bare, "getReturnType", &[]),
        next_return_type
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("(): Int;".into())
    );

    let parameter = parameter("value", "Int");
    let with_parameter = crate::make_node(
        "InterfaceCallSignature",
        &[
            RuntimeValue::array(vec![parameter.clone()]),
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&with_parameter, "parameters"),
        RuntimeValue::array(vec![parameter])
    );
    assert_runtime_eq!(
        crate::call_node(&with_parameter, "toString", &[]),
        RuntimeValue::String("(value: Int);".into())
    );
    let implicit_after = crate::call_node(&with_parameter, "getReturnType", &[]).unwrap();
    assert_eq!(
        implicit_after.ast_node().unwrap().kind(),
        AstNodeKind::KeywordType
    );

    let type_parameter = crate::make_node("TypeParameter", &[crate::identifier("T")]);
    let generic = crate::make_node(
        "InterfaceCallSignature",
        &[
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::array(vec![type_parameter]),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&generic, "toString", &[]),
        RuntimeValue::String("<T>();".into())
    );
}

#[test]
fn interface_call_signature_invalid_usage_traps() {
    for result in [
        crate::make_result(
            "InterfaceCallSignature",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("not-effects".into()),
            ],
        ),
        crate::make_result(
            "InterfaceCallSignature",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("InterfaceCallSignature", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "InterfaceCallSignature",
            &[RuntimeValue::Undefined, crate::int_literal(1)],
        ),
        crate::make_result(
            "InterfaceCallSignature",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::array(vec![crate::identifier("T")]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceCallSignature.create");
    }

    let node = crate::make_node("InterfaceCallSignature", &[]);
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[]),
        "InterfaceCallSignature.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::int_literal(1)]),
        "InterfaceCallSignature.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[RuntimeValue::Undefined]),
        "InterfaceCallSignature.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getReturnType", &[RuntimeValue::Int(1)]),
        "InterfaceCallSignature.getReturnType",
    );
    assert!(matches!(
        crate::set_property(&node, "parameters", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&node, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "setTypeParameters", &[]),
        "InterfaceCallSignature",
        "setTypeParameters",
    );
    assert!(matches!(
        crate::get_property(&node, "returnType"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
