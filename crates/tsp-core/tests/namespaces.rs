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

fn assert_resolve_code(source: &str, code: &str) {
    let diagnostics = resolve_source(source).expect_err("expected name resolution to fail");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
        "expected `{code}`, got {diagnostics:#?}"
    );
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

#[test]
fn resolves_namespace_generic_functions_with_explicit_and_inferred_arguments() {
    resolve_ok(
        r#"
namespace Generic {
  export function identity<T>(value: T): T {
    return value
  }

  export function pair<T, U>(first: T, second: U): [T, U] {
    return [first, second]
  }

  export function bounded<T extends Number>(value: T): T {
    return value
  }
}

const explicit: String = Generic.identity<String>("value")
const inferred: Number = Generic.identity(1)
const paired: [Number, String] = Generic.pair(1, "value")
const bounded: Number = Generic.bounded<Number>(1)
"#,
    );
}

#[test]
fn reports_namespace_generic_call_argument_and_constraint_errors() {
    assert_resolve_code(
        r#"
namespace Generic {
  export function constrained<T extends Number>(value: T): T {
    return value
  }
}

const value: Number = Generic.constrained<String>("value")
"#,
        "type-argument-constraint",
    );
    assert_resolve_code(
        r#"
namespace Generic {
  export function constrained<T extends Number>(value: T): T {
    return value
  }
}

const value = Generic.constrained<Number, Number>(1)
"#,
        "type-argument-count",
    );
    assert_resolve_code(
        r#"
namespace Generic {
  export function constrained<T extends Number>(value: T): T {
    return value
  }
}

const value = Generic.constrained<Number>("value")
"#,
        "argument-type",
    );
}

#[test]
fn selects_the_most_specific_namespace_function_overload() {
    resolve_ok(
        r#"
class Base {}
class Derived extends Base {}

namespace Picker {
  export function select<T>(value: T): T {
    return value
  }

  export function select(value: Base): Number {
    return 1
  }

  export function select(value: Derived): String {
    return "derived"
  }
}

const specific: String = Picker.select(new Derived())
const base: Number = Picker.select(new Base())
const generic: Number = Picker.select<Number>(1)
"#,
    );
}

#[test]
fn merges_namespace_function_overloads_across_declarations() {
    resolve_ok(
        r#"
namespace Converter {
  export function convert(value: Number): String {
    return "number"
  }
}

namespace Converter {
  export function convert(value: String): Number {
    return 1
  }
}

const text: String = Converter.convert(1)
const count: Number = Converter.convert("value")
"#,
    );
}

#[test]
fn supports_typeof_namespace_aliases_and_values() {
    resolve_ok(
        r#"
namespace Models {
  export const version: Number = 1
  export let current: Number = 1

  export function make<T>(value: T): T {
    return value
  }

  export namespace Admin {
    export const name: String = "admin"

    export function id(value: Number): String {
      return "id"
    }
  }
}

type ModelsValue = typeof Models
type AdminValue = typeof Models.Admin

const models: ModelsValue = Models
const direct: typeof Models = Models
const copy: typeof models = direct
const admin: AdminValue = models.Admin

const version: Number = models.version
const made: String = models.make<String>("value")
const inferred: Number = models.make(1)
const adminName: String = admin.name
const adminId: String = admin.id(1)

models.current = 2
"#,
    );

    assert_resolve_code(
        r#"
namespace Models {
  export const version: Number = 1
}

const models: typeof Models = Models
models.version = 2
"#,
        "readonly-assignment",
    );
    assert_resolve_code(
        r#"
namespace Models {}
const models: typeof Models = Models
new models()
"#,
        "not-constructible",
    );
    assert_resolve_code(
        r#"
namespace Models {}
const models: typeof Models = Models
models.missing = 1
"#,
        "namespace-member-missing",
    );
}

#[test]
fn merges_nested_and_dotted_namespaces_with_generic_and_readonly_members() {
    resolve_ok(
        r#"
namespace Network {
  export namespace Http {
    export let attempts: Number = 1
    export const timeout: Number = 5

    export function request<T>(value: T): T {
      return value
    }
  }
}

namespace Network.Http {
  export function ping(): String {
    return "pong"
  }
}

const attempts: Number = Network.Http.attempts
Network.Http.attempts = 2
const timeout: Number = Network.Http.timeout
const requested: String = Network.Http.request<String>("value")
const pinged: String = Network.Http.ping()
const snapshot: typeof Network.Http = Network.Http
"#,
    );

    assert_resolve_code(
        r#"
namespace Network {
  export namespace Http {
    export const timeout: Number = 5
  }
}

Network.Http.timeout = 6
"#,
        "readonly-assignment",
    );
}
