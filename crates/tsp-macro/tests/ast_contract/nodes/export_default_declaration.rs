//! Contract coverage for `ExportDefaultDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn export_default_create_members_render_clone_and_flags() {
    let expression = crate::identifier("answer");
    let node = crate::make_node(
        "ExportDefaultDeclaration",
        std::slice::from_ref(&expression),
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ExportDefaultDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getExpression", &[]),
        expression.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isDefaultExport"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export default answer;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &expression,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export default changed;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("export default answer;".into())
    );

    let replacement = crate::int_literal(42);
    assert_runtime_eq!(
        crate::call_node(&node, "setExpression", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::set_property(&node, "isExported", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&node, "isDefaultExport", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), replacement);
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isDefaultExport"),
        RuntimeValue::Bool(false)
    );
}

#[test]
fn export_default_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("ExportDefaultDeclaration", &[]),
        crate::make_result(
            "ExportDefaultDeclaration",
            &[crate::type_reference("Int", &[])],
        ),
        crate::make_result(
            "ExportDefaultDeclaration",
            &[crate::int_literal(1), RuntimeValue::Undefined],
        ),
    ] {
        crate::assert_invalid(result, "ExportDefaultDeclaration.create");
    }
    let node = crate::make_node("ExportDefaultDeclaration", &[crate::int_literal(1)]);
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[crate::type_reference("Int", &[])]),
        "ExportDefaultDeclaration.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getExpression", &[RuntimeValue::Undefined]),
        "ExportDefaultDeclaration.getExpression",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "expression"),
        "ExportDefaultDeclaration",
        "expression",
    );
}
