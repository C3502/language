//! Contract coverage for `TypeDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

fn body() -> RuntimeValue {
    crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::identifier("value")],
        )])],
    )
}

#[test]
fn type_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Alias");
    let body = body();
    let bound = crate::type_reference("Base", &[]);
    let node = crate::make_node(
        "TypeDeclaration",
        &[identifier.clone(), body.clone(), bound.clone()],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::TypeDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBound", &[]), bound.clone());
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Alias: Base { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(&bound, "setTarget", &[crate::identifier("OtherBase")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Changed: OtherBase { return value; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("type Alias: Base { return value; }".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)),
        node.clone()
    );
    let next_body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(1)],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&next_body)),
        node.clone()
    );
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    crate::set_property(&node, "isDefaultExport", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type Next: OtherBase { return 1; }".into())
    );
    crate::call_node(&node, "setBound", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getBound", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type Next { return 1; }".into())
    );
}

#[test]
fn type_declaration_rejects_invalid_factory_and_member_arguments() {
    let valid_body = body();
    for result in [
        crate::make_result("TypeDeclaration", &[]),
        crate::make_result("TypeDeclaration", &[crate::identifier("T")]),
        crate::make_result(
            "TypeDeclaration",
            &[crate::identifier("T"), crate::identifier("not-a-body")],
        ),
        crate::make_result(
            "TypeDeclaration",
            &[
                crate::identifier("T"),
                valid_body.clone(),
                crate::identifier("not-a-type"),
            ],
        ),
        crate::make_result(
            "TypeDeclaration",
            &[
                crate::identifier("T"),
                valid_body.clone(),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "TypeDeclaration.create");
    }
    let node = crate::make_node("TypeDeclaration", &[crate::identifier("T"), valid_body]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "TypeDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("not-a-body")]),
        "TypeDeclaration.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBound", &[crate::int_literal(1)]),
        "TypeDeclaration.setBound",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getType", &[]),
        "TypeDeclaration",
        "getType",
    );
}
