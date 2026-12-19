use tsp::{check, resolve_source};

fn diagnostics(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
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

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn installs_only_the_confirmed_prelude_and_language_types() {
    resolve_ok(
        r#"
let count: Int = 1
let name: String = "TSP"
let enabled: Boolean = true
let size: BigInt = 1n
let token: Symbol
let value: Object
let input: unknown
let impossible: never
let empty: void
let absent: null
let missing: undefined
"#,
    );

    for (source, name) in [
        ("let values: Array<Int>", "Array"),
        ("let pending: Promise<Int>", "Promise"),
        ("let error: Error", "Error"),
        ("Error(\"boom\")", "Error"),
        ("let regexp: RegExp", "RegExp"),
        ("let map: Map<String, Int>", "Map"),
        ("const value = setTimeout(() => 1, 0)", "setTimeout"),
        ("const value = NaN", "NaN"),
        ("const value = Infinity", "Infinity"),
    ] {
        let messages = diagnostics(source);
        assert!(
            messages
                .iter()
                .any(|message| message.contains(&format!("`{name}`"))),
            "expected `{name}` to require an explicit import for:\n{source}\ngot {messages:?}"
        );
    }
}

#[test]
fn match_pattern_special_constants_do_not_enter_the_value_namespace() {
    resolve_ok(
        r#"
let value: Float
const result = match (value) {
  NaN => 0,
  Infinity => 1,
  -Infinity => 2,
  _ => 3,
}
"#,
    );
}

#[test]
fn explicit_prelude_imports_keep_their_canonical_identity() {
    resolve_ok(
        r#"
import { Int, Int as Numeric, String } from "std"
import type { Object } from "std"

let count: Numeric = 1
let label: String = count.toString()
let value: Object
"#,
    );

    resolve_ok(
        r#"
import { Promise } from "std/async"
import { Array } from "std/collections"

let values: Array<Int> = [1, 2, 3]
let pending: Promise<Int> = Promise.resolve(1)
"#,
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn implicit_classes_share_the_std_value_and_type_exports() {
    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new(
            "barrel.tsp",
            r#"
export { String as Text, Int as Numeric } from "std"
export * as Core from "std"
"#,
        ),
        tsp::project::ProjectSource::new(
            "main.tsp",
            r#"
import { Text, Numeric, Core } from "./barrel"
import * as Std from "std"

const convert: typeof String = Core.String
const other: typeof Std.String = Text
const label: Text = convert(42)
const number: Core.Int = Numeric("2")
const decoded: String = other.fromCharCode(65)
const same: Boolean = Core.Object.is(number, Std.Int("2"))
const invalid: Int = convert("wrong")
"#,
        ),
    ]);
    assert_eq!(
        diagnostics
            .iter()
            .map(|entry| entry.diagnostic.code.as_deref())
            .collect::<Vec<_>>(),
        [Some("initializer-type-mismatch")],
        "{diagnostics:#?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn local_classes_can_shadow_the_implicit_std_bindings() {
    let result = check(
        r#"
import { String as Text, Int as Numeric } from "std"
class Int { static create(): String { return new String() } }
class String {}

const localNumber: Int = new Int()
const localString: String = createNumber()
const stdNumber: Numeric = Numeric("5")
const stdString: Text = Text(17)
const invalidLocal: Int = 42
const invalidStd: Text = localString
"#,
    );
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|entry| entry.code())
            .collect::<Vec<_>>(),
        ["initializer-type-mismatch", "initializer-type-mismatch"],
        "{:#?}",
        result.diagnostics
    );
}

#[test]
fn linked_signatures_keep_prelude_types_from_the_declaration_module() {
    let caller = r#"
import { format } from "./exports"
import { String as Text } from "std"

class Int {}
class String {}

const valid: Text = format(42)
declare const local: Int
const invalid = format(local)
"#;
    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new(
            "exports.tsp",
            r#"
export function format(value: Int): String {
    return String(value)
}
"#,
        ),
        tsp::project::ProjectSource::new("caller.tsp", caller),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert!(
        diagnostics[0].diagnostic.message.contains("argument"),
        "{diagnostics:#?}"
    );
    assert_eq!(
        diagnostics[0].diagnostic.span.start,
        caller.find("format(local)").unwrap(),
        "{diagnostics:#?}"
    );
}

#[test]
fn match_patterns_use_the_standard_class_identity_for_reexports() {
    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new("types.tsp", r#"export { Boolean as Flag } from "std""#),
        tsp::project::ProjectSource::new(
            "consumer.tsp",
            r#"
import * as Types from "./types"

enum Decision { Value(flag: Boolean) }

function read(input: Decision): Boolean {
    return match (input) {
        Decision.Value((flag: Types.Flag)) => flag,
    }
}

function readTuple(input: [Boolean]): Boolean {
    return match (input) {
        [(flag: Types.Flag)] => flag,
    }
}
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn primitive_classes_provide_real_instance_and_static_member_signatures() {
    resolve_ok(
        r#"
import { String as Text } from "std"
import * as Std from "std"
import type { Iterable } from "std/collections"

const value: Text = Std.String(42)
const character: String = value.charAt(0)
const length: Int = "abc".length
const indexed: String = "abc"[0]
const units: Iterable<Int> = value.codeUnits()
const decoded: String = Text.fromCharCode(65)
const decodedInNamespace: String = Std.String.fromCodePoint(65)
const formatted: String = (1.25).toFixed(1)
"#,
    );

    let result = check(
        r#"
import * as Std from "std"

const badCharacter: Int = "abc".charAt(0)
const badCodePoint: Int = Std.String.fromCodePoint(65)
const badFormat: Int = (1.25).toFixed(1)
"#,
    );
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code())
            .collect::<Vec<_>>(),
        [
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "initializer-type-mismatch"
        ],
        "{:#?}",
        result.diagnostics
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn rejects_constructing_prelude_conversion_functions() {
    for (source, expected) in [
        ("new Int(1)", "`new Int` is not allowed"),
        ("new String(\"value\")", "`new String` is not allowed"),
        ("new Boolean(true)", "`new Boolean` is not allowed"),
        ("new BigInt(1)", "does not have a construct signature"),
        (
            "new Symbol(\"token\")",
            "does not have a construct signature",
        ),
        (
            "import { Int as Numeric } from \"std\"\nnew Numeric(1)",
            "`new Int` is not allowed",
        ),
        (
            "import * as Std from \"std\"\nnew Std.String(\"value\")",
            "value `Std.String` does not have a construct signature",
        ),
    ] {
        let diagnostics = check(source).diagnostics;
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.diagnostic.message.contains(expected)),
            "expected `{expected}` for:\n{source}\ngot {diagnostics:?}"
        );
    }

    resolve_ok(
        r#"
Int("1")
String(1)
Boolean(1)
BigInt(1)
Symbol("token")
"#,
    );
}

#[test]
fn reports_unknown_exports_and_import_kind_mismatches() {
    let messages = diagnostics(
        r#"
import { Array } from "std"
import type { setTimeout } from "std/async"
import { TypeNode } from "std/ast"
import { Base64 } from "std"
"#,
    );

    assert!(messages
        .iter()
        .any(|message| message.contains("does not export `Array`")));
    assert!(messages
        .iter()
        .any(|message| message.contains("`setTimeout` is a value-only export")));
    assert!(messages
        .iter()
        .any(|message| message.contains("`TypeNode` is a type-only export")));
    assert!(messages
        .iter()
        .any(|message| message.contains("does not export `Base64`")));
}

#[test]
fn accepts_standard_construction_with_multiple_type_arguments_and_default_string_positions() {
    resolve_ok(
        r#"
import { Map } from "std/collections"
import type { Optional } from "std/types"
const map: Map<String, Int> = new Map<String, Int>()
const nested = new Map<String, Map<Int, String>>()
const unit: String = "abc".charAt()
const number: Optional<Int> = "abc".charCodeAt()
const point: Optional<Int> = "abc".codePointAt()
const first: Optional<String> = "abc".at()
"#,
    );
}
