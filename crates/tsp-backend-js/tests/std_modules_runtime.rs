use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_backend_js::emit_module;

fn run_node_with(
    javascript: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
    removed_environment: &[&str],
) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-std-modules-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let mut command = Command::new("node");
    command.arg(&file).args(arguments);
    for (name, value) in environment {
        command.env(name, value);
    }
    for name in removed_environment {
        command.env_remove(name);
    }
    let output = command.output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("node was not found, but TSP_REQUIRE_NODE is set");
            }
            eprintln!("skipping node integration assertion: node was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn run_node(javascript: &str) -> Option<std::process::Output> {
    run_node_with(javascript, &[], &[], &[])
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn emit(source: &str) -> String {
    emit_module(source, std::path::Path::new("std-modules-test.tsp")).unwrap_or_else(
        |diagnostics| {
            panic!("emission failed for source:\n{source}\ndiagnostics: {diagnostics:#?}")
        },
    )
}

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(
        normalize(&stdout),
        normalize(expected),
        "unexpected stdout\njavascript:\n{javascript}",
    );
}

fn assert_run(source: &str, expected: &str) {
    let javascript = emit(source);
    assert_node_stdout(&javascript, expected);
}

fn assert_streams(
    source: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
    removed_environment: &[&str],
    expected_stdout: &str,
    expected_stderr: &str,
) {
    let javascript = emit(source);
    let Some(output) = run_node_with(&javascript, arguments, environment, removed_environment)
    else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(
        normalize(&stdout),
        normalize(expected_stdout),
        "unexpected stdout\njavascript:\n{javascript}",
    );
    assert_eq!(
        normalize(&stderr),
        normalize(expected_stderr),
        "unexpected stderr\njavascript:\n{javascript}",
    );
}

fn assert_exit(source: &str, expected_code: i32, forbidden_stdout: &str) {
    let javascript = emit(source);
    let Some(output) = run_node(&javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(expected_code),
        "unexpected exit status\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        !stderr.contains("Trap") && !stderr.contains("unreachable"),
        "exit must stop execution before a trap\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        !stdout.contains(forbidden_stdout),
        "exit must stop execution before later output\nstdout:\n{stdout}\njavascript:\n{javascript}",
    );
}

fn assert_trap(source: &str, expected_message: &str) {
    let javascript = emit(source);
    let Some(output) = run_node(&javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected a Trap but node succeeded\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        stderr.contains("Trap") && stderr.contains(expected_message),
        "expected a Trap containing {expected_message:?}, got:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        !stdout.contains("unreachable"),
        "a Trap must prevent later statements from running\nstdout:\n{stdout}\njavascript:\n{javascript}",
    );
}

// ---------------------------------------------------------------------------
// std/math (v1.15.8)
// ---------------------------------------------------------------------------

#[test]
fn math_constants_and_elementwise_functions() {
    assert_run(
        r#"
import { Console } from "std/process"
import {
  getEulerNumber,
  getPi,
  getNaturalLogarithmOf2,
  getNaturalLogarithmOf10,
  getLogarithm2OfE,
  getLogarithm10OfE,
  getSquareRootOf2,
  getSquareRootOfHalf,
  absolute,
  sign,
  minimum,
  maximum,
  clamp,
} from "std/math"
import type { Array } from "std/collections"

const out: Array<String> = []
out.push(
  getEulerNumber().toString() + "|" +
  getPi().toString() + "|" +
  getNaturalLogarithmOf2().toString() + "|" +
  getNaturalLogarithmOf10().toString() + "|" +
  getLogarithm2OfE().toString() + "|" +
  getLogarithm10OfE().toString() + "|" +
  getSquareRootOf2().toString() + "|" +
  getSquareRootOfHalf().toString()
)
out.push(
  absolute(-5).toString() + "|" + absolute(0).toString() + "|" +
  absolute(5).toString() + "|" + absolute(-1.5).toString() + "|" +
  (1.0 / absolute(-0.0)).toString() + "|" +
  sign(-7).toString() + "|" + sign(0).toString() + "|" + sign(9).toString() + "|" +
  sign(-2.5).toString() + "|" + sign(0.0).toString() + "|" +
  sign(2.5).toString() + "|" + sign(Float.getNaN()).toString() + "|" +
  (1.0 / sign(-0.0)).toString()
)
out.push(
  minimum(3, 1, 2).toString() + "|" + minimum(-5).toString() + "|" +
  maximum(3, 9, 2).toString() + "|" + maximum(-5).toString() + "|" +
  minimum(3.5, 1.5, 2.5).toString() + "|" + maximum(3.5, 1.5, 2.5).toString() + "|" +
  minimum().toString() + "|" + maximum().toString() + "|" +
  (1.0 / minimum(0.0, -0.0)).toString() + "|" +
  (1.0 / maximum(-0.0, 0.0)).toString() + "|" +
  minimum(1.0, Float.getNaN()).toString() + "|" +
  maximum(1.0, Float.getNaN()).toString()
)
out.push(
  clamp(5, 1, 10).toString() + "|" + clamp(-5, 1, 10).toString() + "|" +
  clamp(15, 1, 10).toString() + "|" + clamp(5.5, 1.0, 10.0).toString() + "|" +
  clamp(0.5, 1.0, 10.0).toString() + "|" + clamp(10.5, 1.0, 10.0).toString()
)
Console.info(out.join("\n"))
"#,
        "2.718281828459045|3.141592653589793|0.6931471805599453|2.302585092994046|1.4426950408889634|0.4342944819032518|1.4142135623730951|0.7071067811865476\n\
         5|0|5|1.5|Infinity|-1|0|1|-1|0|1|NaN|-Infinity\n\
         1|-5|9|-5|1.5|3.5|Infinity|-Infinity|-Infinity|Infinity|NaN|NaN\n\
         5|1|10|5.5|1|10\n",
    );
}

#[test]
fn math_rounding_roots_logs_and_trigonometry() {
    assert_run(
        r#"
import { Console } from "std/process"
import {
  getPi,
  ceiling,
  floor,
  round,
  truncate,
  power,
  squareRoot,
  cubeRoot,
  hypotenuse,
  sumPrecise,
  exponential,
  exponentialMinusOne,
  naturalLogarithm,
  naturalLogarithmOnePlus,
  logarithm2,
  logarithm10,
  sine,
  cosine,
  tangent,
  arcSine,
  arcCosine,
  arcTangent,
  arcTangent2,
  hyperbolicSine,
  hyperbolicCosine,
  hyperbolicTangent,
  inverseHyperbolicSine,
  inverseHyperbolicCosine,
  inverseHyperbolicTangent,
} from "std/math"
import { Set } from "std/collections"
import type { Array } from "std/collections"

const out: Array<String> = []
out.push(
  ceiling(1.2).toString() + "|" + ceiling(-1.2).toString() + "|" +
  (1.0 / ceiling(-0.5)).toString() + "|" + floor(1.8).toString() + "|" +
  floor(-1.2).toString() + "|" + round(1.5).toString() + "|" +
  round(-1.5).toString() + "|" + round(2.5).toString() + "|" +
  truncate(1.9).toString() + "|" + truncate(-1.9).toString() + "|" +
  (1.0 / truncate(-0.5)).toString()
)
out.push(
  power(2.0, -3.0).toString() + "|" + power(Float.getNaN(), 0.0).toString() + "|" +
  squareRoot(9.0).toString() + "|" + squareRoot(-1.0).toString() + "|" +
  (1.0 / squareRoot(-0.0)).toString() + "|" + cubeRoot(-8.0).toString() + "|" +
  cubeRoot(27.0).toString() + "|" + hypotenuse(3.0, 4.0).toString() + "|" +
  hypotenuse().toString() + "|" + hypotenuse(1.0, 2.0, 2.0).toString() + "|" +
  hypotenuse(Float.getNaN(), Float.getPositiveInfinity()).toString()
)
const empty: Array<Float> = []
const onlyNegativeZero: Array<Float> = [-0.0, -0.0]
const mixedZero: Array<Float> = [-0.0, 0.0]
out.push(
  sumPrecise([1e20, 1.0, -1e20]).toString() + "|" +
  sumPrecise([0.1, 0.2]).toString() + "|" +
  sumPrecise(new Set<Float>([1.5, 2.5])).toString() + "|" +
  (1.0 / sumPrecise(empty)).toString() + "|" +
  (1.0 / sumPrecise(onlyNegativeZero)).toString() + "|" +
  (1.0 / sumPrecise(mixedZero)).toString() + "|" +
  sumPrecise([1.0, Float.getNaN()]).toString() + "|" +
  sumPrecise([Float.getPositiveInfinity(), 1.0]).toString() + "|" +
  sumPrecise([Float.getNegativeInfinity(), 1.0]).toString() + "|" +
  sumPrecise([Float.getPositiveInfinity(), Float.getNegativeInfinity()]).toString()
)
out.push(
  exponential(1.0).toString() + "|" + exponential(0.0).toString() + "|" +
  exponential(Float.getNegativeInfinity()).toString() + "|" +
  exponentialMinusOne(1.0).toString() + "|" +
  exponentialMinusOne(1e-16).toString() + "|" +
  (1.0 / exponentialMinusOne(-0.0)).toString() + "|" +
  naturalLogarithm(exponential(2.0)).toString() + "|" +
  naturalLogarithm(1.0).toString() + "|" +
  naturalLogarithm(0.0).toString() + "|" +
  naturalLogarithm(-1.0).toString() + "|" +
  naturalLogarithmOnePlus(1e-16).toString() + "|" +
  naturalLogarithmOnePlus(-1.0).toString() + "|" +
  logarithm2(8.0).toString() + "|" + logarithm2(0.0).toString() + "|" +
  logarithm10(1000.0).toString() + "|" + logarithm10(-1.0).toString()
)
out.push(
  sine(0.0).toString() + "|" + sine(getPi() / 2.0).toString() + "|" +
  cosine(0.0).toString() + "|" + cosine(getPi()).toString() + "|" +
  tangent(0.0).toString() + "|" + arcSine(1.0).toString() + "|" +
  arcSine(2.0).toString() + "|" + arcCosine(1.0).toString() + "|" +
  arcCosine(0.0).toString() + "|" + arcTangent(1.0).toString() + "|" +
  arcTangent2(1.0, 0.0).toString() + "|" +
  arcTangent2(0.0, -1.0).toString()
)
out.push(
  hyperbolicSine(0.0).toString() + "|" + hyperbolicCosine(0.0).toString() + "|" +
  hyperbolicTangent(0.0).toString() + "|" +
  inverseHyperbolicSine(0.0).toString() + "|" +
  inverseHyperbolicCosine(1.0).toString() + "|" +
  inverseHyperbolicCosine(0.5).toString() + "|" +
  inverseHyperbolicTangent(0.0).toString() + "|" +
  inverseHyperbolicTangent(2.0).toString() + "|" +
  hyperbolicSine(1.0).toString() + "|" +
  hyperbolicCosine(1.0).toString() + "|" +
  hyperbolicTangent(1.0).toString()
)
Console.info(out.join("\n"))
"#,
        "2|-1|-Infinity|1|-2|2|-1|3|1|-1|-Infinity\n\
         0.125|1|3|NaN|-Infinity|-2|3|5|0|3|Infinity\n\
         1|0.30000000000000004|4|-Infinity|-Infinity|Infinity|NaN|Infinity|-Infinity|NaN\n\
         2.718281828459045|1|0|1.718281828459045|1e-16|-Infinity|2|0|-Infinity|NaN|1e-16|-Infinity|3|-Infinity|3|NaN\n\
         0|1|1|-1|0|1.5707963267948966|NaN|0|1.5707963267948966|0.7853981633974483|1.5707963267948966|3.141592653589793\n\
         0|1|0|0|0|NaN|0|NaN|1.1752011936438014|1.5430806348152437|0.7615941559557649\n",
    );
}

#[test]
fn math_random_covers_unit_and_inclusive_integer_ranges() {
    assert_run(
        r#"
import { Console } from "std/process"
import { random } from "std/math"
import type { Array } from "std/collections"

const out: Array<String> = []

let unitInRange = true
for (let index = 0; index < 64; index += 1) {
  const value = random()
  if (value < 0.0 || value >= 1.0) unitInRange = false
}
out.push(unitInRange.toString())

out.push(random(4, 4).toString())
out.push(random(-7, -7).toString())

let smallInRange = true
let sawLow = false
let sawHigh = false
for (let index = 0; index < 200; index += 1) {
  const value = random(1, 3)
  if (value < 1 || value > 3) smallInRange = false
  if (value == 1) sawLow = true
  if (value == 3) sawHigh = true
}
out.push(smallInRange.toString() + ":" + sawLow.toString() + ":" + sawHigh.toString())

const nearMaximum = random(Int.getMaxValue() - 10, Int.getMaxValue())
out.push(
  (nearMaximum >= Int.getMaxValue() - 10 && nearMaximum <= Int.getMaxValue()).toString()
)
const fullRange = random(Int.getMinValue(), Int.getMaxValue())
out.push(
  (fullRange >= Int.getMinValue() && fullRange <= Int.getMaxValue()).toString()
)

Console.info(out.join("\n"))
"#,
        "true\n4\n-7\ntrue:true:true\ntrue\ntrue\n",
    );
}

#[test]
fn math_traps_for_overflow_and_invalid_bounds() {
    assert_trap(
        r#"
import { Console } from "std/process"
import { absolute } from "std/math"

absolute(Int.getMinValue())
Console.info("unreachable")
"#,
        "integer overflow",
    );

    assert_trap(
        r#"
import { Console } from "std/process"
import { clamp } from "std/math"

clamp(5, 10, 1)
Console.info("unreachable")
"#,
        "clamp minimum must not exceed maximum",
    );

    assert_trap(
        r#"
import { Console } from "std/process"
import { clamp, random } from "std/math"

const value = clamp(5.0, 10.0, 1.0)
Console.info("unreachable")
"#,
        "clamp minimum must not exceed maximum",
    );

    assert_trap(
        r#"
import { Console } from "std/process"
import { random } from "std/math"

random(5, 4)
Console.info("unreachable")
"#,
        "random minimum must not exceed maximum",
    );
}

// ---------------------------------------------------------------------------
// std/time (v1.15.9)
// ---------------------------------------------------------------------------

#[test]
fn time_enums_factories_and_component_getters() {
    assert_run(
        r#"
import { Console } from "std/process"
import { Date, Month, Weekday } from "std/time"
import type { Array } from "std/collections"

async function main(): Promise<void, Error> {
  const out: Array<String> = []

  out.push(
    Month.January.toString() + "|" + Month.February.toString() + "|" +
    Month.December.toString() + "|" + Weekday.Monday.toString() + "|" +
    Weekday.Thursday.toString() + "|" + Weekday.Sunday.toString()
  )

  const epoch = Date.fromTimestamp(0)
  const epochUtc = epoch.toUtc()
  out.push(epoch.getTimestamp().toString() + "|" + epochUtc.getTimestamp().toString())
  out.push(
    epochUtc.getYear().toString() + "|" + epochUtc.getMonth().toString() + "|" +
    epochUtc.getDay().toString() + "|" + epochUtc.getWeekday().toString() + "|" +
    epochUtc.getHour().toString() + "|" + epochUtc.getMinute().toString() + "|" +
    epochUtc.getSecond().toString() + "|" + epochUtc.getMillisecond().toString() + "|" +
    epochUtc.getTimezoneOffsetMinutes().toString()
  )
  out.push(epochUtc.toIsoString())
  out.push(epochUtc.toString() + "|" + (epochUtc.toString() == epochUtc.toIsoString()).toString())

  const beforeEpoch = Date.fromTimestamp(-1).toUtc()
  out.push(
    beforeEpoch.toIsoString() + "|" + beforeEpoch.getWeekday().toString() + "|" +
    beforeEpoch.getDay().toString()
  )

  const instant = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, 480)
  const utcInstant = await Date.create(2024, Month.February, 29, 4, 34, 56, 789, 0)
  out.push((instant.getTimestamp() == utcInstant.getTimestamp()).toString())
  out.push(utcInstant.toIsoString())
  out.push(
    instant.getYear().toString() + "|" + instant.getMonth().toString() + "|" +
    instant.getDay().toString() + "|" + instant.getWeekday().toString() + "|" +
    instant.getHour().toString() + "|" + instant.getMinute().toString() + "|" +
    instant.getSecond().toString() + "|" + instant.getMillisecond().toString() + "|" +
    instant.getTimezoneOffsetMinutes().toString()
  )
  out.push(
    instant.toUtc().toIsoString() + "|" + instant.toUtc().getHour().toString() + "|" +
    instant.toUtc().getTimezoneOffsetMinutes().toString()
  )
  out.push(
    (instant.toLocal().getTimestamp() == instant.getTimestamp()).toString() + "|" +
    (instant.toLocal().toIsoString() == instant.toIsoString()).toString()
  )
  out.push(instant.toIsoString())

  const behind = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, -480)
  out.push(
    behind.toUtc().toIsoString() + "|" + behind.getTimezoneOffsetMinutes().toString() +
    "|" + behind.getHour().toString()
  )

  const localCreated = await Date.create(2024, Month.February, 29)
  out.push(
    localCreated.getYear().toString() + "|" + localCreated.getMonth().toString() + "|" +
    localCreated.getDay().toString() + "|" + localCreated.getHour().toString() + "|" +
    localCreated.getMinute().toString() + "|" + localCreated.getSecond().toString() + "|" +
    localCreated.getMillisecond().toString()
  )
  out.push(
    (Date.now().toLocal().getTimestamp() == Date.now().toLocal().getTimestamp()).toString()
  )
  out.push(Date.utc().getTimezoneOffsetMinutes().toString())

  const beforeAll = Date.timestamp()
  const now = Date.now()
  const utcNow = Date.utc()
  const afterAll = Date.timestamp()
  out.push(
    (now.getTimestamp() >= beforeAll && now.getTimestamp() <= afterAll).toString() + "|" +
    (utcNow.getTimestamp() >= beforeAll && utcNow.getTimestamp() <= afterAll).toString() + "|" +
    (now.toLocal().getTimestamp() == now.getTimestamp()).toString() + "|" +
    (utcNow.toUtc().getTimestamp() == utcNow.getTimestamp()).toString()
  )

  Console.info(out.join("\n"))
}

await main()
"#,
        "1|2|12|1|4|7\n\
         0|0\n\
         1970|1|1|4|0|0|0|0|0\n\
         1970-01-01T00:00:00.000Z\n\
         1970-01-01T00:00:00.000Z|true\n\
         1969-12-31T23:59:59.999Z|3|31\n\
         true\n\
         2024-02-29T04:34:56.789Z\n\
         2024|2|29|4|12|34|56|789|-480\n\
         2024-02-29T04:34:56.789Z|4|0\n\
         true|true\n\
         2024-02-29T04:34:56.789Z\n\
         2024-02-29T20:34:56.789Z|480|12\n\
         2024|2|29|0|0|0|0\n\
         true\n\
         0\n\
         true|true|true|true\n",
    );
}

#[test]
fn time_parse_handles_offsets_fractions_and_extended_years() {
    assert_run(
        r#"
import { Console } from "std/process"
import { Date, Month } from "std/time"
import type { Array } from "std/collections"

async function main(): Promise<void, Error> {
  const out: Array<String> = []

  const offsetParsed = await Date.parse("2024-02-29T12:00:00+08:00")
  out.push(
    offsetParsed.toIsoString() + "|" + offsetParsed.getTimezoneOffsetMinutes().toString() +
    "|" + offsetParsed.getHour().toString()
  )

  const compactOffset = await Date.parse("2024-02-29T12:00:00-0800")
  out.push(
    compactOffset.toIsoString() + "|" + compactOffset.getTimezoneOffsetMinutes().toString() +
    "|" + compactOffset.getHour().toString()
  )

  const noZone = await Date.parse("2024-02-29T12:00:00")
  out.push(
    noZone.getYear().toString() + "|" + noZone.getMonth().toString() + "|" +
    noZone.getDay().toString() + "|" + noZone.getHour().toString() + "|" +
    noZone.getMinute().toString()
  )

  const dateOnly = await Date.parse("2024-02-29")
  out.push(
    dateOnly.getYear().toString() + "|" + dateOnly.getMonth().toString() + "|" +
    dateOnly.getDay().toString() + "|" + dateOnly.getHour().toString()
  )

  const fractional = await Date.parse("2024-02-29T12:00:00.5Z")
  out.push(fractional.toIsoString())

  const longFraction = await Date.parse("2024-02-29T12:00:00.123456Z")
  out.push(longFraction.toIsoString())

  const expanded = await Date.create(10000, Month.January, 1, 0, 0, 0, 0, 0)
  out.push(expanded.toIsoString())
  const expandedParsed = await Date.parse("+010000-01-01T00:00:00.000Z")
  out.push((expandedParsed.getTimestamp() == expanded.getTimestamp()).toString())

  Console.info(out.join("\n"))
}

await main()
"#,
        "2024-02-29T04:00:00.000Z|-480|12\n\
         2024-02-29T20:00:00.000Z|480|12\n\
         2024|2|29|12|0\n\
         2024|2|29|0\n\
         2024-02-29T12:00:00.500Z\n\
         2024-02-29T12:00:00.123Z\n\
         +010000-01-01T00:00:00.000Z\n\
         true\n",
    );
}

#[test]
fn time_parse_and_create_reject_invalid_calendar_values() {
    assert_run(
        r#"
import { Console } from "std/process"
import { Date, Month } from "std/time"
import { Error } from "std"
import type { Array } from "std/collections"

async function parseFailure(promise: Promise<Date, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function createFailure(promise: Promise<Date, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []
  out.push(await parseFailure(Date.parse("not-a-date")))
  out.push(await parseFailure(Date.parse("")))
  out.push(await parseFailure(Date.parse("2024-2-29T12:00:00Z")))
  out.push(await parseFailure(Date.parse("2024-13-01T00:00:00Z")))
  out.push(await parseFailure(Date.parse("2024-02-30T00:00:00Z")))
  out.push(await parseFailure(Date.parse("2023-02-29T00:00:00Z")))
  out.push(await parseFailure(Date.parse("2024-02-29T24:00:00Z")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:60:00Z")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:60Z")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:00+15:00")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:00.123Z extra")))

  out.push(await createFailure(Date.create(2024, Month.February, 30)))
  out.push(await createFailure(Date.create(2023, Month.February, 29)))
  out.push(await createFailure(Date.create(2024, Month.April, 31)))
  out.push(await createFailure(Date.create(1900, Month.February, 29)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 24)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 0, 60)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 0, 0, 60)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 0, 0, 0, 1000)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 0, 0, 0, 0, 900)))
  out.push(await createFailure(Date.create(2024, Month.February, 29, 0, 0, 0, 0, -900)))

  const leap = await Date.create(2000, Month.February, 29)
  out.push(
    leap.getYear().toString() + "|" + leap.getMonth().toString() + "|" +
    leap.getDay().toString()
  )

  Console.info(out.join("\n"))
}

await main()
"#,
        "invalid ISO 8601 date-time\n\
         invalid ISO 8601 date-time\n\
         invalid ISO 8601 date-time\n\
         month must be between 1 and 12\n\
         day is outside the selected month\n\
         day is outside the selected month\n\
         hour must be between 0 and 23\n\
         minute must be between 0 and 59\n\
         second must be between 0 and 59\n\
         time zone offset is outside the legal range\n\
         invalid ISO 8601 date-time\n\
         day is outside the selected month\n\
         day is outside the selected month\n\
         day is outside the selected month\n\
         day is outside the selected month\n\
         hour must be between 0 and 23\n\
         minute must be between 0 and 59\n\
         second must be between 0 and 59\n\
         millisecond must be between 0 and 999\n\
         offsetMinutes is outside the legal range\n\
         offsetMinutes is outside the legal range\n\
         2000|2|29\n",
    );
}

#[test]
fn time_derivations_are_immutable_and_validate_components() {
    assert_run(
        r#"
import { Console } from "std/process"
import { Date, Month } from "std/time"
import type { Array } from "std/collections"

async function rejection(promise: Promise<Date, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error) {
    return "rejected"
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []
  const base = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, 480)

  const plusOne = base.addMilliseconds(1000)
  const minusOne = base.addMilliseconds(-1)
  out.push(
    (plusOne.getTimestamp() - base.getTimestamp()).toString() + "|" +
    (minusOne.getTimestamp() - base.getTimestamp()).toString() + "|" +
    plusOne.getSecond().toString() + "|" + minusOne.getMillisecond().toString() + "|" +
    base.getSecond().toString() + "|" + base.getMillisecond().toString()
  )

  const nextYear = await base.withYear(2028)
  out.push(
    nextYear.getYear().toString() + "|" + nextYear.getMonth().toString() + "|" +
    nextYear.getDay().toString() + "|" + nextYear.getHour().toString() + "|" +
    nextYear.getTimezoneOffsetMinutes().toString() + "|" + base.getYear().toString()
  )
  out.push(await rejection(base.withYear(2023)))
  out.push(await rejection(base.withYear(2100)))

  const march = await base.withMonth(Month.March)
  out.push(
    march.getMonth().toString() + "|" + march.getDay().toString() + "|" +
    march.getHour().toString() + "|" + march.toIsoString()
  )
  out.push(await rejection(base.withDay(30)))
  const day28 = await base.withDay(28)
  out.push(
    day28.getDay().toString() + "|" + day28.getMonth().toString() + "|" +
    day28.getHour().toString()
  )
  const january31 = await Date.create(2024, Month.January, 31, 0, 0, 0, 0, 0)
  out.push(await rejection(january31.withMonth(Month.February)))
  out.push(await rejection(january31.withMonth(Month.April)))
  const march31 = await january31.withMonth(Month.March)
  out.push(march31.getMonth().toString() + "|" + march31.getDay().toString())

  const six = await base.withHour(6)
  out.push(
    six.toIsoString() + "|" + six.getHour().toString() + "|" +
    six.getTimezoneOffsetMinutes().toString()
  )
  out.push(await rejection(base.withHour(24)))
  out.push(await rejection(base.withHour(-1)))

  const minute = await base.withMinute(0)
  out.push(minute.getMinute().toString() + "|" + minute.getSecond().toString())
  out.push(await rejection(base.withMinute(60)))

  const second = await base.withSecond(0)
  out.push(second.getSecond().toString() + "|" + second.getMillisecond().toString())
  out.push(await rejection(base.withSecond(60)))

  const milli = await base.withMillisecond(0)
  out.push(milli.getMillisecond().toString() + "|" + milli.getSecond().toString())
  out.push(await rejection(base.withMillisecond(1000)))
  out.push(await rejection(base.withMillisecond(-1)))

  const utc = base.toUtc()
  out.push(
    base.equals(utc).toString() + "|" + base.equals(plusOne).toString() + "|" +
    base.hashCode().equals(utc.hashCode()).toString() + "|" +
    base.compareTo(utc).toString() + "|" + base.compareTo(plusOne).toString() + "|" +
    plusOne.compareTo(base).toString() + "|" + (base == utc).toString()
  )

  Console.info(out.join("\n"))
}

await main()
"#,
        "1000|-1|57|788|56|789\n\
         2028|2|29|12|-480|2024\n\
         rejected\n\
         rejected\n\
         3|29|12|2024-03-29T04:34:56.789Z\n\
         rejected\n\
         28|2|12\n\
         rejected\n\
         rejected\n\
         3|31\n\
         2024-02-28T22:34:56.789Z|6|-480\n\
         rejected\n\
         rejected\n\
         0|56\n\
         rejected\n\
         0|789\n\
         rejected\n\
         0|56\n\
         rejected\n\
         rejected\n\
         true|false|true|1|0|2|true\n",
    );
}

// ---------------------------------------------------------------------------
// std/encoding (v1.15.10)
// ---------------------------------------------------------------------------

const ENCODING_HELPERS: &str = r#"
function compact(value: JsonValue): String {
  return match (value) {
    JsonValue.Null() => "null",
    JsonValue.Boolean(flag) => flag ? "true" : "false",
    JsonValue.Number(number) => number.toString(),
    JsonValue.String(text) => "\"" + text + "\"",
    JsonValue.Array(items) => {
      const parts: Array<String> = []
      for (const item of items) {
        parts.push(compact(item))
      }
      "[" + parts.join(",") + "]"
    },
    JsonValue.Object(entries) => {
      const parts: Array<String> = []
      for (const [key, entry] of entries) {
        parts.push("\"" + key + "\":" + compact(entry))
      }
      "{" + parts.join(",") + "}"
    },
  }
}

function describe(value: JsonValue): String {
  return match (value) {
    JsonValue.Null() => "null",
    JsonValue.Boolean(flag) => "bool:" + flag.toString(),
    JsonValue.Number(number) => "num:" + number.toString(),
    JsonValue.String(text) => "str:" + text,
    JsonValue.Array(items) => "arr:" + items.length.toString(),
    JsonValue.Object(entries) => "obj:" + entries.size.toString(),
  }
}

function bytesText(bytes: Array<Int.UInt8>): String {
  const parts: Array<String> = []
  for (const byte of bytes) {
    parts.push(byte.toString())
  }
  return parts.join(",")
}
"#;

fn encoding_source(body: &str) -> String {
    format!(
        r#"
import {{ Console }} from "std/process"
import {{ Json, JsonValue, Base64, TextEncoding }} from "std/encoding"
import {{ Map, Set }} from "std/collections"
import {{ Error }} from "std"
import type {{ Array }} from "std/collections"
{ENCODING_HELPERS}
{body}
"#
    )
}

#[test]
fn encoding_json_values_parse_and_stringify() {
    let source = encoding_source(
        r#"
async function main(): Promise<void, Error> {
  const out: Array<String> = []

  const entries = new Map<String, JsonValue>()
  entries.set("a", JsonValue.Null())
  const arrayItems: Array<JsonValue> = [JsonValue.Number(1.5), JsonValue.String("x")]
  out.push(
    describe(JsonValue.Null()) + "|" +
    describe(JsonValue.Boolean(true)) + "|" +
    describe(JsonValue.Number(1.5)) + "|" +
    describe(JsonValue.String("hi")) + "|" +
    describe(JsonValue.Array(arrayItems)) + "|" +
    describe(JsonValue.Object(entries)) + "|" +
    entries.size.toString() + "|" + entries.has("a").toString()
  )

  const parsed = await Json.parse("{\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}")
  out.push(compact(parsed))
  const root = match (parsed) {
    JsonValue.Object(value) => value,
    _ => new Map<String, JsonValue>(),
  }
  out.push(
    root.size.toString() + ":" + root.has("count").toString() + ":" +
    root.has("missing").toString() + ":" + compact(root.getOrInsert("ratio", JsonValue.Null()))
  )

  out.push(await Json.stringify(parsed))
  out.push(await Json.stringify(JsonValue.Null()))
  out.push(await Json.stringify(JsonValue.Array(arrayItems)))
  out.push(await Json.stringify(JsonValue.Number(1.5)))
  out.push(await Json.stringify(parsed, 0))
  out.push(await Json.stringify(parsed, -3))

  const nestedEntries = new Map<String, JsonValue>()
  const pairs: Array<JsonValue> = [JsonValue.Number(1.0), JsonValue.Number(2.0)]
  nestedEntries.set("a", JsonValue.Array(pairs))
  nestedEntries.set("b", JsonValue.Boolean(false))
  const indented = await Json.stringify(JsonValue.Object(nestedEntries), 2)

  const emptyItems: Array<JsonValue> = []
  const emptyEntries = new Map<String, JsonValue>()
  const emptyText = await Json.stringify(JsonValue.Array(emptyItems), 2)
  const emptyObjectText = await Json.stringify(JsonValue.Object(emptyEntries), 2)

  const wideEntries = new Map<String, JsonValue>()
  wideEntries.set("k", JsonValue.Number(1.0))
  const wideText = await Json.stringify(JsonValue.Object(wideEntries), 12)

  const stringified = JsonValue.String("line\nbreak")
  const stringText = await Json.stringify(stringified)

  Console.info(out.join("\n"))
  Console.info(indented)
  Console.info(emptyText + "|" + emptyObjectText)
  Console.info(wideText)
  Console.info(stringText)
}

await main()
"#,
    );
    assert_run(
        &source,
        "null|bool:true|num:1.5|str:hi|arr:2|obj:1|1|true\n\
         {\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
         3:true:false:1.5\n\
         {\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
         null\n\
         [1.5,\"x\"]\n\
         1.5\n\
         {\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
         {\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
         {\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": false\n}\n\
         []|{}\n\
         {\n            \"k\": 1\n}\n\
         \"line\\nbreak\"\n",
    );
}

#[test]
fn encoding_json_rejects_invalid_input_and_cycles() {
    let source = encoding_source(
        r#"
async function parseFailure(promise: Promise<JsonValue, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function stringifyFailure(promise: Promise<String, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []
  out.push(await parseFailure(Json.parse("{")))
  out.push(await parseFailure(Json.parse("")))
  out.push(await parseFailure(Json.parse("nope")))
  out.push(await parseFailure(Json.parse("{\"a\":}")))
  out.push(await stringifyFailure(Json.stringify(JsonValue.Number(Float.getNaN()))))
  out.push(await stringifyFailure(Json.stringify(JsonValue.Number(Float.getPositiveInfinity()))))
  out.push(await stringifyFailure(Json.stringify(JsonValue.Number(Float.getNegativeInfinity()))))

  const cyclicItems: Array<JsonValue> = []
  const cyclicArray = JsonValue.Array(cyclicItems)
  cyclicItems.push(cyclicArray)
  out.push(await stringifyFailure(Json.stringify(cyclicArray)))

  const cyclicEntries = new Map<String, JsonValue>()
  const cyclicObject = JsonValue.Object(cyclicEntries)
  cyclicEntries.set("self", cyclicObject)
  out.push(await stringifyFailure(Json.stringify(cyclicObject)))

  const sharedEntries = new Map<String, JsonValue>()
  const sharedValue = JsonValue.Number(1.0)
  sharedEntries.set("a", sharedValue)
  sharedEntries.set("b", sharedValue)
  out.push(await Json.stringify(JsonValue.Object(sharedEntries)))

  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_run(
        &source,
        "invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         JSON cannot serialize non-finite numbers\n\
         JSON cannot serialize non-finite numbers\n\
         JSON cannot serialize non-finite numbers\n\
         cyclic JsonValue cannot be serialized\n\
         cyclic JsonValue cannot be serialized\n\
         {\"a\":1,\"b\":1}\n",
    );
}

#[test]
fn encoding_base64_and_text_round_trip() {
    let source = encoding_source(
        r#"
async function main(): Promise<void, Error> {
  const out: Array<String> = []
  const empty: Array<Int.UInt8> = []
  const hi: Array<Int.UInt8> = [104, 105]
  const one: Array<Int.UInt8> = [102]
  const two: Array<Int.UInt8> = [102, 111]
  const three: Array<Int.UInt8> = [102, 111, 111]
  const binary: Array<Int.UInt8> = [251, 255, 254]

  out.push(
    Base64.encode(hi) + "|" +
    Base64.encode(hi, Base64.Alphabet.Standard) + "|" +
    Base64.encode(hi, Base64.Alphabet.UrlSafe) + "|" +
    Base64.encode(empty) + "|" +
    Base64.encode(one) + "|" +
    Base64.encode(two) + "|" +
    Base64.encode(three) + "|" +
    Base64.encode(binary) + "|" +
    Base64.encode(binary, Base64.Alphabet.UrlSafe)
  )

  out.push(bytesText(await Base64.decode("")))
  out.push(bytesText(await Base64.decode("aGk=")))
  out.push(bytesText(await Base64.decode("Zg==")))
  out.push(bytesText(await Base64.decode("Zm8=")))
  out.push(bytesText(await Base64.decode("Zm9v")))
  out.push(bytesText(await Base64.decode("+//+")))
  out.push(bytesText(await Base64.decode("+//+", Base64.Alphabet.Standard)))
  out.push(bytesText(await Base64.decode("-__-", Base64.Alphabet.UrlSafe)))
  out.push(
    bytesText(
      await Base64.decode(
        Base64.encode(binary, Base64.Alphabet.UrlSafe),
        Base64.Alphabet.UrlSafe,
      ),
    )
  )

  const textBytes = TextEncoding.encode("héllo")
  out.push(bytesText(textBytes))
  out.push(bytesText(TextEncoding.encode("")))
  out.push(bytesText(TextEncoding.encode("hi", TextEncoding.Utf8)))
  out.push(bytesText(TextEncoding.encode("😀")))
  out.push(await TextEncoding.decode(textBytes))
  out.push(await TextEncoding.decode(textBytes, TextEncoding.Utf8))
  out.push(await TextEncoding.decode(empty))
  const emojiBytes = TextEncoding.encode("a😀b")
  out.push(bytesText(emojiBytes) + "|" + await TextEncoding.decode(emojiBytes))

  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_run(
        &source,
        "aGk=|aGk=|aGk=||Zg==|Zm8=|Zm9v|+//+|-__-\n\
         \n\
         104,105\n\
         102\n\
         102,111\n\
         102,111,111\n\
         251,255,254\n\
         251,255,254\n\
         251,255,254\n\
         251,255,254\n\
         104,195,169,108,108,111\n\
         \n\
         104,105\n\
         240,159,152,128\n\
         héllo\n\
         héllo\n\
         \n\
         97,240,159,152,128,98|a😀b\n",
    );
}

#[test]
fn encoding_base64_and_text_reject_malformed_input() {
    let source = encoding_source(
        r#"
async function bytesFailure(promise: Promise<Array<Int.UInt8>, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function textFailure(promise: Promise<String, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []
  out.push(await bytesFailure(Base64.decode("a")))
  out.push(await bytesFailure(Base64.decode("aGk")))
  out.push(await bytesFailure(Base64.decode("aGk$")))
  out.push(await bytesFailure(Base64.decode("aG=k")))
  out.push(await bytesFailure(Base64.decode("AB==")))
  out.push(await bytesFailure(Base64.decode("a===")))
  out.push(await bytesFailure(Base64.decode("+/8=", Base64.Alphabet.UrlSafe)))
  out.push(await bytesFailure(Base64.decode("-__-", Base64.Alphabet.Standard)))
  out.push(await bytesFailure(Base64.decode("AB==", Base64.Alphabet.UrlSafe)))
  out.push(await bytesFailure(Base64.decode("A===")))

  const badByte: Array<Int.UInt8> = [255]
  const truncated: Array<Int.UInt8> = [195]
  const surrogate: Array<Int.UInt8> = [237, 160, 128]
  const overlong: Array<Int.UInt8> = [192, 175]
  out.push(await textFailure(TextEncoding.decode(badByte)))
  out.push(await textFailure(TextEncoding.decode(truncated)))
  out.push(await textFailure(TextEncoding.decode(surrogate)))
  out.push(await textFailure(TextEncoding.decode(overlong)))
  out.push(await textFailure(TextEncoding.decode(badByte, TextEncoding.Utf8)))

  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_run(
        &source,
        "invalid Base64 length\n\
         invalid Base64 length\n\
         invalid Base64 character\n\
         invalid Base64 padding\n\
         invalid Base64 padding bits\n\
         invalid Base64 padding\n\
         invalid Base64 character\n\
         invalid Base64 character\n\
         invalid Base64 padding bits\n\
         invalid Base64 padding\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n",
    );
}

// ---------------------------------------------------------------------------
// std/process (v1.15.11)
// ---------------------------------------------------------------------------

#[test]
fn process_console_streams_arguments_environment_and_directory() {
    let expected_cwd = std::env::current_dir()
        .expect("the test process should have a working directory")
        .display()
        .to_string();
    let expected_stdout = format!(
        "info-line\n\
         singleton:true\n\
         args:4:alpha,beta\n\
         env:hello\n\
         empty:[]\n\
         missing:missing\n\
         cwd:{expected_cwd}\n"
    );
    let source = r#"
import { Console, Process } from "std/process"

const process = Process.getCurrentProcess()
Console.info("info-line")
Console.warn("warn-line")
Console.error("error-line")
Console.info("singleton:" + (process === Process.getCurrentProcess()).toString())
const args = process.getArguments()
Console.info("args:" + args.length.toString() + ":" + args.slice(2).join(","))
const environment = process.getEnvironmentVariable("TSP_STD_MODULES_ENV")
Console.info("env:" + (environment === undefined ? "missing" : environment))
const emptyEnvironment = process.getEnvironmentVariable("TSP_STD_MODULES_EMPTY")
Console.info(
  "empty:" + (emptyEnvironment === undefined ? "missing" : "[" + emptyEnvironment + "]")
)
const missing = process.getEnvironmentVariable("TSP_STD_MODULES_MISSING_9F3C")
Console.info("missing:" + (missing === undefined ? "missing" : missing))
Console.info("cwd:" + process.getCurrentWorkingDirectory())
"#;
    assert_streams(
        source,
        &["alpha", "beta"],
        &[
            ("TSP_STD_MODULES_ENV", "hello"),
            ("TSP_STD_MODULES_EMPTY", ""),
        ],
        &["TSP_STD_MODULES_MISSING_9F3C"],
        &expected_stdout,
        "warn-line\nerror-line\n",
    );
}

#[test]
fn process_exit_terminates_with_requested_status() {
    assert_exit(
        r#"
import { Console, Process } from "std/process"

Console.info("default-before")
Process.getCurrentProcess().exit()
const unreachable: Int = 1 / 0
Console.info("after:" + unreachable.toString())
"#,
        0,
        "after:",
    );

    assert_exit(
        r#"
import { Console, Process } from "std/process"

Console.info("explicit-before")
Process.getCurrentProcess().exit(0)
const unreachable: Int = 1 / 0
Console.info("after:" + unreachable.toString())
"#,
        0,
        "after:",
    );

    assert_exit(
        r#"
import { Console, Process } from "std/process"

Console.info("failure-before")
Process.getCurrentProcess().exit(7)
const unreachable: Int = 1 / 0
Console.info("after:" + unreachable.toString())
"#,
        7,
        "after:",
    );
}
