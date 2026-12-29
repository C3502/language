//! Contract coverage for `InterfaceDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn interface_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Readable");
    let type_identifier = crate::identifier("T");
    let type_parameter = crate::make_node("TypeParameter", std::slice::from_ref(&type_identifier));
    let member_identifier = crate::identifier("value");
    let member = crate::make_node(
        "InterfaceFieldDeclaration",
        &[member_identifier.clone(), crate::type_reference("Int", &[])],
    );
    let annotation = crate::make_node("Annotation", &[crate::identifier("sealed")]);
    let node = crate::make_node(
        "InterfaceDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(vec![member.clone()]),
            RuntimeValue::array(vec![type_parameter.clone()]),
            RuntimeValue::array(vec![annotation.clone()]),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::InterfaceDeclaration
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
        crate::get_property(&node, "extends"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed interface Readable<T> { value: Int; }".into())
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
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed interface Changed<U> { changed: Int; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("@sealed interface Readable<T> { value: Int; }".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isDefaultExport", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@sealed export interface Next<U> { changed: Int; }".into())
    );
}

#[test]
fn interface_declaration_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("InterfaceDeclaration", &[]),
        crate::make_result("InterfaceDeclaration", &[crate::type_reference("I", &[])]),
        crate::make_result(
            "InterfaceDeclaration",
            &[crate::identifier("I"), crate::identifier("not-members")],
        ),
        crate::make_result(
            "InterfaceDeclaration",
            &[
                crate::identifier("I"),
                RuntimeValue::array(vec![crate::identifier("not-a-member")]),
            ],
        ),
        crate::make_result(
            "InterfaceDeclaration",
            &[
                crate::identifier("I"),
                RuntimeValue::Undefined,
                crate::identifier("not-type-parameters"),
            ],
        ),
        crate::make_result(
            "InterfaceDeclaration",
            &[
                crate::identifier("I"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-annotations"),
            ],
        ),
        crate::make_result(
            "InterfaceDeclaration",
            &[
                crate::identifier("I"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "InterfaceDeclaration.create");
    }
    let node = crate::make_node("InterfaceDeclaration", &[crate::identifier("I")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "InterfaceDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Undefined]),
        "InterfaceDeclaration.getIdentifier",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "heritage"),
        "InterfaceDeclaration",
        "heritage",
    );
}
