use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase, ProjectCheckDiagnostic};

fn check(files: &[(&str, &str)]) -> Vec<ProjectCheckDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
}

fn codes(diagnostics: &[ProjectCheckDiagnostic]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            diagnostic
                .diagnostic
                .code
                .clone()
                .unwrap_or_else(|| diagnostic.phase.fallback_code().to_owned())
        })
        .collect()
}

fn assert_code(diagnostics: &[ProjectCheckDiagnostic], code: &str) {
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some(code)),
        "expected `{code}`, got {diagnostics:#?}"
    );
}

#[test]
fn links_named_imports_to_exported_types_and_signatures() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
export function make(value: Number): String {
  return "ok"
}
export class Box {
  value: Number = 1
}
export interface User {
  name: String
}
export type Id = Number
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { count, make, Box, type User, type Id } from "./lib"
const badCount: String = count
const badArg: String = make("wrong")
const badResult: Number = make(1)
const badBox: Box = 1
const badUser: User = 1
const badAlias: Id = "wrong"
"#,
        ),
    ]);
    let codes = codes(&diagnostics);
    assert!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.diagnostic.code.as_deref()
                == Some("initializer-type-mismatch"))
            .count()
            >= 5,
        "{diagnostics:#?}"
    );
    assert_code(&diagnostics, "argument-type");
    assert!(
        !codes
            .iter()
            .any(|code| code == "unknown-name" || code == "unknown-type"),
        "{diagnostics:#?}"
    );
}

#[test]
fn type_only_named_imports_do_not_create_runtime_bindings() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export class Box {}
export interface User {
  name: String
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import type { Box, User } from "./lib"
const user: User = 1
const box: Box = 1
const value = Box
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
    assert_code(&diagnostics, "type-only-import-value");
}

#[test]
fn namespace_imports_keep_member_types_arguments_and_readonly_writes() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
export let current: Number = 1
export function make(value: Number): String {
  return "ok"
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import * as lib from "./lib"
const badCount: String = lib.count
const badArg: String = lib.make("wrong")
const badResult: Number = lib.make(1)
lib.count = 2
lib.current = 3
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
    assert_code(&diagnostics, "argument-type");
    assert!(
        diagnostics
            .iter()
            .filter(
                |diagnostic| diagnostic.diagnostic.code.as_deref() == Some("readonly-assignment")
            )
            .count()
            >= 2,
        "{diagnostics:#?}"
    );
}

#[test]
fn linked_namespace_imports_keep_compiler_namespace_mutability() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export namespace Models {
  export let current: Number = 1
  export const version: Number = 1

  export namespace Admin {
    export let attempts: Number = 1
    export const timeout: Number = 5
  }
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { Models } from "./lib"
Models.current = 2
Models.version = 2
Models.Admin.attempts = 2
Models.Admin.timeout = 6
"#,
        ),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(
                |diagnostic| diagnostic.diagnostic.code.as_deref() == Some("readonly-assignment")
            )
            .count(),
        2,
        "{diagnostics:#?}"
    );
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-name" || code == "namespace-member-missing"),
        "{diagnostics:#?}"
    );

    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export namespace Models {
  export let current: Number = 1

  export namespace Admin {
    export let attempts: Number = 1
  }
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import * as lib from "./lib"
lib.Models.current = 2
lib.Models.Admin.attempts = 2
"#,
        ),
    ]);
    assert!(
        diagnostics
            .iter()
            .filter(
                |diagnostic| diagnostic.diagnostic.code.as_deref() == Some("readonly-assignment")
            )
            .count()
            >= 2,
        "{diagnostics:#?}"
    );
}

#[test]
fn imported_qualified_classes_keep_module_nominal_identity() {
    let diagnostics = check(&[
        ("src/a.tsp", "export class Item {}"),
        ("src/b.tsp", "export class Item {}"),
        (
            "src/main.tsp",
            r#"
import type { Item as AItem } from "./a"
import { Item as BItem } from "./b"
const bad: AItem = new BItem()
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
}

#[test]
fn imported_namespace_qualified_classes_keep_module_nominal_identity() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
export class A {}
export namespace A {
  export class Item {}
}
"#,
        ),
        (
            "src/b.tsp",
            r#"
export class B {}
export namespace B {
  export class Item {}
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { A } from "./a"
import { B } from "./b"
const bad: A.Item = new B.Item()
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
}

#[test]
fn default_imports_keep_their_function_signatures() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export default function make(value: Number): String {
  return "ok"
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import make from "./lib"
const badArg: String = make("wrong")
const badResult: Number = make(1)
"#,
        ),
    ]);
    assert_code(&diagnostics, "argument-type");
    assert_code(&diagnostics, "initializer-type-mismatch");
}

#[test]
fn imported_function_signatures_use_exported_nominal_types() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export class Item {
  value: Number = 1
}
export function makeItem(): Item {
  return new Item()
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { Item, makeItem } from "./lib"
const item: Item = makeItem()
const bad: Number = makeItem()
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-type" || code == "unknown-name"),
        "{diagnostics:#?}"
    );
}

#[test]
fn imported_class_namespace_merge_supports_associated_types() {
    let diagnostics = check(&[
        (
            "src/http.tsp",
            r#"
export class HttpClient {
  constructor(config: HttpClient.Config) {}
}

export namespace HttpClient {
  export class Config {
    timeout: Number = 5000
  }

  export function create(): String {
    return "created"
  }
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { HttpClient } from "./http"
const config: HttpClient.Config = new HttpClient.Config()
const client = new HttpClient(config)
const created: String = HttpClient.create()
const bad: Number = new HttpClient.Config(1)
"#,
        ),
    ]);
    assert_code(&diagnostics, "argument-count");
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-type" || code == "namespace-member-missing"),
        "{diagnostics:#?}"
    );
}

#[test]
fn reexport_barrels_preserve_linked_types_signatures_and_namespaces() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const value: Number = 1
export function make(value: Number): String {
  return "ok"
}
export class Box {}
export interface User {
  name: String
}
"#,
        ),
        (
            "src/models.tsp",
            r#"
export class Model {
  value: Number = 1
}
"#,
        ),
        (
            "src/extra.tsp",
            r#"
export const extraCount: Number = 2
"#,
        ),
        (
            "src/barrel.tsp",
            r#"
export { value, make, Box } from "./lib"
export type { User } from "./lib"
export * as Models from "./models"
export * from "./extra"
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { value, make, Box, type User, extraCount } from "./barrel"
import * as Ns from "./barrel"
const badValue: String = value
const badArg: String = make("wrong")
const badBox: Box = 1
const badUser: User = 1
const badExtra: String = extraCount
const model: Ns.Models.Model = new Ns.Models.Model()
const badModel: Ns.Models.Model = 1
"#,
        ),
    ]);
    assert_code(&diagnostics, "initializer-type-mismatch");
    assert_code(&diagnostics, "argument-type");
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-type" || code == "module-export-missing"),
        "{diagnostics:#?}"
    );
}

#[test]
fn linked_export_expressions_keep_static_types() {
    let diagnostics = check(&[
        (
            "src/main.tsp",
            r#"
import defaultBinary, {
  namedBinary,
  converted,
  conditional,
  increment,
} from "./lib"
const badDefaultBinary: String = defaultBinary
const badNamedBinary: String = namedBinary
const badConverted: String = converted
const badConditional: String = conditional
const badArrowResult: String = increment(1)
increment("wrong")
"#,
        ),
        (
            "src/lib.tsp",
            r#"
export default 1 + 2
export const namedBinary = 1 + 2
export const converted = Number("1")
export const conditional = true ? 1 : 2
export const increment = (value: Number) => value + 1
"#,
        ),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.diagnostic.code.as_deref()
                == Some("initializer-type-mismatch"))
            .count(),
        5,
        "{diagnostics:#?}"
    );
    assert_code(&diagnostics, "argument-type");
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-name" || code == "unknown-type"),
        "{diagnostics:#?}"
    );
}

#[test]
fn linked_inferred_function_and_method_returns_keep_static_types() {
    let diagnostics = check(&[
        (
            "src/main.tsp",
            r#"
import defaultText, { inferredNumber, Box } from "./lib"
const okNumber: Number = inferredNumber()
const okText: String = defaultText()
const okMethod: Number = new Box().get()
const badNumber: String = inferredNumber()
const badText: Number = defaultText()
const badMethod: String = new Box().get()
"#,
        ),
        (
            "src/lib.tsp",
            r#"
export function inferredNumber() {
  return 1
}
export default function inferredText() {
  return "text"
}
export class Box {
  get() {
    return 1
  }
}
"#,
        ),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.diagnostic.code.as_deref()
                == Some("initializer-type-mismatch"))
            .count(),
        3,
        "{diagnostics:#?}"
    );
    assert!(
        !codes(&diagnostics).iter().any(|code| code == "unknown-name"
            || code == "unknown-type"
            || code == "return-type-inference"),
        "{diagnostics:#?}"
    );
}

#[test]
fn linked_namespace_reads_keep_expression_and_inferred_return_types() {
    let diagnostics = check(&[
        (
            "src/main.tsp",
            r#"
import * as lib from "./lib"
const badExpression: String = lib.conditional
const badFunction: String = lib.inferredNumber()
const badMethod: String = new lib.Box().get()
"#,
        ),
        (
            "src/lib.tsp",
            r#"
export const conditional = true ? 1 : 2
export function inferredNumber() {
  return 1
}
export class Box {
  get() {
    return 1
  }
}
"#,
        ),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.diagnostic.code.as_deref()
                == Some("initializer-type-mismatch"))
            .count(),
        3,
        "{diagnostics:#?}"
    );
    assert!(
        !codes(&diagnostics)
            .iter()
            .any(|code| code == "unknown-name" || code == "unknown-type"),
        "{diagnostics:#?}"
    );
}

#[test]
fn project_checks_do_not_duplicate_parse_or_export_errors() {
    let diagnostics = check(&[
        ("src/main.tsp", "import { missing } from \"./lib\""),
        ("src/lib.tsp", "export const present = 1"),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .filter(
                |diagnostic| diagnostic.diagnostic.code.as_deref() == Some("module-export-missing")
            )
            .count(),
        1,
        "{diagnostics:#?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.phase == CheckPhase::Project),
        "{diagnostics:#?}"
    );
}
