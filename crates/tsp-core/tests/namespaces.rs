use tsp::ast::*;
use tsp::{parse, resolve_source};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

#[test]
fn parses_nested_and_dotted_namespaces() {
    let source_file = parse_ok(
        r#"
export namespace Geometry {
  export class Circle {
    constructor(public radius: Number) {}
  }

  export namespace Http {
    export class Config {}
  }
}

namespace Network.Http {
  export function request(): Promise<Response> {
    return fetch()
  }
}
"#,
    );

    let StatementKind::Export(export) = &source_file.statements[0].kind else {
        panic!("expected an exported namespace");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::Namespace(geometry) = &declaration.kind else {
        panic!("expected a namespace");
    };
    assert_eq!(geometry.name.segments.len(), 1);
    assert_eq!(geometry.body.len(), 2);

    let StatementKind::Namespace(http) = &source_file.statements[1].kind else {
        panic!("expected a dotted namespace");
    };
    assert_eq!(
        http.name
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>(),
        ["Network", "Http"]
    );
}

#[test]
fn parses_declare_global_and_namespace_merged_types() {
    let source_file = parse_ok(
        r#"
declare global {
  interface Number {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}

class HttpClient {
  constructor(config: HttpClient.Config) {}
}

namespace HttpClient {
  export class Config {
    timeout: Number = 5000
  }
}

const client = HttpClient(HttpClient.Config())
"#,
    );

    assert!(matches!(
        source_file.statements[0].kind,
        StatementKind::DeclareGlobal(_)
    ));

    let StatementKind::Class(class) = &source_file.statements[1].kind else {
        panic!("expected a class");
    };
    let ClassMemberKind::Constructor(constructor) = &class.members[0].kind else {
        panic!("expected a constructor");
    };
    assert!(matches!(
        constructor.parameters[0]
            .type_node
            .as_ref()
            .map(|node| &node.kind),
        Some(TypeNodeKind::Qualified { .. })
    ));
}

#[test]
fn parses_module_edge_syntax() {
    let source_file = parse_ok(
        r#"
import type { Account } from "./account"
import * as Models from "./models"
export * from "./all"
export * as Names from "./names"
export type * from "./types"
export type * as TypeNames from "./types"
export { type Account }
export default async function load(): Promise<void> {
  await import("./runtime")
}
"#,
    );

    assert!(matches!(
        source_file.statements[0].kind,
        StatementKind::Import(_)
    ));
    assert!(matches!(
        source_file.statements[6].kind,
        StatementKind::Export(_)
    ));

    let StatementKind::Export(export) = &source_file.statements[7].kind else {
        panic!("expected the default export");
    };
    assert!(matches!(export.kind, ExportKind::DefaultDeclaration(_)));
}

#[test]
fn parses_annotated_conditional_imports() {
    let source_file = parse_ok(
        r#"
import { Architecture, Evaluation, Platform } from "std/ast"
import { ArchitectureTarget, EvaluationTarget, PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
import { openFile } from "./native/windows"

@Architecture(ArchitectureTarget.X64)
@Evaluation(EvaluationTarget.CompileTime)
function calculate(): Number {
  return 100
}
"#,
    );

    let StatementKind::Import(import) = &source_file.statements[2].kind else {
        panic!("expected an import");
    };
    assert_eq!(import.annotations.len(), 1);

    let StatementKind::Function(function) = &source_file.statements[3].kind else {
        panic!("expected a function");
    };
    assert_eq!(function.annotations.len(), 2);
}

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn resolve_messages(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[test]
fn resolves_qualified_namespace_values_and_visibility() {
    resolve_ok(
        r#"
namespace Models {
  export class User {}
  export const version = 1
  export namespace Admin {
    export class Role {}
  }
}

namespace Models {
  export const extra = 2
}

new Models.User()
const version = Models.version
const extra = Models.extra
const role = new Models.Admin.Role()

namespace Local {
  class Hidden {}
  export const value = new Hidden()
}
"#,
    );

    let messages = resolve_messages(
        r#"
namespace Models {
  class Hidden {}
}

new Models.Hidden()
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("namespace member `Models.Hidden` is not exported")));

    let messages = resolve_messages(
        r#"
namespace Models {}
const value = Models.Missing
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("namespace `Models` has no member `Missing`")));

    let messages = resolve_messages(
        r#"
namespace Models {
  class Hidden {}
}

type Hidden = Models.Hidden
"#,
    );
    assert!(messages
        .iter()
        .any(|message| message.contains("namespace member `Models.Hidden` is not exported")));
}
