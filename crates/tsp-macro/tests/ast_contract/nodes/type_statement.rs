//! Contract coverage for `TypeStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_type_statements() {
    let name = crate::identifier("Alias");
    let ty = crate::type_reference("Int", &[]);
    let node = crate::make_node("TypeStatement", &[name.clone(), ty.clone()]);
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::TypeStatement);
    assert_runtime_eq!(crate::call_node(&node, "getIdentifier", &[]), name);
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), ty);
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "typeParameters"),
        RuntimeValue::array(Vec::new())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Alias = Int;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_type = crate::call_node(&node, "getType", &[]).unwrap();
    let target = crate::call_node(&original_type, "getTarget", &[]).unwrap();
    crate::call_node(&target, "setName", &[RuntimeValue::String("String".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Alias = String;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("type Alias = Int;".into())
    );

    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", &[crate::identifier("Result")]),
        node.clone()
    );
    crate::call_node(&node, "setType", &[crate::type_reference("Boolean", &[])]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type Result = Boolean;".into())
    );
}

#[test]
fn type_statement_rejects_invalid_values_and_readonly_writes() {
    let node = crate::make_node(
        "TypeStatement",
        &[crate::identifier("A"), crate::type_reference("Int", &[])],
    );
    for result in [
        crate::make_result(
            "TypeStatement",
            &[
                crate::type_reference("Int", &[]),
                crate::type_reference("Int", &[]),
            ],
        ),
        crate::make_result(
            "TypeStatement",
            &[crate::identifier("A"), crate::identifier("not-a-type")],
        ),
        crate::make_result("TypeStatement", &[crate::identifier("A")]),
    ] {
        crate::assert_invalid(result, "TypeStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[crate::type_reference("Int", &[])]),
        "TypeStatement.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setType", &[crate::identifier("x")]),
        "TypeStatement.setType",
    );
    assert!(matches!(
        crate::set_property(&node, "typeParameters", RuntimeValue::array(Vec::new())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::set_property(&node, "isExported", RuntimeValue::String("yes".into())),
        "TypeStatement.isExported",
    );
    crate::assert_undeclared(crate::get_property(&node, "name"), "TypeStatement", "name");
}
