//! Contract coverage for `EnumDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

fn tagged_member(identifier: RuntimeValue) -> RuntimeValue {
    let parameter = crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern("payload", false),
            crate::type_reference("Int", &[]),
        ],
    );
    crate::make_node(
        "EnumMember",
        &[identifier, RuntimeValue::array(vec![parameter])],
    )
}

#[test]
fn enum_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Result");
    let type_identifier = crate::identifier("T");
    let type_parameter = crate::make_node("TypeParameter", std::slice::from_ref(&type_identifier));
    let member_identifier = crate::identifier("Ok");
    let member = tagged_member(member_identifier.clone());
    let annotation = crate::make_node("Annotation", &[crate::identifier("derive")]);
    let node = crate::make_node(
        "EnumDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(vec![member.clone()]),
            RuntimeValue::array(vec![type_parameter.clone()]),
            RuntimeValue::array(vec![annotation.clone()]),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::EnumDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "members"),
        RuntimeValue::array(vec![member])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![type_parameter])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![annotation])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isTagged"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@derive enum Result<T> { Ok(payload: Int) }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(
        &type_identifier,
        "setName",
        &[RuntimeValue::String("U".into())],
    )
    .unwrap();
    crate::call_node(
        &member_identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@derive enum Changed<U> { Changed(payload: Int) }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("@derive enum Result<T> { Ok(payload: Int) }".into())
    );

    crate::set_property(&node, "isTagged", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isTagged"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@derive export enum Changed<U> { Changed(payload: Int) }".into())
    );
    let replacement = crate::identifier("Next");
    crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getIdentifier", &[]), replacement);
}

#[test]
fn enum_declaration_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("EnumDeclaration", &[]),
        crate::make_result("EnumDeclaration", &[crate::type_reference("E", &[])]),
        crate::make_result(
            "EnumDeclaration",
            &[crate::identifier("E"), crate::identifier("not-members")],
        ),
        crate::make_result(
            "EnumDeclaration",
            &[
                crate::identifier("E"),
                RuntimeValue::array(vec![crate::identifier("not-a-member")]),
            ],
        ),
        crate::make_result(
            "EnumDeclaration",
            &[
                crate::identifier("E"),
                RuntimeValue::Undefined,
                crate::identifier("not-type-parameters"),
            ],
        ),
        crate::make_result(
            "EnumDeclaration",
            &[
                crate::identifier("E"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-annotations"),
            ],
        ),
        crate::make_result(
            "EnumDeclaration",
            &[
                crate::identifier("E"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "EnumDeclaration.create");
    }
    let node = crate::make_node("EnumDeclaration", &[crate::identifier("E")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "EnumDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Undefined]),
        "EnumDeclaration.getIdentifier",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "body"),
        "EnumDeclaration",
        "body",
    );
}
