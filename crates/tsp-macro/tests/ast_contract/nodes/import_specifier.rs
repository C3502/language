//! Contract coverage for `ImportSpecifier`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn import_specifier_create_members_render_and_clone_detach() {
    let imported = crate::identifier("Read");
    let local = crate::identifier("Reader");
    let node = crate::make_node(
        "ImportSpecifier",
        &[imported.clone(), local.clone(), RuntimeValue::Bool(true)],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ImportSpecifier
    );
    assert_runtime_eq!(crate::call_node(&node, "getImported", &[]), imported);
    assert_runtime_eq!(crate::call_node(&node, "getLocal", &[]), local);
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("type Read as Reader".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_imported = crate::call_node(&node, "getImported", &[]).unwrap();
    crate::call_node(
        &original_imported,
        "setName",
        &[RuntimeValue::String("Write".into())],
    )
    .unwrap();
    let original_local = crate::call_node(&node, "getLocal", &[]).unwrap();
    crate::call_node(
        &original_local,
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
        crate::call_node(&node, "setImported", std::slice::from_ref(&replacement)),
        node.clone()
    );
    crate::call_node(&node, "setLocal", &[]).unwrap();
    crate::set_property(&node, "isTypeOnly", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getImported", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "getLocal", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Stream".into())
    );
}

#[test]
fn import_specifier_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("ImportSpecifier", &[]),
        crate::make_result(
            "ImportSpecifier",
            &[
                crate::identifier("a"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Bool(true),
            ],
        ),
        crate::make_result("ImportSpecifier", &[RuntimeValue::String("a".into())]),
        crate::make_result(
            "ImportSpecifier",
            &[crate::identifier("a"), crate::type_reference("T", &[])],
        ),
        crate::make_result(
            "ImportSpecifier",
            &[
                crate::identifier("a"),
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ImportSpecifier.create");
    }
    let node = crate::make_node("ImportSpecifier", &[crate::identifier("Read")]);
    crate::assert_invalid(
        crate::call_node(&node, "setImported", &[]),
        "ImportSpecifier.setImported",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setLocal",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "ImportSpecifier.setLocal",
    );
    assert!(matches!(
        crate::set_property(&node, "isTypeOnly", RuntimeValue::String("yes".into())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getTypeOnly", &[]),
        "ImportSpecifier",
        "getTypeOnly",
    );
}
