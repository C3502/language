//! Specification tests for the stage-1 standard library module layout:
//! `std/math`, `std/time`, `std/encoding`, and `std/process` (v1.15.8–v1.15.11),
//! plus removal of `std/utils` and `std/binary`.

use std::path::Path;

use tsp::project::ProjectSource;
use tsp::stdlib_sources::sources;
use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<(String, String)> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| {
            (
                diagnostic.diagnostic.code.clone().unwrap_or_default(),
                diagnostic.diagnostic.message,
            )
        })
        .collect()
}

fn assert_ok(name: &str, source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "{name}: expected no diagnostics, got {diagnostics:?}"
    );
}

fn assert_code(name: &str, source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|(code, _)| code == expected),
        "{name}: expected diagnostic `{expected}`, got {diagnostics:?}"
    );
}

fn assert_message(name: &str, source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .any(|(_, message)| message.contains(expected)),
        "{name}: expected diagnostic containing {expected:?}, got {diagnostics:?}"
    );
}

// ---------------------------------------------------------------------------
// Removed modules and console members
// ---------------------------------------------------------------------------

#[test]
fn removed_std_modules_are_rejected() {
    for specifier in ["std/utils", "std/binary"] {
        let source = format!("import * as Removed from \"{specifier}\"\nRemoved");
        let diagnostics = diagnostics(&source);
        assert!(
            diagnostics
                .iter()
                .any(|(code, message)| code == "unknown-std-module"
                    && message.contains(&format!("unknown standard module `{specifier}`"))),
            "{specifier}: {diagnostics:?}"
        );
    }
}

#[test]
fn console_log_is_removed() {
    let source = r#"
import { Console } from "std/process"
Console.log("legacy")
"#;
    assert_code("Console.log", source, "namespace-member-missing");
    assert_message("Console.log", source, "log");
}

// ---------------------------------------------------------------------------
// std/math (v1.15.8)
// ---------------------------------------------------------------------------

const MATH_IMPORTS: &str = r#"
import {
  getEulerNumber, getPi, getNaturalLogarithmOf2, getNaturalLogarithmOf10,
  getLogarithm2OfE, getLogarithm10OfE, getSquareRootOf2, getSquareRootOfHalf,
  absolute, sign, minimum, maximum, clamp,
  ceiling, floor, round, truncate, power, squareRoot, cubeRoot, hypotenuse, sumPrecise,
  exponential, exponentialMinusOne, naturalLogarithm, naturalLogarithmOnePlus,
  logarithm2, logarithm10, sine, cosine, tangent, arcSine, arcCosine, arcTangent,
  arcTangent2, hyperbolicSine, hyperbolicCosine, hyperbolicTangent,
  inverseHyperbolicSine, inverseHyperbolicCosine, inverseHyperbolicTangent,
  random,
} from "std/math"
import { Set } from "std/collections"
"#;

#[test]
fn math_constants_return_float() {
    let mut body = String::new();
    for name in [
        "getEulerNumber",
        "getPi",
        "getNaturalLogarithmOf2",
        "getNaturalLogarithmOf10",
        "getLogarithm2OfE",
        "getLogarithm10OfE",
        "getSquareRootOf2",
        "getSquareRootOfHalf",
    ] {
        body.push_str(&format!("const {name}Value: Float = {name}()\n"));
    }
    assert_ok("math constants", &format!("{MATH_IMPORTS}{body}"));

    let wrong = format!("{MATH_IMPORTS}\nconst pi: Int = getPi()");
    assert_code("getPi returns Float", &wrong, "initializer-type-mismatch");
}

#[test]
fn math_general_operations_have_int_and_float_overloads() {
    assert_ok(
        "Int overloads",
        &format!(
            "{MATH_IMPORTS}
const abs: Int = absolute(-3)
const sig: Int = sign(-3)
const min: Int = minimum(1, 2, 3)
const max: Int = maximum(1, 2, 3)
const bounded: Int = clamp(5, 1, 10)
"
        ),
    );

    assert_ok(
        "Float overloads",
        &format!(
            "{MATH_IMPORTS}
const abs: Float = absolute(-3.5)
const sig: Float = sign(-3.5)
const min: Float = minimum(1.0, 2.0, 3.0)
const max: Float = maximum(1.0, 2.0, 3.0)
const bounded: Float = clamp(5.0, 1.0, 10.0)
"
        ),
    );

    assert_code(
        "absolute rejects wrong argument type",
        &format!("{MATH_IMPORTS}\nconst value = absolute(\"x\")"),
        "argument-type",
    );
    // The `Int` overload requires at least one argument, so a zero-argument
    // call can only select the `Float` overload.
    assert_ok(
        "zero-argument minimum and maximum resolve to Float",
        &format!(
            "{MATH_IMPORTS}
const minFloat: Float = minimum()
const maxFloat: Float = maximum()
"
        ),
    );
    assert_code(
        "minimum Int overload rejects zero arguments",
        &format!("{MATH_IMPORTS}\nconst value: Int = minimum()"),
        "initializer-type-mismatch",
    );
    assert_code(
        "maximum Int overload rejects zero arguments",
        &format!("{MATH_IMPORTS}\nconst value: Int = maximum()"),
        "initializer-type-mismatch",
    );
}

#[test]
fn math_rounding_power_and_transcendental_functions_return_float() {
    assert_ok(
        "unary Float functions",
        &format!(
            "{MATH_IMPORTS}
const a: Float = ceiling(1.2)
const b: Float = floor(1.2)
const c: Float = round(1.2)
const d: Float = truncate(1.2)
const e: Float = squareRoot(4.0)
const f: Float = cubeRoot(8.0)
const g: Float = exponential(1.0)
const h: Float = exponentialMinusOne(1.0)
const i: Float = naturalLogarithm(2.0)
const j: Float = naturalLogarithmOnePlus(1.0)
const k: Float = logarithm2(2.0)
const l: Float = logarithm10(10.0)
const m: Float = sine(1.0)
const n: Float = cosine(1.0)
const o: Float = tangent(1.0)
const p: Float = arcSine(0.5)
const q: Float = arcCosine(0.5)
const r: Float = arcTangent(0.5)
const s: Float = hyperbolicSine(1.0)
const t: Float = hyperbolicCosine(1.0)
const u: Float = hyperbolicTangent(1.0)
const v: Float = inverseHyperbolicSine(1.0)
const w: Float = inverseHyperbolicCosine(1.0)
const x: Float = inverseHyperbolicTangent(0.5)
"
        ),
    );

    assert_ok(
        "binary and variadic Float functions",
        &format!(
            "{MATH_IMPORTS}
const p: Float = power(2.0, 3.0)
const a: Float = arcTangent2(1.0, 0.0)
const h: Float = hypotenuse(3.0, 4.0)
const h0: Float = hypotenuse()
const sum: Float = sumPrecise([1.0, 2.0, 3.0])
const setSum: Float = sumPrecise(new Set<Float>([1.0, 2.0]))
"
        ),
    );

    assert_code(
        "power requires Float arguments",
        &format!(
            "{MATH_IMPORTS}
const base: Int = 2
const exponent: Int = 3
const value = power(base, exponent)"
        ),
        "argument-type",
    );
}

#[test]
fn math_random_overloads() {
    assert_ok(
        "random overloads",
        &format!(
            "{MATH_IMPORTS}
const unit: Float = random()
const bounded: Int = random(1, 10)
"
        ),
    );

    assert_code(
        "random(minimum, maximum) requires Int arguments",
        &format!("{MATH_IMPORTS}\nconst value = random(1.0, 10.0)"),
        "argument-type",
    );
    assert_code(
        "random takes zero or two arguments",
        &format!("{MATH_IMPORTS}\nconst value = random(1)"),
        "argument-count",
    );
}

// ---------------------------------------------------------------------------
// std/time (v1.15.9)
// ---------------------------------------------------------------------------

const TIME_IMPORTS: &str = r#"
import { Date, Month, Weekday } from "std/time"
import { Ordering } from "std/operator"
import type { Equatable, Comparable } from "std/operator"
import type { Hashable } from "std/types"
import type { Error } from "std"
import type { Promise } from "std/async"
"#;

#[test]
fn date_private_constructor_is_rejected() {
    assert_code(
        "new Date()",
        &format!("{TIME_IMPORTS}\nconst date = new Date()"),
        "inaccessible-constructor",
    );
}

#[test]
fn month_and_weekday_enums_use_one_based_numbers() {
    assert_ok(
        "Month and Weekday members",
        &format!(
            "{TIME_IMPORTS}
const january: Month = Month.January
const december: Month = Month.December
const monday: Weekday = Weekday.Monday
const sunday: Weekday = Weekday.Sunday
"
        ),
    );
    assert_message(
        "Month has no member 0",
        &format!("{TIME_IMPORTS}\nconst month: Month = Month.Missing"),
        "Month",
    );
    assert_message(
        "Weekday has no missing member",
        &format!("{TIME_IMPORTS}\nconst day: Weekday = Weekday.Missing"),
        "Weekday",
    );
}

#[test]
fn date_static_factories_and_parse() {
    assert_ok(
        "static factories",
        &format!(
            "{TIME_IMPORTS}
const now: Date = Date.now()
const utc: Date = Date.utc()
const timestamp: Int = Date.timestamp()
const fromTimestamp: Date = Date.fromTimestamp(0)
const parsed: Promise<Date, Error> = Date.parse(\"2024-02-29T12:00:00.000Z\")
const created: Promise<Date, Error> = Date.create(2024, Month.February, 29)
const full: Promise<Date, Error> = Date.create(2024, Month.February, 29, 12, 30, 15, 500, 480)
"
        ),
    );

    assert_code(
        "Date.fromTimestamp requires Int",
        &format!("{TIME_IMPORTS}\nconst date = Date.fromTimestamp(1.5)"),
        "argument-type",
    );
    assert_code(
        "Date.parse requires String",
        &format!("{TIME_IMPORTS}\nconst date = Date.parse(1)"),
        "argument-type",
    );
    assert_code(
        "Date.create requires Month for month",
        &format!("{TIME_IMPORTS}\nconst date = Date.create(2024, 2, 29)"),
        "argument-type",
    );
}

#[test]
fn date_getters_and_derivations() {
    assert_ok(
        "all getters and derivations",
        &format!(
            "{TIME_IMPORTS}
async function inspect(): Promise<Date, Error> {{
  const date: Date = Date.fromTimestamp(0)
  const timestamp: Int = date.getTimestamp()
  const year: Int = date.getYear()
  const month: Month = date.getMonth()
  const day: Int = date.getDay()
  const weekday: Weekday = date.getWeekday()
  const hour: Int = date.getHour()
  const minute: Int = date.getMinute()
  const second: Int = date.getSecond()
  const millisecond: Int = date.getMillisecond()
  const offset: Int = date.getTimezoneOffsetMinutes()
  const utc: Date = date.toUtc()
  const local: Date = date.toLocal()
  const iso: String = date.toIsoString()
  const shifted: Date = date.addMilliseconds(1000)
  const withYear: Date = await date.withYear(2025)
  const withMonth: Date = await date.withMonth(Month.March)
  const withDay: Date = await date.withDay(1)
  const withHour: Date = await date.withHour(0)
  const withMinute: Date = await date.withMinute(0)
  const withSecond: Date = await date.withSecond(0)
  const withMillisecond: Date = await date.withMillisecond(0)
  return withMillisecond
}}
"
        ),
    );

    assert_code(
        "getYear returns Int",
        &format!("{TIME_IMPORTS}\nconst year: String = Date.now().getYear()"),
        "initializer-type-mismatch",
    );
    assert_code(
        "getMonth returns Month",
        &format!("{TIME_IMPORTS}\nconst month: Int = Date.now().getMonth()"),
        "initializer-type-mismatch",
    );
    assert_code(
        "withYear validates through a Promise",
        &format!("{TIME_IMPORTS}\nconst year: Date = Date.now().withYear(2025)"),
        "initializer-type-mismatch",
    );
}

#[test]
fn date_implements_equatable_comparable_and_hashable() {
    assert_ok(
        "Date protocols",
        &format!(
            "{TIME_IMPORTS}
const date: Date = Date.fromTimestamp(0)
const other: Date = Date.fromTimestamp(1000)
const equal: Equatable<Date> = date
const comparable: Comparable<Date> = date
const hashable: Hashable = date
const equals: Boolean = date.equals(other)
const ordering: Ordering = date.compareTo(other)
const hash: Int = date.hashCode()
const text: String = date.toString()
const same: Boolean = date == other
const less: Boolean = date < other
"
        ),
    );

    assert_code(
        "equals requires Date",
        &format!("{TIME_IMPORTS}\nconst value = Date.now().equals(1)"),
        "argument-type",
    );
    assert_code(
        "hashCode returns Int",
        &format!("{TIME_IMPORTS}\nconst value: String = Date.now().hashCode()"),
        "initializer-type-mismatch",
    );
}

// ---------------------------------------------------------------------------
// std/encoding (v1.15.10)
// ---------------------------------------------------------------------------

const ENCODING_IMPORTS: &str = r#"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import type { Error } from "std"
import type { Promise } from "std/async"
import type { Array, ReadonlyArray } from "std/collections"
"#;

#[test]
fn json_value_supports_tagged_match_destructuring() {
    assert_ok(
        "exhaustive match over JsonValue",
        &format!(
            "{ENCODING_IMPORTS}
function describe(value: JsonValue): String {{
  return match (value) {{
    JsonValue.Null() => \"null\",
    JsonValue.Boolean(flag) => flag.toString(),
    JsonValue.Number(number) => number.toString(),
    JsonValue.String(text) => text,
    JsonValue.Array(items) => items.length.toString(),
    JsonValue.Object(entries) => entries.size.toString(),
  }}
}}
const value: JsonValue = JsonValue.String(\"hi\")
const described: String = describe(value)
"
        ),
    );

    assert_code(
        "Boolean payload is Boolean",
        &format!(
            "{ENCODING_IMPORTS}
const value = JsonValue.Boolean(\"not a boolean\")
"
        ),
        "enum-payload-type",
    );
    assert_code(
        "Number payload is Float",
        &format!(
            "{ENCODING_IMPORTS}
const value = JsonValue.Number(\"not a number\")
"
        ),
        "enum-payload-type",
    );
    assert_code(
        "Array payload is Array<JsonValue>",
        &format!(
            "{ENCODING_IMPORTS}
const value = JsonValue.Array([1])
"
        ),
        "enum-payload-type",
    );
}

#[test]
fn json_parse_and_stringify() {
    assert_ok(
        "Json namespace functions",
        &format!(
            "{ENCODING_IMPORTS}
const parsed: Promise<JsonValue, Error> = Json.parse(\"{{\\\"count\\\": 2}}\")
const compact: Promise<String, Error> = Json.stringify(JsonValue.Null())
const indented: Promise<String, Error> = Json.stringify(JsonValue.Null(), 2)
"
        ),
    );

    assert_code(
        "Json.parse requires String",
        &format!("{ENCODING_IMPORTS}\nconst value = Json.parse(1)"),
        "argument-type",
    );
    assert_code(
        "Json.stringify requires JsonValue",
        &format!("{ENCODING_IMPORTS}\nconst value = Json.stringify(\"text\")"),
        "argument-type",
    );
    assert_code(
        "Json.stringify indent is Int",
        &format!("{ENCODING_IMPORTS}\nconst value = Json.stringify(JsonValue.Null(), \"2\")"),
        "argument-type",
    );
}

#[test]
fn base64_encoding_and_decoding() {
    assert_ok(
        "Base64 namespace functions",
        &format!(
            "{ENCODING_IMPORTS}
const bytes: ReadonlyArray<Int.UInt8> = [104, 105]
const encoded: String = Base64.encode(bytes)
const urlEncoded: String = Base64.encode(bytes, Base64.Alphabet.UrlSafe)
const standard: Base64.Alphabet = Base64.Alphabet.Standard
const decoded: Promise<Array<Int.UInt8>, Error> = Base64.decode(encoded)
const urlDecoded: Promise<Array<Int.UInt8>, Error> =
  Base64.decode(urlEncoded, Base64.Alphabet.UrlSafe)
"
        ),
    );

    assert_code(
        "Base64.encode requires UInt8 bytes",
        &format!("{ENCODING_IMPORTS}\nconst text = Base64.encode([-1])"),
        "argument-type",
    );
    assert_code(
        "Base64.decode requires String",
        &format!("{ENCODING_IMPORTS}\nconst bytes = Base64.decode([1, 2])"),
        "argument-type",
    );
    assert_code(
        "Base64.alphabet requires Base64.Alphabet",
        &format!("{ENCODING_IMPORTS}\nconst text = Base64.encode([1], 1)"),
        "argument-type",
    );
}

#[test]
fn text_encoding_enum_and_namespace_merge() {
    assert_ok(
        "TextEncoding namespace functions",
        &format!(
            "{ENCODING_IMPORTS}
const encoding: TextEncoding = TextEncoding.Utf8
const bytes: Array<Int.UInt8> = TextEncoding.encode(\"hi\")
const encoded: Array<Int.UInt8> = TextEncoding.encode(\"hi\", TextEncoding.Utf8)
const decoded: Promise<String, Error> = TextEncoding.decode(bytes)
const explicit: Promise<String, Error> = TextEncoding.decode(bytes, TextEncoding.Utf8)
"
        ),
    );

    assert_code(
        "TextEncoding.encode requires String",
        &format!("{ENCODING_IMPORTS}\nconst bytes = TextEncoding.encode(1)"),
        "argument-type",
    );
    assert_code(
        "TextEncoding.decode requires bytes",
        &format!("{ENCODING_IMPORTS}\nconst text = TextEncoding.decode(\"hi\")"),
        "argument-type",
    );
}

// ---------------------------------------------------------------------------
// std/process (v1.15.11)
// ---------------------------------------------------------------------------

const PROCESS_IMPORTS: &str = r#"
import { Console, Process } from "std/process"
import type { Optional } from "std/types"
import type { ReadonlyArray } from "std/collections"
"#;

#[test]
fn console_provides_info_warn_and_error() {
    assert_ok(
        "levelled console functions",
        &format!(
            "{PROCESS_IMPORTS}
Console.info(\"info\")
Console.warn(\"warn\")
Console.error(\"error\")
"
        ),
    );

    for name in ["info", "warn", "error"] {
        assert_code(
            &format!("Console.{name} requires String"),
            &format!("{PROCESS_IMPORTS}\nConsole.{name}(1)"),
            "argument-type",
        );
    }
}

#[test]
fn process_private_constructor_is_rejected() {
    assert_code(
        "new Process()",
        &format!("{PROCESS_IMPORTS}\nconst process = new Process()"),
        "inaccessible-constructor",
    );
}

#[test]
fn process_get_current_process_surface() {
    assert_ok(
        "Process instance methods",
        &format!(
            "{PROCESS_IMPORTS}
function inspect(): never {{
  const process: Process = Process.getCurrentProcess()
  const args: ReadonlyArray<String> = process.getArguments()
  const value: Optional<String> = process.getEnvironmentVariable(\"HOME\")
  const cwd: String = process.getCurrentWorkingDirectory()
  process.exit()
  process.exit(1)
  return process.exit(1)
}}
"
        ),
    );

    assert_code(
        "getEnvironmentVariable requires String",
        &format!("{PROCESS_IMPORTS}\nconst value = Process.getCurrentProcess().getEnvironmentVariable(1)"),
        "argument-type",
    );
    assert_code(
        "exit requires Int",
        &format!("{PROCESS_IMPORTS}\nProcess.getCurrentProcess().exit(\"1\")"),
        "argument-type",
    );
    assert_code(
        "getArguments returns ReadonlyArray<String>",
        &format!(
            "{PROCESS_IMPORTS}\nconst args: Array<Int> = Process.getCurrentProcess().getArguments()"
        ),
        "initializer-type-mismatch",
    );
}

// ---------------------------------------------------------------------------
// Declaration cleanliness
// ---------------------------------------------------------------------------

#[test]
fn all_stdlib_declarations_are_diagnostic_free() {
    for (specifier, text) in sources() {
        let stem = specifier.strip_prefix("std/").unwrap_or("index");
        let path = Path::new("std").join(format!("{stem}.d.tsp"));
        let diagnostics = tsp::check_project_sources(&[ProjectSource::new(path, text)]);
        assert!(diagnostics.is_empty(), "{specifier}: {diagnostics:#?}");
    }
}
