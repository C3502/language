use tsp::ast::{ExportKind, InterfaceMemberKind, SourceFileKind, StatementKind};
use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, parse_syntax_for_path};

#[test]
fn parses_declaration_file_without_implementation_bodies() {
    let source = r#"
export class Box<T> {
  readonly value: T
  constructor(value: T)
  get(): T
}

export const defaultValue: Int
export let mutableValue: String
export function create<T>(value: T): Box<T>
export macro Identity(node: Node): Node
export default create

export interface Loader {
  async load(): Promise<String>
}

export type Awaited<T> {
  return match (T) {
    Promise<infer V, infer E> => Awaited<V>,
    _ => T,
  }
}
"#;

    let file = parse_syntax_for_path(source, "types.d.tsp")
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}"));

    assert_eq!(file.kind, SourceFileKind::Declaration);
    assert!(file.is_declaration_file());
    assert!(file
        .statements
        .iter()
        .all(|statement| file.is_ambient_span(statement.span)));
}

#[test]
fn declaration_files_reject_runtime_statements_and_bodies() {
    for (source, code) in [
        ("console.log(1)", "declaration-context-statement"),
        ("export default 1", "declaration-context-statement"),
        (
            "export function value(): Int { return 1 }",
            "declaration-context-implementation",
        ),
        (
            "export class Value { field = 1 }",
            "declaration-context-initializer",
        ),
        (
            "export class Value { field }",
            "declaration-context-type-required",
        ),
        ("export let value", "declaration-context-type-required"),
        (
            "export interface Value { method(): void {} }",
            "declaration-context-implementation",
        ),
    ] {
        let diagnostics = parse_syntax_for_path(source, "types.d.tsp").unwrap_err();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
            "expected {code}, got {diagnostics:#?}"
        );
    }
}

#[test]
fn ordinary_sources_still_reject_missing_implementations() {
    let diagnostics = parse_syntax_for_path("function value(): Int", "value.tsp").unwrap_err();
    assert!(!diagnostics.is_empty());

    let result = check("const value: Int");
    assert!(!result.is_empty());
}

#[test]
fn ambient_declarations_are_checked_as_contracts() {
    let result = check(
        r#"
declare const ambientConst: Int
declare function ambientFunction(value: Int): Int
declare class AmbientClass {
  readonly value: Int
  read(): Int
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn declaration_signatures_reject_runtime_defaults_at_the_initializer() {
    for signature in [
        "function read(value = make()): Int",
        "class C { constructor(value = make()) }",
        "class C { read(value = make()): Int }",
        "interface I { read([value = make()]: [Int]): Int }",
        "function read([[value = make()]]: [[Int]]): Int",
        "macro Build(node: Node = make()): Node",
    ] {
        for (path, source) in [
            ("lib.d.tsp", signature.to_owned()),
            ("lib.tsp", format!("declare {signature}")),
        ] {
            let errors = parse_syntax_for_path(&source, path).unwrap_err();
            let [error] = errors.as_slice() else {
                panic!("{errors:?}");
            };
            assert_eq!(
                error.code.as_deref(),
                Some("declaration-context-initializer"),
                "{source}"
            );
            assert_eq!(&source[error.span.start..error.span.end], "=");
        }
    }

    for (path, source) in [
        (
            "lib.d.tsp",
            "export annotation Tag { constructor(label: String = \"tag\") }",
        ),
        ("lib.d.tsp", "export function read<T = Int>(value?: T): T"),
        (
            "lib.tsp",
            "function read([value = 1]: [Int] = [2]): Int { return value }",
        ),
    ] {
        parse_syntax_for_path(source, path).unwrap_or_else(|errors| panic!("{source}: {errors:?}"));
    }
}

#[test]
fn declaration_interfaces_support_default_methods_and_accessors() {
    let file = parse_syntax_for_path(
        r#"
export interface Base {
  default map(): Int
  default get size(): Int
  default set size(value: Int)
  abstractMethod(): Int
  get abstractGet(): Int
}
"#,
        "base.d.tsp",
    )
    .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}"));

    let mut defaults = Vec::new();
    let mut abstract_members = Vec::new();
    for statement in &file.statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        let ExportKind::Declaration(declaration) = &export.kind else {
            continue;
        };
        let StatementKind::Interface(interface) = &declaration.kind else {
            continue;
        };
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    if method.has_default_implementation() {
                        defaults.push(member.span);
                    } else {
                        abstract_members.push(member.span);
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(defaults.len(), 3, "three default members");
    assert_eq!(abstract_members.len(), 2, "two abstract members");

    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "base.d.tsp",
            r#"
export interface Base {
  default map(): Int
  default get size(): Int
  default set size(value: Int)
  abstractMethod(): Int
  get abstractGet(): Int
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import type { Base } from "./base"

class Impl implements Base {
  abstractMethod(): Int { return 1 }
  get abstractGet(): Int { return 2 }
}

const impl = new Impl()
const mapped: Int = impl.map()
const size: Int = impl.size
const abstractValue: Int = impl.abstractMethod()
const abstractGetter: Int = impl.abstractGet
"#,
        ),
    ]);
    assert!(
        diagnostics.is_empty(),
        "{:#?}",
        diagnostics
            .iter()
            .map(|d| &d.diagnostic)
            .collect::<Vec<_>>()
    );

    let missing = check_project_sources(&[
        ProjectSource::new(
            "base.d.tsp",
            "export interface Base { abstractMethod(): Int }",
        ),
        ProjectSource::new(
            "main.tsp",
            "import type { Base } from \"./base\"\nclass Impl implements Base {}",
        ),
    ]);
    assert!(
        missing
            .iter()
            .any(|d| d.diagnostic.code.as_deref() == Some("implements-member-missing")),
        "{missing:#?}"
    );

    let conflict = check_project_sources(&[
        ProjectSource::new(
            "ifaces.d.tsp",
            r#"
export interface A { default run(): Int }
export interface B { default run(): Int }
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            "import type { A, B } from \"./ifaces\"\nclass Impl implements A, B {}",
        ),
    ]);
    assert!(
        conflict
            .iter()
            .any(|d| d.diagnostic.code.as_deref() == Some("implements-default-method-conflict")),
        "{conflict:#?}"
    );

    let rejected =
        parse_syntax_for_path("interface Base { default map(): Int }", "plain.tsp").unwrap_err();
    assert!(
        rejected
            .iter()
            .any(|d| d.message.contains("only valid in declaration files")),
        "{rejected:#?}"
    );
}
