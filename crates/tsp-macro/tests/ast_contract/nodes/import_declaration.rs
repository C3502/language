//! Contract coverage for `ImportDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn import_declaration_create_members_render_and_clone_detach() {
    let specifier_imported = crate::identifier("Read");
    let specifier_local = crate::identifier("Reader");
    let specifier = crate::make_node(
        "ImportSpecifier",
        &[
            specifier_imported.clone(),
            specifier_local.clone(),
            RuntimeValue::Bool(true),
        ],
    );
    let default_import = crate::identifier("Default");
    let node = crate::make_node(
        "ImportDeclaration",
        &[
            RuntimeValue::String("std/math".into()),
            RuntimeValue::array(vec![specifier.clone()]),
            default_import.clone(),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ImportDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getFrom", &[]),
        RuntimeValue::String("std/math".into())
    );
    assert_runtime_eq!(
        crate::get_property(&node, "specifiers"),
        RuntimeValue::array(vec![specifier])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getDefaultImport", &[]),
        default_import.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getNamespaceImport", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import Default, { type Read as Reader } from \"std/math\";".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &default_import,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(
        &specifier_imported,
        "setName",
        &[RuntimeValue::String("Write".into())],
    )
    .unwrap();
    crate::call_node(
        &specifier_local,
        "setName",
        &[RuntimeValue::String("Writer".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import Changed, { type Write as Writer } from \"std/math\";".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("import Default, { type Read as Reader } from \"std/math\";".into())
    );

    let from = crate::call_node(
        &node,
        "setFrom",
        &[RuntimeValue::String("std/regex".into())],
    );
    assert_runtime_eq!(from, node.clone());
    crate::set_property(&node, "isTypeOnly", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&node, "isTypeOnly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "import type Changed, { type Write as Writer } from \"std/regex\";".into()
        )
    );
    crate::assert_invalid(
        crate::call_node(&node, "setNamespaceImport", &[crate::identifier("ns")]),
        "ImportDeclaration.setNamespaceImport",
    );
    crate::call_node(&node, "setDefaultImport", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getDefaultImport", &[]),
        RuntimeValue::Undefined
    );
}

#[test]
fn import_declaration_renders_namespace_side_effect_and_empty_named_forms_and_validates_usage() {
    let namespace = crate::identifier("math");
    let node = crate::make_node(
        "ImportDeclaration",
        &[
            RuntimeValue::String("std/math".into()),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            namespace.clone(),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import * as math from \"std/math\";".into())
    );
    crate::call_node(&node, "setNamespaceImport", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import \"std/math\";".into())
    );

    let empty = crate::make_node(
        "ImportDeclaration",
        &[
            RuntimeValue::String("std/empty".into()),
            RuntimeValue::array(vec![]),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("import {} from \"std/empty\";".into())
    );

    for result in [
        crate::make_result("ImportDeclaration", &[]),
        crate::make_result("ImportDeclaration", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "ImportDeclaration",
            &[
                RuntimeValue::String("m".into()),
                crate::identifier("not-specifiers"),
            ],
        ),
        crate::make_result(
            "ImportDeclaration",
            &[
                RuntimeValue::String("m".into()),
                RuntimeValue::Undefined,
                crate::type_reference("NotAnIdentifier", &[]),
            ],
        ),
        crate::make_result(
            "ImportDeclaration",
            &[
                RuntimeValue::String("m".into()),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::int_literal(1),
            ],
        ),
        crate::make_result(
            "ImportDeclaration",
            &[
                RuntimeValue::String("m".into()),
                RuntimeValue::array(vec![crate::make_node(
                    "ImportSpecifier",
                    &[crate::identifier("x")],
                )]),
                RuntimeValue::Undefined,
                crate::identifier("ns"),
            ],
        ),
        crate::make_result(
            "ImportDeclaration",
            &[
                RuntimeValue::String("m".into()),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "ImportDeclaration.create");
    }
    let invalid = crate::make_node("ImportDeclaration", &[RuntimeValue::String("m".into())]);
    crate::assert_invalid(
        crate::call_node(&invalid, "setFrom", &[RuntimeValue::Int(1)]),
        "ImportDeclaration.setFrom",
    );
    crate::assert_invalid(
        crate::call_node(
            &invalid,
            "setDefaultImport",
            &[crate::type_reference("T", &[])],
        ),
        "ImportDeclaration.setDefaultImport",
    );
    crate::assert_undeclared(
        crate::call_node(&invalid, "getSpecifiers", &[]),
        "ImportDeclaration",
        "getSpecifiers",
    );
}
