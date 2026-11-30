use tsp::ast::SourceFileKind;
use tsp::{check, parse_syntax_for_path};

#[test]
fn parses_declaration_file_without_implementation_bodies() {
    let source = r#"
export class Box<T> {
  readonly value: T
  constructor(value: T)
  get(): T
}

export const defaultValue: Number
export let mutableValue: String
export function create<T>(value: T): Box<T>
export macro Identity(node: Node): Node
export default create

export interface Loader {
  async load(): Promise<String>
}

export interface Awaited<T> {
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
            "export function value(): Number { return 1 }",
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
    let diagnostics = parse_syntax_for_path("function value(): Number", "value.tsp").unwrap_err();
    assert!(!diagnostics.is_empty());

    let result = check("const value: Number");
    assert!(!result.is_empty());
}

#[test]
fn ambient_declarations_are_checked_as_contracts() {
    let result = check(
        r#"
declare const ambientConst: Number
declare function ambientFunction(value: Number): Number
declare class AmbientClass {
  readonly value: Number
  read(): Number
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn declaration_signatures_reject_runtime_defaults_at_the_initializer() {
    for signature in [
        "function read(value = make()): Number",
        "class C { constructor(value = make()) }",
        "class C { read(value = make()): Number }",
        "interface I { read([value = make()]: [Number]): Number }",
        "function read([[value = make()]]: [[Number]]): Number",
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
        (
            "lib.d.tsp",
            "export function read<T = Number>(value?: T): T",
        ),
        (
            "lib.tsp",
            "function read([value = 1]: [Number] = [2]): Number { return value }",
        ),
    ] {
        parse_syntax_for_path(source, path).unwrap_or_else(|errors| panic!("{source}: {errors:?}"));
    }
}
