//! Contract coverage for `ExportDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn export_declaration_create_members_render_and_clone_detach() {
    let local = crate::identifier("Read");
    let exported = crate::identifier("Reader");
    let specifier = crate::make_node(
        "ExportSpecifier",
        &[local.clone(), exported.clone(), RuntimeValue::Bool(true)],
    );
    let node = crate::make_node(
        "ExportDeclaration",
        &[
            RuntimeValue::array(vec![specifier.clone()]),
            RuntimeValue::Bool(true),
            RuntimeValue::Bool(false),
            RuntimeValue::String("std/math".into()),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ExportDeclaration
    );
    assert_runtime_eq!(
        crate::get_property(&node, "specifiers"),
        RuntimeValue::array(vec![specifier])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAllExport"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getFrom", &[]),
        RuntimeValue::String("std/math".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getNamespaceExport", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isDefaultExport"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type { type Read as Reader } from \"std/math\";".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&local, "setName", &[RuntimeValue::String("Write".into())]).unwrap();
    crate::call_node(
        &exported,
        "setName",
        &[RuntimeValue::String("Writer".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type { type Write as Writer } from \"std/math\";".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("export type { type Read as Reader } from \"std/math\";".into())
    );

    let from = crate::call_node(
        &node,
        "setFrom",
        &[RuntimeValue::String("std/regex".into())],
    );
    assert_runtime_eq!(from, node.clone());
    crate::call_node(&node, "setFrom", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getFrom", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type { type Write as Writer };".into())
    );
}

#[test]
fn export_declaration_supports_wildcard_namespace_and_flags() {
    let namespace = crate::identifier("All");
    let node = crate::make_node(
        "ExportDeclaration",
        &[
            RuntimeValue::array(vec![]),
            RuntimeValue::Bool(true),
            RuntimeValue::Bool(true),
            RuntimeValue::String("std/math".into()),
            namespace.clone(),
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAllExport"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getNamespaceExport", &[]),
        namespace
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export type * as All from \"std/math\";".into())
    );
    crate::set_property(&node, "isTypeOnly", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&node, "isDefaultExport", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isDefaultExport"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(false)
    );
    crate::call_node(&node, "setNamespaceExport", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getNamespaceExport", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export * from \"std/math\";".into())
    );
}

#[test]
fn export_declaration_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result(
            "ExportDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("ExportDeclaration", &[crate::identifier("not-specifiers")]),
        crate::make_result(
            "ExportDeclaration",
            &[RuntimeValue::Undefined, RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "ExportDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
        crate::make_result(
            "ExportDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
        crate::make_result(
            "ExportDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::type_reference("NotAnIdentifier", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ExportDeclaration.create");
    }
    let node = crate::make_node("ExportDeclaration", &[]);
    crate::assert_invalid(
        crate::call_node(&node, "setFrom", &[RuntimeValue::Int(1)]),
        "ExportDeclaration.setFrom",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setNamespaceExport",
            &[crate::type_reference("T", &[])],
        ),
        "ExportDeclaration.setNamespaceExport",
    );
    assert!(matches!(
        crate::set_property(&node, "isAllExport", RuntimeValue::String("yes".into())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getSpecifiers", &[]),
        "ExportDeclaration",
        "getSpecifiers",
    );
}
