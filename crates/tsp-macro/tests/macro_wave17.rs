use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_macro::{expand_file_with_target, ExpandedModel};
use tsp_sema::{ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget};

const HOST: CompilationTarget = CompilationTarget {
    platform: PlatformTarget::MacOS,
    architecture: ArchitectureTarget::X64,
    evaluation: EvaluationPhase::Runtime,
};

fn expand(source: &str) -> ExpandedModel {
    expand_file_with_target("main.tsp", source, HOST)
}

fn expanded_file<'a>(expanded: &'a ExpandedModel, path: &str) -> &'a str {
    expanded
        .model
        .sources()
        .files()
        .iter()
        .find(|file| file.path() == path)
        .expect("expanded source")
        .text()
}

fn assert_clean(expanded: &ExpandedModel) {
    assert!(
        !expanded.has_errors(),
        "unexpected errors: {:#?}",
        expanded.all_diagnostics()
    );
}

fn temporary_directory() -> TemporaryDirectory {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("tsp-ir-wave17-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).expect("create temporary test directory");
    TemporaryDirectory(path)
}

struct TemporaryDirectory(PathBuf);

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl TemporaryDirectory {
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

fn assert_contains(source: &str, expected: &str) {
    assert!(
        source.contains(expected),
        "expected {expected:?} in:\n{source}"
    );
}

#[test]
fn canonical_block_separates_arrow_initializer_from_following_statement() {
    let expanded = expand(
        r#"
import { BlockStatement, FunctionDeclaration, Identifier, ReturnStatement } from "std/ast"

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const stmt = body.statements[1] as ReturnStatement
  stmt.setValue(Identifier.create("value"))
  return fn
}

@rewrite
function run(value: Int): Int {
  const f = (): Int => { return value }
  return f()
}
"#,
    );

    assert_clean(&expanded);
    assert_contains(
        expanded_file(&expanded, "main.tsp"),
        "const f = (): Int => { return value }\nreturn value;",
    );
}

#[test]
fn arrow_tail_expression_keeps_semicolon_state_after_child_edit() {
    let expanded = expand(
        r#"
import {
  ArrowFunctionExpression,
  BlockStatement,
  ExpressionStatement,
  FunctionDeclaration,
  Identifier,
  VariableStatement
} from "std/ast"

macro rewrite(fn: FunctionDeclaration): FunctionDeclaration {
  const body = fn.getBody() as BlockStatement
  const variable = body.statements[0] as VariableStatement
  const arrow = variable.getInitializer() as ArrowFunctionExpression
  const arrowBody = arrow.getBody() as BlockStatement
  const stmt = arrowBody.statements[0] as ExpressionStatement
  stmt.setExpression(Identifier.create("next"))
  return fn
}

@rewrite
function run(value: Int, next: Int): Int {
  const f = (): Int => { value }
  return f()
}
"#,
    );

    assert_clean(&expanded);
    let source = expanded_file(&expanded, "main.tsp");
    assert_contains(source, "(): Int => { next }");
    assert!(!source.contains("next; }"), "{source}");
}

#[test]
fn source_backed_default_interface_members_survive_child_edits() {
    let directory = temporary_directory();
    let macro_path = directory.join("macros.tsp");
    let main_path = directory.join("main.d.tsp");
    fs::write(
        &macro_path,
        r#"
import {
  Identifier,
  InterfaceDeclaration,
  InterfaceGetterDeclaration,
  InterfaceMethodDeclaration,
  InterfaceSetterDeclaration
} from "std/ast"

export macro rename(value: InterfaceDeclaration): InterfaceDeclaration {
  const method = value.members[0] as InterfaceMethodDeclaration
  const getter = value.members[1] as InterfaceGetterDeclaration
  const setter = value.members[2] as InterfaceSetterDeclaration
  method.setIdentifier(Identifier.create("renamed"))
  getter.setIdentifier(Identifier.create("readProperty"))
  setter.setIdentifier(Identifier.create("writeProperty"))
  return value
}
"#,
    )
    .expect("write macro module");
    let main_source = r#"
import { rename } from "./macros"

@rename
export interface I {
  default m(): Int { return 1 }
  default get p(): Int { return 1 }
  default set s(value: Int) {}
}
"#;
    fs::write(&main_path, main_source).expect("write declaration module");

    let path = main_path.to_string_lossy();
    let expanded = expand_file_with_target(&path, main_source, HOST);

    assert_clean(&expanded);
    let source = expanded_file(&expanded, &path);
    assert_contains(source, "default renamed():");
    assert_contains(source, "default get readProperty():");
    assert_contains(source, "default set writeProperty(value: Int)");
    assert!(Path::new(&main_path).exists());
}
