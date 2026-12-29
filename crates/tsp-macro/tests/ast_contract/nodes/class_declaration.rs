//! Contract coverage for `ClassDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn class_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Box");
    let type_identifier = crate::identifier("T");
    let type_parameter = crate::make_node("TypeParameter", std::slice::from_ref(&type_identifier));
    let member_identifier = crate::identifier("value");
    let member = crate::make_node(
        "ClassFieldDeclaration",
        &[member_identifier.clone(), crate::type_reference("Int", &[])],
    );
    let annotation = crate::make_node("Annotation", &[crate::identifier("model")]);
    let node = crate::make_node(
        "ClassDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(vec![member.clone()]),
            RuntimeValue::array(vec![type_parameter.clone()]),
            RuntimeValue::array(vec![annotation.clone()]),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ClassDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getExtends", &[]),
        RuntimeValue::Undefined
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
        crate::get_property(&node, "implements"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAbstract"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@model class Box<T> { value: Int; }".into())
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
        RuntimeValue::String("@model class Changed<U> { changed: Int; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("@model class Box<T> { value: Int; }".into())
    );

    let base = crate::type_reference("Base", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setExtends", std::slice::from_ref(&base)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getExtends", &[]), base);
    crate::set_property(&node, "isAbstract", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isAbstract"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "@model export abstract class Changed<U> extends Base { changed: Int; }".into()
        )
    );
    crate::call_node(&node, "setExtends", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getExtends", &[]),
        RuntimeValue::Undefined
    );
}

#[test]
fn class_declaration_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("ClassDeclaration", &[]),
        crate::make_result("ClassDeclaration", &[crate::type_reference("C", &[])]),
        crate::make_result(
            "ClassDeclaration",
            &[crate::identifier("C"), crate::identifier("not-members")],
        ),
        crate::make_result(
            "ClassDeclaration",
            &[
                crate::identifier("C"),
                RuntimeValue::array(vec![crate::identifier("not-a-member")]),
            ],
        ),
        crate::make_result(
            "ClassDeclaration",
            &[
                crate::identifier("C"),
                RuntimeValue::Undefined,
                crate::identifier("not-type-parameters"),
            ],
        ),
        crate::make_result(
            "ClassDeclaration",
            &[
                crate::identifier("C"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-annotations"),
            ],
        ),
        crate::make_result(
            "ClassDeclaration",
            &[
                crate::identifier("C"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "ClassDeclaration.create");
    }
    let node = crate::make_node("ClassDeclaration", &[crate::identifier("C")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "ClassDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setExtends",
            &[crate::identifier_pattern("x", false)],
        ),
        "ClassDeclaration.setExtends",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "extends"),
        "ClassDeclaration",
        "extends",
    );
}
