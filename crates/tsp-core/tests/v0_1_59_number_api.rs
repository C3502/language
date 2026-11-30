use std::collections::BTreeSet;
use tsp::ast::{AccessModifier, ClassMemberKind, ExportKind, StatementKind, TypeNodeKind};
use tsp::stdlib_sources::STD_INDEX;

#[test]
fn number_declaration_is_mirrored_documented_and_ambient() {
    let npm_index = include_str!("../../../packages/stdlib/std/index.d.tsp");
    assert!(STD_INDEX == npm_index, "std declaration mirrors differ");

    let file = tsp::parse_syntax_for_path(STD_INDEX, "std/index.d.tsp")
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    let has_jsdoc_before = |start| {
        STD_INDEX[..start]
            .trim_end()
            .strip_suffix("*/")
            .and_then(|text| text.rsplit_once("/*"))
            .is_some_and(|(_, content)| content.starts_with('*'))
    };
    let (export, number) = file
        .statements
        .iter()
        .find_map(|statement| {
            let StatementKind::Export(export) = &statement.kind else {
                return None;
            };
            let ExportKind::Declaration(declaration) = &export.kind else {
                return None;
            };
            let StatementKind::Class(class) = &declaration.kind else {
                return None;
            };
            (class.name.name == "Number").then_some((statement, class))
        })
        .expect("ambient Number class export");
    assert!(file.is_ambient_span(number.span));
    assert!(has_jsdoc_before(export.span.start), "missing Number JSDoc");
    assert!(number.extends.is_none());

    let mut constants = BTreeSet::from([
        "EPSILON",
        "MAX_SAFE_INTEGER",
        "MAX_VALUE",
        "MIN_SAFE_INTEGER",
        "MIN_VALUE",
        "NaN",
        "NEGATIVE_INFINITY",
        "POSITIVE_INFINITY",
    ]);
    let mut methods = BTreeSet::from([
        (true, "isFinite"),
        (true, "isInteger"),
        (true, "isNaN"),
        (true, "isSafeInteger"),
        (true, "parseFloat"),
        (true, "parseInt"),
        (false, "toExponential"),
        (false, "toFixed"),
        (false, "toLocaleString"),
        (false, "toPrecision"),
        (false, "toString"),
        (false, "valueOf"),
    ]);
    let mut constructors = 0;
    for member in &number.members {
        assert!(
            has_jsdoc_before(member.span.start),
            "missing JSDoc for {}",
            &STD_INDEX[member.span.start..member.span.end]
        );
        match &member.kind {
            ClassMemberKind::Constructor(constructor) => {
                constructors += 1;
                assert_eq!(constructor.modifiers.access, Some(AccessModifier::Private));
                assert!(constructor.parameters.is_empty());
                assert!(constructor.body.span.is_empty());
            }
            ClassMemberKind::Field(field) => {
                let name = &field.name.as_identifier().expect("constant name").name;
                assert!(
                    constants.remove(name.as_str()),
                    "unexpected constant {name}"
                );
                assert!(field.modifiers.is_static && field.modifiers.is_readonly);
                assert!(field.initializer.is_none());
                assert!(matches!(
                    field.type_node.as_ref().map(|node| &node.kind),
                    Some(TypeNodeKind::Named { name, arguments })
                        if name.name == "Number" && arguments.is_empty()
                ));
            }
            ClassMemberKind::Method(method) => {
                let name = &method.name.as_identifier().expect("method name").name;
                assert!(
                    methods.remove(&(method.modifiers.is_static, name.as_str())),
                    "unexpected method {name}"
                );
                assert!(method.body.span.is_empty());
            }
            _ => panic!("unexpected Number member: {member:?}"),
        }
    }
    assert_eq!(constructors, 1);
    assert!(constants.is_empty(), "missing constants: {constants:?}");
    assert!(methods.is_empty(), "missing methods: {methods:?}");
}

#[test]
fn number_members_type_check_for_primitive_values_and_std_aliases() {
    let result = tsp::check(
        r#"
import { Number as Numeric } from "std"
import type { NumberFormatOptions } from "std"
import * as Std from "std"

const zero: Number = Number()
const value: Numeric = Numeric("42")
const copied: Number = value.valueOf()
const fixed: String = value.toFixed(2)
const exponential: String = value.toExponential()
const precise: String = value.toPrecision(3)
const hexadecimal: String = value.toString(16)
const localized: String = value.toLocaleString()
const explicitLocale: String = value.toLocaleString("en-US")
const fraction: Number = Std.Number.parseFloat("1.25ms")
const decimal: Number = Numeric.parseInt("42")
const defaultRadix: Number = Number.parseInt("42", undefined)
const integer: Number = Number.parseInt("2a", 16)
const limit: Number = Numeric.MAX_SAFE_INTEGER

function inspect(candidate: unknown): Boolean {
  return Number.isFinite(candidate) && Numeric.isInteger(candidate)
    && !Std.Number.isNaN(candidate) && Number.isSafeInteger(candidate)
}

class CurrencyFormat implements NumberFormatOptions {
  readonly style: "currency" = "currency"
  readonly currency: String = "CNY"
  readonly roundingMode: "halfEven" = "halfEven"
}

class PercentageFormat implements Std.NumberFormatOptions {
  readonly style: "percent" = "percent"
}

const currency: String = value.toLocaleString(["zh-CN"], new CurrencyFormat())
const percentage: String = value.toLocaleString("en-US", new PercentageFormat())
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn locale_options_keep_declaration_identity_through_reexports() {
    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new(
            "formats.tsp",
            r#"export type { NumberFormatOptions as Options } from "std""#,
        ),
        tsp::project::ProjectSource::new(
            "main.tsp",
            r#"
import type { Options } from "./formats"
class Format implements Options {
  readonly roundingMode: "halfEven" = "halfEven"
}
const text: String = (5).toLocaleString("en-US", new Format())
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn boolean_bigint_and_symbol_members_use_their_standard_classes() {
    let result = tsp::check(
        r#"
import { BigInt as Integer, Symbol as Identity } from "std"
import type { Optional } from "std"
import * as Std from "std"

const enabled: Boolean = true.valueOf()
const truth: String = false.toString()
const wrapped: BigInt = Integer.asIntN(8, 255n)
const unsigned: Integer = Std.BigInt.asUintN(8, -1n)
const exact: BigInt = (123n).valueOf()
const hexadecimal: String = wrapped.toString(16)
const localized: String = unsigned.toLocaleString(["zh-CN", "en-US"])
const identity: Identity = Std.Symbol.for("registry")
const description: Optional<String> = identity.description
const key: Optional<String> = Identity.keyFor(identity)
const spelling: String = identity.toString()
const same: Boolean = Object.is(identity, identity.valueOf())
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn primitive_members_reject_invalid_arguments_results_and_mutation() {
    for (source, expected) in [
        ("BigInt.asIntN(8, 255)", "argument-type"),
        (
            "const value = 255n\nvalue.toString(\"hex\")",
            "argument-type",
        ),
        ("Symbol.for(123)", "argument-type"),
        ("Symbol.keyFor(\"key\")", "argument-type"),
        (
            "const identity = Symbol()\nidentity.description = \"new\"",
            "readonly-assignment",
        ),
        (
            "const enabled: Number = true.valueOf()",
            "initializer-type-mismatch",
        ),
    ] {
        let result = tsp::check(source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|entry| entry.diagnostic.code.as_deref() == Some(expected)),
            "expected {expected} for {source:?}, got {:#?}",
            result.diagnostics
        );
    }
}

#[test]
fn number_members_enforce_types_and_do_not_expose_boxes_or_prototypes() {
    for (source, expected) in [
        ("new Number(42)", "`new Number` is not allowed"),
        ("Number.prototype", "prototype access"),
        ("Number.EPSILON = 1", "readonly-assignment"),
        ("Number.parseInt(42)", "argument-type"),
        (
            "const value: Number = 42\nvalue.toFixed(\"2\")",
            "argument-type",
        ),
        (
            "const value: Number = 42\nconst formatted: Number = value.toFixed(2)",
            "initializer-type-mismatch",
        ),
    ] {
        let result = tsp::check(source);
        assert!(
            result.diagnostics.iter().any(|entry| {
                entry.diagnostic.code.as_deref() == Some(expected)
                    || entry.diagnostic.message.contains(expected)
            }),
            "expected {expected:?} for {source:?}, got {:#?}",
            result.diagnostics
        );
    }
}
