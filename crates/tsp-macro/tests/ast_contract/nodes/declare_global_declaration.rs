//! Contract coverage for `DeclareGlobalDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn declare_global_create_members_render_and_clone_detach() {
    let tick = crate::identifier("tick");
    let statement = crate::make_node("ExpressionStatement", std::slice::from_ref(&tick));
    let statements = vec![statement];
    let node = crate::make_node(
        "DeclareGlobalDeclaration",
        &[RuntimeValue::array(statements.clone())],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::DeclareGlobalDeclaration
    );
    assert_runtime_eq!(
        crate::get_property(&node, "statements"),
        RuntimeValue::array(statements)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("declare global { tick; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&tick, "setName", &[RuntimeValue::String("work".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("declare global { work; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("declare global { tick; }".into())
    );

    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isDefaultExport"),
        RuntimeValue::Bool(false)
    );
}

#[test]
fn declare_global_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result(
            "DeclareGlobalDeclaration",
            &[RuntimeValue::Undefined, RuntimeValue::Undefined],
        ),
        crate::make_result(
            "DeclareGlobalDeclaration",
            &[crate::identifier("not-statements")],
        ),
        crate::make_result(
            "DeclareGlobalDeclaration",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-statement",
            )])],
        ),
    ] {
        crate::assert_invalid(result, "DeclareGlobalDeclaration.create");
    }
    let node = crate::make_node("DeclareGlobalDeclaration", &[]);
    assert!(matches!(
        crate::set_property(&node, "statements", RuntimeValue::array(vec![])),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getStatements", &[]),
        "DeclareGlobalDeclaration",
        "getStatements",
    );
}
