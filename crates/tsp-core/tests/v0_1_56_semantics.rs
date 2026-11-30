use tsp::{check, resolve_source, CheckPhase};

fn check_codes(source: &str) -> Vec<(CheckPhase, Option<String>)> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| (diagnostic.phase, diagnostic.diagnostic.code))
        .collect()
}

fn assert_code(source: &str, expected: &str) {
    let codes = check_codes(source);
    assert!(
        codes
            .iter()
            .any(|(_, code)| code.as_deref() == Some(expected)),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {codes:?}"
    );
}

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

#[test]
fn removes_synchronous_exception_and_operator_syntax() {
    for source in [
        "throw Error(\"boom\")",
        "@Throws(Error) function run(): void {}",
        "@Operator(\"+\") interface Additive {}",
        "@Fixity interface Additive {}",
        "const value = maybe!",
        "const found = \"value\" in object",
        "const value = input as const",
    ] {
        assert!(
            !check(source).is_empty(),
            "expected removed syntax to produce a diagnostic: {source}"
        );
    }

    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

async function run(): Promise<Number, Error> {
  try {
    await Promise.reject(new Error("boom"))
    return await Promise.resolve(1)
  } catch (error: Error) {
    return await Promise.resolve(2)
  } finally {
    Number("0")
  }
}
"#,
    );
}

#[test]
fn reports_ordinary_parse_errors_for_removed_syntax() {
    for source in [
        "var value = 1",
        "switch (value) {}",
        "with (value) {}",
        "throw Error(\"boom\")",
        "const value = maybe!",
        "const found = \"value\" in object",
        "const value = input as const",
        "const value = { name: \"Zero\" }",
        "{ name: \"Zero\" }",
        "const { name } = value",
        "const value = match (input) { { name } => name }",
        "const value = function () {}",
        "const value = async function () {}",
        "const value: any = input",
        "const value: keyof Type = input",
    ] {
        assert_eq!(check_codes(source), [(CheckPhase::Parse, None)], "{source}");
    }
}

#[test]
fn resolves_names_without_legacy_type_aliases_or_annotations() {
    for (name, initializer) in [("number", "1"), ("string", "\"text\""), ("boolean", "true")] {
        let source = format!("const value: {name} = {initializer}");
        let diagnostic = check(&source).diagnostics.remove(0);
        assert_eq!(diagnostic.phase, CheckPhase::Resolve);
        assert_eq!(diagnostic.code(), "unknown-type");
        assert_eq!(
            diagnostic.diagnostic.message,
            format!("cannot find type name `{name}`")
        );
    }

    for source in [
        "@Throws(Error) function run(): void {}",
        "@Operator(\"+\") interface Additive {}",
        "@MacroPhase import { value } from \"./value\"",
    ] {
        assert_code(source, "unknown-annotation");
    }

    resolve_ok(
        r#"
type number = Number
const value: number = 1
annotation Throws {}
@Throws
function run(): void {}
"#,
    );
}

#[test]
fn labels_diagnostics_without_a_specific_code_by_phase() {
    let parse_diagnostic = check("const = 1").diagnostics.remove(0);
    assert_eq!(parse_diagnostic.code(), "parse-error");

    let resolve_diagnostic = check("const value = missing").diagnostics.remove(0);
    assert_eq!(resolve_diagnostic.code(), "semantic-error");
}

#[test]
fn enforces_readonly_fields_and_parameter_properties() {
    resolve_ok(
        r#"
class Box {
  readonly value: Number = 1

  constructor(public readonly label: String) {
    this.value = 2
    this.label = "box"
  }

  withValue(value: Number): Box {
    return new Box(String(value))
  }
}

const box: Box = new Box("one")
const label = box.label

class Config {
  static readonly version: Number = 1
}
"#,
    );

    assert_code(
        r#"
class Box {
  readonly value: Number = 1
}

const box: Box = new Box()
box.value = 2
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
class Config {
  static readonly version: Number = 1
}

Config.version = 2
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
class Box {
  readonly value: Number = 1
}

const box: Box = new Box()
box["value"] = 2
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
class Box {
  readonly value: Number = 1

  update(): void {
    this.value = 2
  }
}
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
class Base {
  readonly value: Number = 1
}

class Derived extends Base {
  update(): void {
    this.value = 2
  }
}
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
class Base {
  readonly value: Number = 1
}

class Derived extends Base {
  constructor() {
    super()
    this.value = 2
  }
}
"#,
        "readonly-assignment",
    );
}

#[test]
fn reports_static_tuple_index_out_of_bounds() {
    assert_code(
        r#"
const tuple: [Number, String] = [1, "two"]
const invalid = tuple[2]
"#,
        "tuple-index-out-of-bounds",
    );
    assert_code(
        r#"
const tuple: [Number] = [1]
const invalid = tuple[-1]
"#,
        "tuple-index-out-of-bounds",
    );

    resolve_ok(
        r#"
const tuple: [Number, String] = [1, "two"]
const first = tuple[0]
const second = tuple[1]
const dynamic = tuple[Number("0")]
"#,
    );
}
