//! Contract coverage for declaration export flags and readonly views.

use tsp_macro::RuntimeValue;
use tsp_sema::SemanticModel;

fn declaration_nodes() -> Vec<(&'static str, RuntimeValue)> {
    let identifier = |name| crate::identifier(name);
    let block = || crate::make_node("BlockStatement", &[]);
    vec![
        (
            "ClassDeclaration",
            crate::make_node("ClassDeclaration", &[identifier("Box")]),
        ),
        (
            "InterfaceDeclaration",
            crate::make_node("InterfaceDeclaration", &[identifier("Shape")]),
        ),
        (
            "EnumDeclaration",
            crate::make_node("EnumDeclaration", &[identifier("Color")]),
        ),
        (
            "FunctionDeclaration",
            crate::make_node("FunctionDeclaration", &[identifier("run")]),
        ),
        (
            "MacroDeclaration",
            crate::make_node("MacroDeclaration", &[identifier("expand")]),
        ),
        (
            "NamespaceDeclaration",
            crate::make_node("NamespaceDeclaration", &[identifier("Tools")]),
        ),
        (
            "AnnotationDeclaration",
            crate::make_node("AnnotationDeclaration", &[identifier("Marker")]),
        ),
        (
            "TypeDeclaration",
            crate::make_node("TypeDeclaration", &[identifier("Computed"), block()]),
        ),
        (
            "DeclareGlobalDeclaration",
            crate::make_node("DeclareGlobalDeclaration", &[]),
        ),
        (
            "ImportDeclaration",
            crate::make_node(
                "ImportDeclaration",
                &[RuntimeValue::String("./dependency".into())],
            ),
        ),
        (
            "ExportDeclaration",
            crate::make_node("ExportDeclaration", &[]),
        ),
        (
            "ExportDefaultDeclaration",
            crate::make_node("ExportDefaultDeclaration", &[identifier("defaultValue")]),
        ),
    ]
}

#[test]
fn every_concrete_declaration_exposes_writable_export_flags() {
    for (kind, declaration) in declaration_nodes() {
        let exported = crate::get_property(&declaration, "isExported").unwrap();
        let default_export = crate::get_property(&declaration, "isDefaultExport").unwrap();
        assert!(
            matches!(exported, RuntimeValue::Bool(_)),
            "{kind}.isExported: {exported:?}"
        );
        assert!(
            matches!(default_export, RuntimeValue::Bool(_)),
            "{kind}.isDefaultExport: {default_export:?}"
        );

        for (property, value, expected) in [
            (
                "isExported",
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(true),
            ),
            (
                "isDefaultExport",
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(true),
            ),
            (
                "isExported",
                RuntimeValue::Bool(false),
                RuntimeValue::Bool(false),
            ),
            (
                "isDefaultExport",
                RuntimeValue::Bool(false),
                RuntimeValue::Bool(false),
            ),
        ] {
            crate::set_property(&declaration, property, value).unwrap();
            assert_runtime_eq!(crate::get_property(&declaration, property), expected);
        }

        let before = crate::get_property(&declaration, "isExported").unwrap();
        let operation = format!("{kind}.isExported");
        match crate::set_property(
            &declaration,
            "isExported",
            RuntimeValue::String("yes".into()),
        ) {
            Err(tsp_macro::macro_ast::AstError::InvalidAstOperation {
                operation: actual, ..
            }) => assert_eq!(actual, operation, "{kind}"),
            other => panic!("{kind}.isExported accepted a non-Boolean: {other:?}"),
        }
        assert_runtime_eq!(crate::get_property(&declaration, "isExported"), before);
    }
}

#[test]
fn declaration_flags_follow_writable_and_readonly_contract_views() {
    let source = r#"
import { Declaration, ReadonlyDeclaration } from "std/ast"

function writeFlags(declaration: Declaration): Boolean {
  declaration.isExported = true
  declaration.isDefaultExport = false
  return declaration.isExported && !declaration.isDefaultExport
}

function writeReadonly(declaration: ReadonlyDeclaration): Boolean {
  declaration.isExported = true
  return declaration.isExported
}
"#;
    let model = SemanticModel::analyze_file("/declaration-flags.tsp", source);
    let diagnostics = model.diagnostics();
    let readonly_errors: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E3046"))
        .collect();
    assert_eq!(readonly_errors.len(), 1, "{:#?}", diagnostics);
    assert_eq!(
        readonly_errors[0].severity,
        tsp_diagnostics::Severity::Error
    );
}
