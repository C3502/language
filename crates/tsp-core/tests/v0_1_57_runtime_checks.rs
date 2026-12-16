use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, CheckPhase};

fn assert_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    assert!(
        result
            .diagnostics
            .iter()
            .all(|item| item.phase == CheckPhase::Resolve),
        "{result:?}"
    );
    let codes: Vec<_> = result.diagnostics.iter().map(|item| item.code()).collect();
    assert_eq!(codes, expected, "{source}\n{result:?}");
}

#[test]
fn runtime_tests_return_boolean_and_require_checkable_targets() {
    assert_codes(
        r#"
import * as collections from "std/collections"
function test<T>(raw: unknown): Boolean { return raw instanceof collections.Array<T> }
"#,
        &[],
    );
    assert_codes(
        r#"
type Scalar = Number | String
class Box<T> {}
function test<T>(value: unknown): Boolean {
  const generic: Boolean = value instanceof Box<T>
  const scalar: Boolean = value instanceof Scalar
  const inlineUnion: Boolean = value instanceof (Number | String)
  return value instanceof T
}
"#,
        &[],
    );
    assert_codes(
        "const bad: String = 1 instanceof Number",
        &["initializer-type-mismatch"],
    );
    for target in [
        "unknown",
        "void",
        "((value: Number) => String)",
        "Box<unknown>",
    ] {
        assert_codes(
            &format!("class Box<T> {{}}\nconst bad = 1 instanceof {target}"),
            &["runtime-check-unavailable"],
        );
    }
}

#[test]
fn safe_impossible_and_dynamic_casts_have_distinct_requirements() {
    assert_codes(
        r#"
import { Union } from "std"
type Scalar = Number | String
class Base {}
class Child extends Base {}
function narrow(value: Union<Number, String>, base: Base): void {
  const number = value as Number
  const child = base as Child
  const wide = child as Base
  const opaque = number as unknown
}
function narrowScalar(value: Scalar): Number { return value as Number }
const scalar = 2 as Scalar
const direct = 2 as Number | String
"#,
        &[],
    );
    assert_codes("const value = 1 as String", &["impossible-cast"]);
    assert_codes(
        "const raw: unknown = 1\nconst bad = raw as ((n: Number) => String)",
        &["runtime-check-unavailable"],
    );
}

#[test]
fn linked_type_only_names_are_static_even_through_aliases_and_type_arguments() {
    assert_codes(
        r#"
import type { Hidden } from "./lib"
type Alias = Hidden
function test<Hidden>(raw: unknown): void {
  const generic = raw instanceof Hidden
  const imported = raw instanceof Alias
}
"#,
        &["runtime-check-unavailable"],
    );
    assert_codes(
        r#"
import type { Hidden } from "./lib"
function test(value: Hidden, raw: unknown): void {
  const same = value as Hidden
  const dynamic = raw as Hidden
}
"#,
        &["runtime-check-unavailable"],
    );
    let lib = ProjectSource::new(
        "lib.tsp",
        "export class Base {}\nexport class Child extends Base {}",
    );
    for (target, imported) in [
        ("Hidden", "import { type Base as Hidden } from \"./lib\""),
        ("model.Base", "import type * as model from \"./lib\""),
        (
            "Alias",
            "import type { Base } from \"./lib\"\ntype Alias = Base",
        ),
        (
            "Box<Hidden>",
            "import type { Base as Hidden } from \"./lib\"",
        ),
    ] {
        let source = format!("{imported}\nclass Box<T> {{}}\nfunction test(raw: unknown, typed: {target}): void {{\nconst safe = typed as {target}\nconst test = raw instanceof {target}\nconst cast = raw as {target}\n}}");
        let diagnostics =
            check_project_sources(&[lib.clone(), ProjectSource::new("main.tsp", &source)]);
        assert_eq!(diagnostics.len(), 2, "{source}\n{diagnostics:?}");
        let positions = [
            format!("raw instanceof {target}"),
            format!("raw as {target}"),
        ];
        for (item, operation) in diagnostics.iter().zip(positions) {
            assert_eq!(item.phase, CheckPhase::Resolve);
            assert_eq!(
                item.diagnostic.code.as_deref(),
                Some("runtime-check-unavailable")
            );
            assert_eq!(
                item.diagnostic.span.start,
                source.find(&operation).unwrap() + operation.len() - target.len()
            );
        }
    }
    let source = r#"
import { Child, type Base } from "./lib"
function test(raw: unknown, child: Child): void {
  const safe = child as Base
  const test = raw instanceof Child
  const cast = raw as Child
}
"#;
    let diagnostics = check_project_sources(&[lib, ProjectSource::new("main.tsp", source)]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn cast_receivers_keep_access_rules_for_dot_and_literal_indices() {
    for (access, code) in [
        ("private", "private-member-access"),
        ("protected", "protected-member-access"),
    ] {
        for member in [".secret", "[\"secret\"]"] {
            let source = format!("class Vault {{ {access} secret: Number = 1 }}\nfunction read(raw: unknown): void {{\nconst leak = (raw as Vault){member};\n(raw as Vault){member} = 2\n}}");
            assert_codes(&source, &[code, code]);
        }
    }
    assert_codes("class Vault { private secret: Number = 1\nread(raw: unknown): Number { return (raw as Vault).secret } }", &[]);
    assert_codes(
        "class Vault { private secret: Number = 1 }\nconst leak = (new Vault() as Object).secret",
        &["private-member-access"],
    );
}

#[test]
fn mutable_and_readonly_sequences_check_key_types_on_reads_and_writes() {
    for sequence in [
        "Number[]",
        "[Number, Number]",
        "readonly Number[]",
        "readonly [Number, Number]",
    ] {
        for key in ["Boolean", "String", "Union<0, \"x\">"] {
            let source = format!("import {{ Union }} from \"std\"\nfunction read(values: {sequence}, key: {key}): void {{ const result = values[key] }}");
            assert_codes(&source, &["invalid-index-type"]);
        }
        let source = format!("import {{ Union }} from \"std\"\nfunction read(values: {sequence}, key: Union<0, 1>, index: Number): void {{ const a = values[key]; const b = values[index] }}");
        assert_codes(&source, &[]);
    }
    for sequence in ["Number[]", "[Number, Number]"] {
        for key in ["true", "\"0\""] {
            let source =
                format!("function write(values: {sequence}): void {{ values[{key}] = 2 }}");
            assert_codes(&source, &["invalid-index-type"]);
        }
    }
    assert_codes(
        "function bad(pair: [Number], key: 1): void { pair[key] = 0 }",
        &["tuple-index-out-of-bounds"],
    );
    assert_codes(
        r#"
import { Union } from "std"
function select(values: [String, Boolean, String], key: Union<0, 2>): String {
  return values[key]
}
"#,
        &[],
    );
}

#[test]
fn class_constructor_aliases_preserve_static_members_and_access() {
    let declarations = r#"
class User {
  static readonly version: String = "v1"
  private static secret: Number = 1
}
interface Factory {
  new (): User
  readonly version: Number
}
const ctor: typeof User = User
const alias = ctor
"#;
    for (statement, expected) in [
        ("const text: String = alias.version", None),
        (
            "const wrong: Number = alias.version",
            Some("initializer-type-mismatch"),
        ),
        (
            "const wrong: Factory = ctor",
            Some("initializer-type-mismatch"),
        ),
        ("const wrong = alias.secret", Some("private-member-access")),
    ] {
        assert_codes(&format!("{declarations}\n{statement}"), expected.as_slice());
    }
}
