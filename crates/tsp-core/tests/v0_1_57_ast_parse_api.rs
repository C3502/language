use tsp::ast::*;
use tsp::{expand, parse_syntax};

fn find_class<'a>(source_file: &'a SourceFile, name: &str) -> &'a ClassDeclaration {
    source_file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => Some(class),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected a generated class named `{name}`"))
}

#[test]
fn parses_a_class_declaration_from_a_string() {
    let expanded = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: ClassDeclaration = parseAst("class Parsed { value: Number }", "ClassDeclaration")
  return parsed
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("parseAst must succeed: {diagnostics:?}"));

    let parsed = find_class(&expanded, "Parsed");
    assert!(parsed.members.iter().any(
        |member| matches!(&member.kind, ClassMemberKind::Field(field)
            if field.name.as_identifier().is_some_and(|name| name.name == "value"))
    ));
}

#[test]
fn parses_a_source_file_and_exposes_statement_count() {
    let expanded = expand(
        r#"
import type { ClassDeclaration, SourceFile } from "std/ast"
import { createClassDeclaration, parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed: SourceFile = parseAst("class First {} class Second {}", "SourceFile")
  const count: Number = parsed.statementCount
  return createClassDeclarationFromCount(count)
}

function createClassDeclarationFromCount(count: Number): ClassDeclaration {
  const ignored: Number = count
  return createClassDeclaration("FromCount", [])
}

@Generate
class Original {}
"#,
    )
    .unwrap_or_else(|diagnostics| panic!("source-file parse must succeed: {diagnostics:?}"));

    assert!(find_class(&expanded, "FromCount").members.is_empty());
}

#[test]
fn reports_parse_errors_through_macro_diagnostics() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("class Broken {", "ClassDeclaration")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("invalid parsed syntax must produce a diagnostic");

    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("ast-parse")));
}

#[test]
fn rejects_a_source_that_does_not_match_the_category() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("interface NotAClass {}", "ClassDeclaration")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("category mismatch must produce a diagnostic");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("expected `ClassDeclaration` AST category")));
}

#[test]
fn rejects_an_unknown_ast_category() {
    let diagnostics = expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Generate(_target: ClassDeclaration): ClassDeclaration {
  const parsed = parseAst("class Ignored {}", "NotAnAstCategory")
  return quote { class Replacement {} }
}

@Generate
class Original {}
"#,
    )
    .expect_err("unknown category must produce a diagnostic");

    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("not a supported AST parse category")));
}

#[test]
fn parse_ast_is_declared_by_std_ast() {
    let source = r#"
import { parseAst } from "std/ast"
"#;
    parse_syntax(source).expect("parseAst must be exported by std/ast");
}
