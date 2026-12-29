//! Contract coverage for `NamespaceDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn namespace_create_members_render_clone_and_export_flags() {
    let identifier = crate::identifier("Api");
    let tick = crate::identifier("tick");
    let statement = crate::make_node("ExpressionStatement", std::slice::from_ref(&tick));
    let statements = vec![statement];
    let node = crate::make_node(
        "NamespaceDeclaration",
        &[identifier.clone(), RuntimeValue::array(statements.clone())],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::NamespaceDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "statements"),
        RuntimeValue::array(statements)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("namespace Api { tick; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(&tick, "setName", &[RuntimeValue::String("work".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("namespace Changed { work; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("namespace Api { tick; }".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export namespace Next { work; }".into())
    );
}

#[test]
fn namespace_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("NamespaceDeclaration", &[]),
        crate::make_result(
            "NamespaceDeclaration",
            &[crate::identifier("N"), crate::identifier("not-statements")],
        ),
        crate::make_result(
            "NamespaceDeclaration",
            &[
                crate::identifier("N"),
                RuntimeValue::array(vec![crate::identifier("not-a-statement")]),
            ],
        ),
        crate::make_result("NamespaceDeclaration", &[crate::type_reference("N", &[])]),
        crate::make_result(
            "NamespaceDeclaration",
            &[
                crate::identifier("N"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "NamespaceDeclaration.create");
    }
    let node = crate::make_node("NamespaceDeclaration", &[crate::identifier("N")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "NamespaceDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getIdentifier", &[RuntimeValue::Undefined]),
        "NamespaceDeclaration.getIdentifier",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "items"),
        "NamespaceDeclaration",
        "items",
    );
}
