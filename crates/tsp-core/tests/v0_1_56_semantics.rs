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
fn reports_stable_codes_for_removed_syntax() {
    assert_code("throw Error(\"boom\")", "removed-syntax");
    assert_code("const value = maybe!", "removed-syntax");
    assert_code("const found = \"value\" in object", "removed-syntax");
    assert_code("const value = input as const", "removed-syntax");
    assert_code(
        "@Throws(Error) function run(): void {}",
        "removed-annotation",
    );
    assert_code(
        "@Operator(\"+\") interface Additive {}",
        "removed-annotation",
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
