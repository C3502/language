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

#[test]
fn installs_only_the_confirmed_prelude_and_language_types() {
    resolve_ok(
        r#"
let count: Number = 1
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
        ("let values: Array<Number>", "Array"),
        ("let pending: Promise<Number>", "Promise"),
        ("let error: Error", "Error"),
        ("Error(\"boom\")", "Error"),
        ("let regexp: RegExp", "RegExp"),
        ("let map: Map<String, Number>", "Map"),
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
let value: Number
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
import { Number, Number as Numeric, String } from "std"
import type { Object } from "std"

let count: Numeric = Number("1")
let label: String = String(count)
let value: Object
"#,
    );

    resolve_ok(
        r#"
import { Promise } from "std/async"
import { Array } from "std/collections"

let values: Array<Number> = [1, 2, 3]
let pending: Promise<Number> = Promise.resolve(1)
"#,
    );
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
const length: Number = "abc".length
const indexed: String = "abc"[0]
const units: Iterable<Number> = value.codeUnits()
const decoded: String = Text.fromCharCode(65)
const decodedInNamespace: String = Std.String.fromCodePoint(65)
const formatted: String = (1.25).toFixed(1)
"#,
    );

    let result = check(
        r#"
import * as Std from "std"

const badCharacter: Number = "abc".charAt(0)
const badCodePoint: Number = Std.String.fromCodePoint(65)
const badFormat: Number = (1.25).toFixed(1)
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

#[test]
fn rejects_constructing_prelude_conversion_functions() {
    for (source, expected) in [
        ("new Number(1)", "`new Number` is not allowed"),
        ("new String(\"value\")", "`new String` is not allowed"),
        ("new Boolean(true)", "`new Boolean` is not allowed"),
        ("new BigInt(1)", "does not have a construct signature"),
        (
            "new Symbol(\"token\")",
            "does not have a construct signature",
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
Number("1")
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
