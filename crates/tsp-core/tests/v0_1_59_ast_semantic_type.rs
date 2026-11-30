use tsp::stdlib::{export, StdExportKind};

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn std_ast_exports_syntax_kind_and_type_as_type_only_identities() {
    for name in ["SyntaxKind", "Type"] {
        let found = export("std/ast", name).unwrap_or_else(|| panic!("missing std/ast.{name}"));
        assert_eq!(found.kind, StdExportKind::Type, "std/ast.{name}");
        assert!(found.has_type(), "std/ast.{name}");
        assert!(!found.has_value(), "std/ast.{name}");
    }

    let result = tsp::check(
        r#"
import type { SyntaxKind, Type } from "std/ast"

let kind: SyntaxKind
let semantic: Type
"#,
    );
    assert!(
        result.diagnostics.iter().all(|diagnostic| {
            !matches!(
                diagnostic.diagnostic.code.as_deref(),
                Some("unknown-std-export" | "unknown-type")
            )
        }),
        "{:?}",
        result.diagnostics
    );
}

#[test]
fn type_checker_queries_return_semantic_type_values() {
    let expanded = tsp::expand(
        r#"
import type { ClassDeclaration, Type } from "std/ast"
import { useMacroContext } from "std/ast"

function acceptType(value: Type): void {}

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const declarationType: Type = checker.getTypeOf(target)
  const nameType: Type = checker.getTypeOfName("Inspect")
  acceptType(declarationType)
  acceptType(nameType)
  return target
}

@Inspect
class Demo {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)));

    assert!(expanded.statements.iter().any(|statement| {
        matches!(
            &statement.kind,
            tsp::ast::StatementKind::Class(declaration) if declaration.name.name == "Demo"
        )
    }));
}

#[test]
fn semantic_type_does_not_match_type_node_parameters() {
    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration, Type, TypeNode } from "std/ast"
import { useMacroContext } from "std/ast"

function acceptSyntax(value: TypeNode): void {}

macro Inspect(target: ClassDeclaration): ClassDeclaration {
  const checker = useMacroContext().getTypeChecker()
  const semantic: Type = checker.getTypeOf(target)
  acceptSyntax(semantic)
  return target
}

@Inspect
class Demo {}
"#,
    )
    .expect_err("semantic Type must not be accepted as TypeNode syntax");

    let messages = messages(&diagnostics);
    assert!(
        messages.contains("expects TypeNode, got Type"),
        "{messages}"
    );
}

#[test]
fn parse_ast_rejects_type_as_a_syntax_category() {
    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro ParseType(target: ClassDeclaration): ClassDeclaration {
  parseAst("Number", "Type")
  return target
}

@ParseType
class Demo {}
"#,
    )
    .expect_err("semantic Type must not be a parseAst category");

    let messages = messages(&diagnostics);
    assert!(
        messages.contains("`Type` is not a supported AST parse category"),
        "{messages}"
    );
}

#[test]
fn semantic_type_is_not_an_ast_macro_target() {
    let diagnostics = tsp::expand(
        r#"
import type { Type } from "std/ast"

macro KeepType(target: Type): Type {
  return target
}

@KeepType
class Demo {}
"#,
    )
    .expect_err("semantic Type must not be an AST macro target");

    let messages = messages(&diagnostics);
    assert!(
        messages.contains("first macro parameter must be a std/ast AST node type"),
        "{messages}"
    );
}
