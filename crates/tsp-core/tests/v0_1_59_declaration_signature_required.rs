use tsp::parse_syntax_for_path;

const TYPE_REQUIRED: &str = "declaration-context-type-required";

fn assert_requires_explicit_type(source: &str, path: &str) {
    let diagnostics = parse_syntax_for_path(source, path)
        .expect_err(&format!("expected {path} to reject `{source}`"));
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some(TYPE_REQUIRED)),
        "{path}: {source}\n{diagnostics:#?}"
    );
}

fn assert_parses(source: &str, path: &str) {
    parse_syntax_for_path(source, path).unwrap_or_else(|diagnostics| {
        panic!("expected {path} to accept `{source}`\n{diagnostics:#?}")
    });
}

#[test]
fn ambient_function_signatures_require_explicit_types() {
    for signature in [
        "function read(value): String",
        "function read(value: String)",
    ] {
        assert_requires_explicit_type(&format!("export {signature}"), "lib.d.tsp");
        assert_requires_explicit_type(&format!("declare {signature}"), "lib.tsp");
    }
}

#[test]
fn ambient_class_signatures_require_explicit_types() {
    for signature in [
        "class Box { constructor(value) }",
        "class Box { read(value): String }",
        "class Box { read(value: String) }",
        "class Box { get current() }",
        "class Box { set current(value) }",
        "annotation Tag { constructor(label) }",
    ] {
        assert_requires_explicit_type(&format!("export {signature}"), "lib.d.tsp");
        assert_requires_explicit_type(&format!("declare {signature}"), "lib.tsp");
    }
}

#[test]
fn ambient_interface_signatures_require_explicit_types() {
    for signature in [
        "interface Callable { (value): String }",
        "interface Callable { (value: String) }",
        "interface Constructor { new (value): Constructor }",
        "interface Constructor { new (value: String) }",
        "interface Contract { method(value): String }",
        "interface Contract { method(value: String) }",
        "interface Contract { get current() }",
        "interface Contract { set current(value) }",
    ] {
        assert_requires_explicit_type(&format!("export {signature}"), "lib.d.tsp");
        assert_requires_explicit_type(&format!("declare {signature}"), "lib.tsp");
    }
}

#[test]
fn explicit_ambient_signatures_remain_valid() {
    assert_parses(
        r#"
export function read<T>(value: T, ...rest: T[]): T

export class Box<T> {
  constructor(value: T)
  read(value: T, ...rest: T[]): T
  get current(): T
  set current(value: T)
}

export interface Callable<T> {
  (value: T, ...rest: T[]): T
  new (value: T): Callable<T>
  method(value: T, ...rest: T[]): T
  get current(): T
  set current(value: T)
}

export annotation Tag {
  constructor(label: String, ...rest: String[])
}
"#,
        "lib.d.tsp",
    );

    assert_parses(
        r#"
declare function read<T>(value: T, ...rest: T[]): T

declare class Box<T> {
  constructor(value: T)
  read(value: T, ...rest: T[]): T
  get current(): T
  set current(value: T)
}

declare interface Callable<T> {
  (value: T, ...rest: T[]): T
  new (value: T): Callable<T>
  method(value: T, ...rest: T[]): T
  get current(): T
  set current(value: T)
}

declare annotation Tag {
  constructor(label: String)
}
"#,
        "lib.tsp",
    );
}

#[test]
fn ordinary_sources_keep_signature_inference() {
    assert_parses(
        r#"
function read(value = 1) {
  return value
}

const callback = (value) => value

class Box {
  constructor(value) {
    this.value = value
  }

  read(value) {
    return value
  }

  get current() {
    return 1
  }

  set current(value) {
    this._value = value
  }
}

interface Inferred {
  read(value) {
    return value
  }
}
"#,
        "lib.tsp",
    );
}
