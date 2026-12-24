use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tsp_backend_js::emit_module;

fn run_node(javascript: &str) -> std::process::Output {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-backend-js-int-float-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write generated JavaScript");
    let output = Command::new("node")
        .arg(&file)
        .output()
        .expect("node should be available when TSP_REQUIRE_NODE=1 is set");
    let _ = std::fs::remove_file(file);
    output
}

#[test]
fn executes_int_float_and_stdlib_runtime_semantics() {
    let source = r#"
import { Console } from "std/process"

async function rejectsInt(): Promise<Boolean, Error> {
  try {
    await Int.parse("not an integer")
    return false
  } catch (error) {
    return error instanceof Error
  }
}

async function rejectsFloat(): Promise<Boolean, Error> {
  try {
    await Float.parse("not a float")
    return false
  } catch (error) {
    return error instanceof Error
  }
}

async function rejectsRegExp(): Promise<Boolean, Error> {
  try {
    await RegExp.parse("[")
    return false
  } catch (error) {
    return error instanceof Error
  }
}

async function rejectsRegExpFlags(): Promise<Boolean, Error> {
  try {
    await RegExp.parse("a", "gg")
    return false
  } catch (error) {
    return error instanceof Error
  }
}

const div = 7 / 2
const negDiv = -7 / 2
const bitwise = ((1 << 4) | 3) ^ 1
const parsedInt = await Int.parse("101xyz", 2)
const parsedFloat = await Float.parse(" -1.25e2ms")
const parsedRegExp = await RegExp.parse("^" + RegExp.escape("a.b") + "$")
const searchRegExp = await RegExp.parse("b")
const int8Min = Int.Int8.getMinValue()
const uint64Max = Int.UInt64.getMaxValue()
const nan = Float.getNaN()
const positiveInfinity = Float.getPositiveInfinity()
const negativeInfinity = Float.getNegativeInfinity()

Console.info(div.toString() + " " + negDiv.toString() + " " + bitwise.toString())
Console.info(parsedInt.toString() + " " + parsedFloat.toString() + " " + parsedRegExp.test("a.b").toString())
Console.info(int8Min.toString() + " " + uint64Max.toString(16))
Console.info((42).toFloat().toString() + " " + (7.9).toInt().toString() + " " + (1.1).toFloat32().toString())
Console.info(
  nan.isNaN().toString() + " " + nan.isFinite().toString() + " " + (1.0).isInteger().toString() + " " +
  positiveInfinity.isFinite().toString() + " " + negativeInfinity.isNaN().toString()
)
Console.info(
  (await rejectsInt()).toString() + " " + (await rejectsFloat()).toString() + " " +
  (await rejectsRegExp()).toString() + " " + (await rejectsRegExpFlags()).toString()
)
Console.info(
  "abc".charCodeAt(1).toString() + " " + ("abc".charCodeAt(3) === undefined).toString() + " " +
  "😀".codePointAt(0).toString() + " " + ("😀".codePointAt(2) === undefined).toString()
)
Console.info(
  "abc".charAt(1) + " " + "abc".startsWith("a", 0).toString() + " " +
  "abc".endsWith("c", 3).toString() + " " + "abc".includes("b", 1).toString()
)
Console.info(
  "abc".indexOf("b", 0).toString() + " " + "ababa".lastIndexOf("a", 4).toString() + " " +
  "abc".search(searchRegExp).toString() + " " + "a,b,c".split(",", 2).length.toString()
)
Console.info("7".padStart(4, "ab") + " " + "7".padEnd(4, "ab"))
"#;

    let javascript = emit_module(source, std::path::Path::new("int-float-runtime.tsp"))
        .unwrap_or_else(|diagnostics| panic!("emission failed: {diagnostics:#?}"));
    let output = run_node(&javascript);
    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "node failed with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\n{javascript}",
        output.status
    );
    assert_eq!(
        stdout,
        "3 -3 18\n5 -125 true\n-128 ffffffffffffffff\n42 7 1.100000023841858\ntrue false true false false\ntrue true true true\n98 true 128512 true\nb true true true\n1 4 1 2\naba7 7aba\n"
    );
    assert!(
        !stdout.contains("n\n") && !stdout.contains("n "),
        "Console.info exposed a BigInt suffix:\n{stdout}"
    );

    for expression in [
        "export const value = 1 / 0",
        "export const value = Int.getMinValue() / -1",
        "export const value = Int.getMaxValue() + 1",
        "export const value = Int.getMaxValue() * 2",
        "export const value = (128).toInt8()",
        "export const value = Float.getNaN().toInt()",
        "export const value = Float.getPositiveInfinity().toInt()",
        "export const value = Float.getNegativeInfinity().toInt()",
    ] {
        let javascript = emit_module(expression, std::path::Path::new("int-trap.tsp"))
            .unwrap_or_else(|diagnostics| panic!("trap source failed to emit: {diagnostics:#?}"));
        let output = run_node(&javascript);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains("Trap"),
            "expected a runtime Trap for `{expression}`\nstatus: {}\nstderr:\n{stderr}\n{javascript}",
            output.status
        );
    }
}
