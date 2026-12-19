use tsp::project::{check_modules, ProjectSource};
use tsp::{expand_with_modules, MacroModule};

fn assert_class_names(source_file: &tsp::ast::SourceFile, expected: &[&str]) {
    let names: Vec<String> = source_file
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            tsp::ast::StatementKind::Class(class) => Some(class.name.name.clone()),
            _ => None,
        })
        .collect();
    for name in expected {
        assert!(names.iter().any(|candidate| candidate == name), "{names:?}");
    }
}

#[test]
fn user_macros_resolve_through_named_namespace_and_star_reexports() {
    let source = r#"
import { Rename, All, Rename as StarRename } from "./barrel"

@Rename
class Named {}

@All.Rename
class Namespaced {}

@StarRename
class Starred {}
"#;
    let modules = [
        MacroModule::new("./barrel", "export { Rename } from \"./macros\"\nexport * as All from \"./macros\"\nexport * from \"./macros\""),
        MacroModule::new(
            "./macros",
            r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration } from "std/ast"

export macro Rename(target: ClassDeclaration): ClassDeclaration {
  return ClassDeclaration.create("Renamed", target.members)
}
"#,
        ),
    ];
    let expanded = expand_with_modules(source, &modules).unwrap_or_else(|diagnostics| {
        panic!("expected macro re-exports to resolve: {diagnostics:?}")
    });
    assert_eq!(
        expanded
            .statements
            .iter()
            .filter(|statement| matches!(statement.kind, tsp::ast::StatementKind::Class(_)))
            .count(),
        3
    );
    assert_class_names(&expanded, &["Renamed"]);
}

#[test]
fn function_and_enum_declarations_merge_with_namespaces() {
    let diagnostics = check_modules(&[ProjectSource::new(
        "main.tsp",
        r#"
function factory(): Int { return 1 }
namespace factory {
  export const version: Int = 2
}
const made: Int = factory()
const version: Int = factory.version

enum Color { Red = 0, Blue }
namespace Color {
  export const primary: Color = Color.Red
  export function label(): String { return "color" }
}
const chosen: Color = Color.primary
const label: String = Color.label()
"#,
    )]);
    assert!(
        diagnostics.is_empty(),
        "expected function and enum namespace merging to check: {diagnostics:#?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn independent_ast_factories_build_expected_nodes() {
    let sources = [
        (
            "createInterfaceDeclaration",
            r#"Ast.InterfaceDeclaration.create("Shape")"#,
            "InterfaceDeclaration",
        ),
        (
            "createEnumDeclaration",
            r#"Ast.EnumDeclaration.create("Color")"#,
            "EnumDeclaration",
        ),
        (
            "createTypeAliasDeclaration",
            r#"Ast.createTypeAliasDeclaration("Id")"#,
            "TypeAliasDeclaration",
        ),
        (
            "createNamespaceDeclaration",
            r#"Ast.NamespaceDeclaration.create("Models")"#,
            "NamespaceDeclaration",
        ),
        (
            "createImportDeclaration",
            r#"Ast.ImportDeclaration.create("./other")"#,
            "ImportDeclaration",
        ),
        (
            "createExportDeclaration",
            r#"Ast.ExportDeclaration.create(ClassDeclaration.create("Inner", []))"#,
            "ExportDeclaration",
        ),
    ];

    for (factory, expression, factory_return) in sources {
        let source = format!(
            r#"
import type {{ ClassDeclaration, EnumDeclaration, ExportDeclaration, ImportDeclaration, InterfaceDeclaration, NamespaceDeclaration, TypeAliasDeclaration }} from "std/ast"
import * as Ast from "std/ast"
import {{ createClassDeclaration }} from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {{
  const built = {expression}
  const unused: {factory_return} = built
  return ClassDeclaration.create("Generated", [])
}}

@Generate
class Original {{}}
"#,
            expression = expression,
            factory_return = factory_return,
        );
        expand_with_modules(&source, &[]).unwrap_or_else(|diagnostics| {
            panic!("{factory} should execute in a macro: {diagnostics:?}\n{source}")
        });
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn std_ast_exposes_all_confirmed_node_types_and_factories() {
    let expected_types = [
        "Annotation",
        "ClassDeclaration",
        "EnumDeclaration",
        "ExportDeclaration",
        "FunctionDeclaration",
        "Identifier",
        "ImportDeclaration",
        "InterfaceDeclaration",
        "NamespaceDeclaration",
        "TypeAliasDeclaration",
    ];
    for name in expected_types {
        let source = format!(
            r#"
import type {{ {name} }} from "std/ast"

macro Generate(): void {{}}
"#
        );
        let _ = tsp::parse_syntax(&source)
            .unwrap_or_else(|diagnostics| panic!("{name} should be a known type: {diagnostics:?}"));
    }

    let expected_factories = [
        "createClassDeclaration",
        "createEnumDeclaration",
        "createExportDeclaration",
        "createFunctionDeclaration",
        "createIdentifier",
        "createImportDeclaration",
        "createInterfaceDeclaration",
        "createNamespaceDeclaration",
        "createTypeAliasDeclaration",
    ];
    for name in expected_factories {
        let source = format!(r#"import {{ {name} }} from "std/ast""#);
        tsp::resolve_source(&source)
            .unwrap_or_else(|diagnostics| panic!("{name} should be exported: {diagnostics:?}"));
    }
}
