//! Contract coverage for `ExportSpecifier`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn export_specifier_create_members_render_and_clone_detach() {
    let local = crate::identifier("Read");
    let exported = crate::identifier("Reader");
    let node = crate::make_node(
        "ExportSpecifier",
        &[local.clone(), exported.clone(), RuntimeValue::Bool(true)],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ExportSpecifier
    );
    assert_runtime_eq!(crate::call_node(&node, "getLocal", &[]), local);
    assert_runtime_eq!(
        crate::call_node(&node, "getExported", &[]),
        exported.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Read as Reader".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_local = crate::call_node(&node, "getLocal", &[]).unwrap();
    crate::call_node(
        &original_local,
        "setName",
        &[RuntimeValue::String("Write".into())],
    )
    .unwrap();
    crate::call_node(
        &exported,
        "setName",
        &[RuntimeValue::String("Writer".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Write as Writer".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("type Read as Reader".into())
    );

    let replacement = crate::identifier("Stream");
    assert_runtime_eq!(
        crate::call_node(&node, "setLocal", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::call_node(&node, "setExported", &[RuntimeValue::Undefined]).unwrap();
    crate::set_property(&node, "isTypeOnly", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getLocal", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "getExported", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Stream".into())
    );
}

#[test]
fn export_specifier_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("ExportSpecifier", &[]),
        crate::make_result(
            "ExportSpecifier",
            &[
                crate::identifier("a"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Bool(true),
            ],
        ),
        crate::make_result("ExportSpecifier", &[RuntimeValue::String("a".into())]),
        crate::make_result(
            "ExportSpecifier",
            &[crate::identifier("a"), crate::int_literal(1)],
        ),
        crate::make_result(
            "ExportSpecifier",
            &[
                crate::identifier("a"),
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ExportSpecifier.create");
    }
    let node = crate::make_node("ExportSpecifier", &[crate::identifier("Read")]);
    crate::assert_invalid(
        crate::call_node(&node, "setLocal", &[]),
        "ExportSpecifier.setLocal",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setExported",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "ExportSpecifier.setExported",
    );
    assert!(matches!(
        crate::set_property(&node, "isTypeOnly", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::get_property(&node, "local"),
        "ExportSpecifier",
        "local",
    );
}
