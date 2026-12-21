use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tsp_backend_native::{emit_module, emit_project};

fn run_native(llvm_ir: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let stem = std::env::temp_dir().join(format!(
        "tsp-backend-native-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    let ir_path = stem.with_extension("ll");
    let binary_path = if cfg!(windows) {
        stem.with_extension("exe")
    } else {
        stem.with_extension("bin")
    };

    std::fs::write(&ir_path, llvm_ir).expect("should write the generated LLVM IR");
    let compiler = std::env::var_os("TSP_CLANG").unwrap_or_else(|| OsString::from("clang"));
    let mut command = Command::new(&compiler);
    command
        .arg("-Wno-override-module")
        .arg("-O2")
        .arg(&ir_path)
        .arg("-o")
        .arg(&binary_path);
    #[cfg(all(unix, not(target_os = "macos")))]
    command.arg("-lm");

    let link = command.output();
    let _ = std::fs::remove_file(&ir_path);

    let link = match link {
        Ok(link) => link,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NATIVE_CLANG").is_some() {
                panic!("TSP_REQUIRE_NATIVE_CLANG is set but `clang` was not found: {error}");
            }
            eprintln!("skipping native integration assertion: `clang` was not found");
            let _ = std::fs::remove_file(&binary_path);
            return None;
        }
        Err(error) => panic!("failed to run clang: {error}"),
    };
    if !link.status.success() {
        let _ = std::fs::remove_file(&binary_path);
        panic!(
            "clang failed with {}\nstderr:\n{}\nLLVM IR:\n{}",
            link.status,
            String::from_utf8_lossy(&link.stderr),
            llvm_ir
        );
    }

    let mut child = Command::new(&binary_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the linked binary should be executable");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait().expect("failed to poll child process") {
            Some(_) => break,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&binary_path);
                panic!("native test binary timed out after 5s");
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let output = child.wait_with_output();
    let _ = std::fs::remove_file(&binary_path);

    Some(output.expect("failed to collect native binary output"))
}

fn normalize_stdout(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if cfg!(windows) {
        text.replace("\r\n", "\n")
    } else {
        text.into_owned()
    }
}

fn assert_native_stdout(source: &str, expected: &str) {
    let assembly = emit_module(source, Path::new("in-memory-test.tsp")).unwrap();
    let Some(output) = run_native(&assembly) else {
        return;
    };

    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(normalize_stdout(&output.stdout), expected);
}

fn assert_native_project_stdout(files: &[(&str, &str)], entry: &str, expected: &str) {
    static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let seq = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tsp-native-project-{}-{unique}-{seq}",
        std::process::id(),
    ));
    std::fs::create_dir_all(&root).expect("should create temp project dir");
    for &(rel_path, content) in files {
        let full = root.join(rel_path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("should create parent dir");
        }
        std::fs::write(&full, content).expect("should write project file");
    }

    let ir = emit_project(&root, entry).unwrap();
    let _ = std::fs::remove_dir_all(&root);

    let Some(output) = run_native(&ir) else {
        return;
    };
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(normalize_stdout(&output.stdout), expected);
}

#[test]
fn preserves_unicode_string_construction() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.log(
  String.fromCharCode(0x41, 0x20, 0x20AC) + "|" +
  String.fromCharCode(0xD83D, 0xDE00) + "|" +
  String.fromCodePoint(0x41, 0x20, 0x20AC, 0x1F600)
)
"#,
        "A €|😀|A €😀\n",
    );
}

#[test]
fn formats_string_raw_templates_and_substitutions() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import type { IndexedArraySource } from "std/collections"

class Template {
  constructor(public raw: String[]) {}
}

let template = new Template(["a\\n", "b", "c"])
Console.log(String.raw(template, 7, true))
Console.log(String.raw(template, "x"))

class Source implements IndexedArraySource<String> {
  constructor(private values: String[]) {}

  get length(): Int {
    return this.values.length
  }

  get(index: Int): String {
    return this.values[index]
  }
}

class SourceTemplate {
  constructor(public raw: Source) {}
}

let sourceTemplate = new SourceTemplate(new Source(["x", "y"]))
Console.log(String.raw(sourceTemplate, 9))
"#,
        "a\\n7btruec\na\\nxbc\nx9y\n",
    );
}

#[test]
fn calls_int_and_boolean_protocols_on_primitives() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

function receiver(): Int {
  Console.log("receiver")
  return 7
}
function operand(): Int {
  Console.log("operand")
  return 2
}

Console.log(receiver().add(operand()).subtract(3).multiply(5).divide(2).remainder(4).exponentiate(3))
Console.log((85).bitwiseAnd(15), (80).bitwiseOr(5), (85).bitwiseXor(15))
Console.log((1).leftShift(10), (-16).rightShift(2), (-16).unsignedRightShift(2))
Console.log((5).positive(), (5).negate(), (5).bitwiseNot())
Console.log((7).equals(7), (7).equals(2), (7).hashCode() == (7).hashCode())
Console.log((-1).compareTo(1) == Ordering.Less, (1).compareTo(1) == Ordering.Equal, (2).compareTo(1) == Ordering.Greater)
Console.log(true.not(), false.not().not(), true.equals(false), false.equals(false))
Console.log(true.hashCode() == true.not().not().hashCode())
"#,
        "receiver\noperand\n27\n5 85 90\n1024 -4 4611686018427387900\n5 -5 -6\ntrue false true\ntrue true true\nfalse false false true\ntrue\n",
    );
}

#[test]
fn calls_float_protocols_with_ieee_equality_and_ordering() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

let nan = Float.getNaN()
let infinity = Float.getPositiveInfinity()
let zero = 0.0
let negative = zero.negate()
Console.log((1.5).add(2.5).subtract(1).multiply(2.5).divide(1.5).remainder(3.0).exponentiate(2.0))
Console.log(nan.equals(nan), nan == nan, zero.equals(negative), zero.hashCode() == negative.hashCode())
Console.log((1.0).divide(negative).equals(Float.getNegativeInfinity()))
Console.log(nan.compareTo(infinity) == Ordering.Unordered, infinity.compareTo(nan) == Ordering.Unordered)
Console.log(zero.compareTo(negative) == Ordering.Equal, infinity.compareTo(negative) == Ordering.Greater)
Console.log((1.5).positive().compareTo(2) == Ordering.Less, nan < zero, nan >= zero)
"#,
        "4\nfalse false true true\ntrue\ntrue true\ntrue true\ntrue false false\n",
    );
}

#[test]
fn calls_string_protocols_with_utf16_order_and_code_point_iteration() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { IteratorResult } from "std/collections"
import { Ordering } from "std/operator"

let text = "A".add("é😀")
let same = String.fromCodePoint(65, 233, 128512)
Console.log(text.equals(same), text.equals("Aé"), text.hashCode() == same.hashCode())
Console.log(text.get(1), text[1], "".compareTo(text) == Ordering.Less)
Console.log("😀".compareTo("\ue000") == Ordering.Less, "😀" < "\ue000", text.compareTo(same) == Ordering.Equal)
let one = text.iterator()
let two = text.iterator()
const first = (): String => {
  return match (one.next()) {
    IteratorResult.Yield(value) => value,
    IteratorResult.Done(_) => "done",
  }
}
Console.log(first(), first())
let rest = ""
for (const value of one) {
  rest = rest.add(value)
}
Console.log(rest, first(), first())
let replay = ""
for (const value of two) {
  replay = replay.add("[").add(value).add("]")
}
Console.log(replay)
Console.log(match ("".iterator().next()) {
  IteratorResult.Yield(_) => "unexpected",
  IteratorResult.Done(_) => "done"
})
"#,
        "true false true\né é true\ntrue true true\nA é\n😀 done done\n[A][é][😀]\ndone\n",
    );
}

#[test]
fn formats_error_with_current_fields_and_preserves_cause() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Derived extends Error {
  constructor(cause: Error) {
    super("derived", cause)
    this.name = ""
  }
}
function format(error: Error): String {
  return error.toString()
}

let cause = new Error("root")
let error = new Error("outer", cause)
Console.log(format(error), error.cause == cause)
error.name = ""
Console.log("[" + error.toString() + "]")
error.message = ""
Console.log("[" + error.toString() + "]")
error.name = "Custom"
Console.log(format(error), format(new Error()))
let child = new Derived(cause)
Console.log(format(child), child.cause == cause)
error.cause = undefined
Console.log(error.cause == undefined)
"#,
        "Error: outer true\n[outer]\n[]\nCustom Error\nderived true\ntrue\n",
    );
}

#[test]
fn dispatches_top_level_function_overloads_without_duplicate_symbols() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function pick(value: Int): String {
  return "int"
}

function pick(value: String): String {
  return "string"
}

Console.log(pick(1))
Console.log(pick("a"))
"#,
        "int\nstring\n",
    );
}

#[test]
fn traps_on_invalid_unicode_code_points() {
    let assembly = emit_module(
        r#"import { Console } from "std/process"
Console.log(String.fromCodePoint(0x110000))
"#,
        Path::new("invalid-code-point.tsp"),
    )
    .expect("invalid code point is a runtime failure");
    let Some(output) = run_native(&assembly) else {
        return;
    };
    assert!(!output.status.success(), "invalid code point must trap");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("invalid Unicode code point"),
        "stdout should describe the invalid code point: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn runs_for_loop_with_continue_and_break() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  for (let i = 0; i < 5; i = i + 1) {
    if (i == 2) {
      continue
    }
    if (i == 4) {
      break
    }
    Console.log("tick")
  }
  Console.log("done")
}

main()
"#,
        "tick\ntick\ntick\ndone\n",
    );
}

#[test]
fn runs_while_loop_with_continue() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let i = 0
  while (i < 4) {
    i = i + 1
    if (i == 3) {
      continue
    }
    Console.log("tick")
  }
}

main()
"#,
        "tick\ntick\ntick\n",
    );
}

#[test]
fn runs_nested_loops_with_break_and_continue() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  for (let i = 0; i < 3; i = i + 1) {
    for (let j = 0; j < 3; j = j + 1) {
      if (j == 1) {
        continue
      }
      if (i == 2) {
        break
      }
      Console.log("cell")
    }
  }
  Console.log("done")
}

main()
"#,
        "cell\ncell\ncell\ncell\ndone\n",
    );
}

#[test]
fn runs_number_to_string_in_loop() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  for (let i = 0; i < 3; i++) {
    Console.log(i.toString())
  }
}

main()
"#,
        "0\n1\n2\n",
    );
}

#[test]
fn runs_update_expression_loops() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let i = 0
  for (; i < 3; i++) {
    i++
  }
  Console.log("postfix done")
  let j = 0
  while (j < 3) {
    j += 1
  }
  Console.log("compound done")
}

main()
"#,
        "postfix done\ncompound done\n",
    );
}

#[test]
fn runs_64bit_integer_literals() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log((0).toString())
  Console.log((-1).toString())
  Console.log((65535).toString())
  Console.log((65536).toString())
  Console.log((100000).toString())
  Console.log((-100000).toString())
  Console.log((1000000000).toString())
  Console.log((9007199254740991).toString())
}

main()
"#,
        "0\n-1\n65535\n65536\n100000\n-100000\n1000000000\n9007199254740991\n",
    );
}

#[test]
fn runs_unary_and_power_and_negative_div_rem() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log((~0).toString())
  Console.log((~(-1)).toString())
  Console.log((~5).toString())
  Console.log((+(-5)).toString())
  Console.log((-(-5)).toString())
  Console.log((!true).toString())
  Console.log((!false).toString())
  Console.log((-7 / 2).toString())
  Console.log((-7 % 2).toString())
  Console.log((2 ** 0).toString())
  Console.log((2 ** 10).toString())
  Console.log((3 ** 4).toString())
}

main()
"#,
        "-1\n0\n-6\n-5\n5\nfalse\ntrue\n-3\n-1\n1\n1024\n81\n",
    );
}

#[test]
fn runs_bitwise_and_shifts() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log((85 & 15).toString())
  Console.log((80 | 5).toString())
  Console.log((85 ^ 15).toString())
  Console.log((1 << 10).toString())
  Console.log(((-16) >> 2).toString())
  if ((-16) >>> 2 > 0) {
    Console.log("positive")
  } else {
    Console.log("not positive")
  }
}

main()
"#,
        "5\n85\n90\n1024\n-4\npositive\n",
    );
}

#[test]
fn runs_short_circuit_logical_operators() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function side(): boolean {
  Console.log("SIDE")
  return true
}

function main(): void {
  let a = false && side()
  let b = true || side()
  let c = true && side()
  let d = false || side()
  Console.log(a.toString() + "," + b.toString() + "," + c.toString() + "," + d.toString())
}

main()
"#,
        "SIDE\nSIDE\nfalse,true,true,true\n",
    );
}

#[test]
fn runs_all_compound_assignments() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a = 10
  a += 5
  Console.log(a.toString())
  a -= 3
  Console.log(a.toString())
  a *= 2
  Console.log(a.toString())
  a /= 4
  Console.log(a.toString())
  a %= 3
  Console.log(a.toString())
  a **= 2
  Console.log(a.toString())
  a &= 6
  Console.log(a.toString())
  a |= 1
  Console.log(a.toString())
  a ^= 3
  Console.log(a.toString())
  a <<= 2
  Console.log(a.toString())
  a >>= 1
  Console.log(a.toString())
  a >>>= 1
  Console.log(a.toString())
  let flag = true
  flag &&= false
  Console.log(flag.toString())
  flag ||= true
  Console.log(flag.toString())
  let missing: null = null
  missing ??= "default"
  Console.log(missing)
}

main()
"#,
        "15\n12\n24\n6\n0\n0\n0\n1\n2\n8\n4\n2\nfalse\ntrue\ndefault\n",
    );
}

#[test]
fn runs_int_literals_and_ops() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a: Int = 0
  let b: Int = 42
  let c: Int = -100
  let d: Int = 1_000_000
  let h: Int = 0xff
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
  Console.log(d.toString())
  Console.log(h.toString())
  Console.log((b + 8).toString())
  Console.log((d - 1).toString())
  Console.log((6 * 7).toString())
  Console.log((100 / 3).toString())
  Console.log((100 % 3).toString())
  Console.log((2 ** 10).toString())
  Console.log((h & 0x0f).toString())
  Console.log((1 << 8).toString())
  Console.log((b == 42).toString())
  Console.log((b < 100).toString())
  Console.log((b != 42).toString())
}

main()
"#,
        "0\n42\n-100\n1000000\n255\n50\n999999\n42\n33\n1\n1024\n15\n256\ntrue\ntrue\nfalse\n",
    );
}

#[test]
fn runs_string_comparisons() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let s = "ab" + "c"
  Console.log(("abc" === s).toString())
  Console.log(("abc" !== "abd").toString())
  Console.log(("abc" === "abd").toString())
  Console.log(("a" < "b").toString())
  Console.log(("b" < "a").toString())
  Console.log(("ab" <= "ab").toString())
  Console.log(("z" > "a").toString())
  Console.log(("b" >= "b").toString())
}

main()
"#,
        "true\ntrue\nfalse\ntrue\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn runs_null_undefined_and_as_casts() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(null)
  Console.log(undefined)
  let x = null ?? 42
  Console.log(x.toString())
  let y = undefined ?? "hi"
  Console.log(y)
  let z = (42 as number) + 8
  Console.log(z.toString())
}

main()
"#,
        "null\nundefined\n42\nhi\n50\n",
    );
}

#[test]
fn runs_float_arithmetic_comparisons_and_compound_assign() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function half(n: number): number {
  return n / 2.0
}

function main(): void {
  Console.log((3.5 + 1.5).toString())
  Console.log((-2.25 + 1e2).toString())
  Console.log((10 + 0.5).toString())
  Console.log((7 / 2.0).toString())
  Console.log((2.5 * 4).toString())
  Console.log((5.5 % 2.0).toString())
  Console.log((2.0 ** 3).toString())
  Console.log((0.5 - 3.5).toString())
  Console.log((1.5 < 2.0).toString())
  Console.log((2.5 > 2.5).toString())
  Console.log((2.5 >= 2.5).toString())
  Console.log((1.5 == 1.5).toString())
  Console.log((1.5 != 2.0).toString())
  let f = 1.5
  f += 2.5
  Console.log(f.toString())
  f *= 2
  Console.log(f.toString())
  f /= 4
  Console.log(f.toString())
  Console.log(half(7).toString())
  Console.log(half(3.5).toString())
}

main()
"#,
        "5\n97.75\n10.5\n3.5\n10\n1.5\n8\n-3\ntrue\nfalse\ntrue\ntrue\ntrue\n4\n8\n2\n3.5\n1.75\n",
    );
}

#[test]
fn runs_conditional_expression_with_number_branches() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let n = 7
  Console.log(n > 5 ? 100 : 200)
  Console.log(n > 10 ? 100 : 200)
  Console.log(true ? 1 : 2)
  Console.log(false ? 1 : 2)
  Console.log(0 ? 10 : 20)
  Console.log(1 ? 10 : 20)
}

main()
"#,
        "100\n200\n1\n2\n20\n10\n",
    );
}

#[test]
fn runs_conditional_expression_with_string_and_bool_branches() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(3 > 2 ? "yes" : "no")
  Console.log(1 > 2 ? "yes" : "no")
  let flag = 5 > 1 ? true : false
  Console.log(flag)
  Console.log(5 > 1 ? true : false)
}

main()
"#,
        "yes\nno\ntrue\ntrue\n",
    );
}

#[test]
fn runs_conditional_nested_in_expression() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a = 3
  let b = 8
  let bigger = a > b ? a : b
  Console.log((bigger + 1).toString())
  Console.log((a > b ? a : b) * 2 > 10 ? "big" : "small")
}

main()
"#,
        "9\nbig\n",
    );
}

#[test]
fn runs_array_and_string_length() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let arr = [1, 2, 3]
  Console.log(arr.length.toString())
  let empty = []
  Console.log(empty.length.toString())
  Console.log("hello".length.toString())
  Console.log("".length.toString())
  Console.log([10, 20].length.toString())
}

main()
"#,
        "3\n0\n5\n0\n2\n",
    );
}

#[test]
fn runs_console_log_with_multiple_mixed_arguments() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log("a", "b", 42, true, null, 3.5)
  Console.log("only")
  Console.log(1, 2, 3)
  Console.log(true, false)
  Console.log("x", 1.25)
}

main()
"#,
        "a b 42 true null 3.5\nonly\n1 2 3\ntrue false\nx 1.25\n",
    );
}

#[test]
fn runs_console_log_with_no_arguments_prints_blank_line() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log()
  Console.log("after")
  Console.log()
  Console.log()
}

main()
"#,
        "\nafter\n\n\n",
    );
}

#[test]
fn runs_array_push_appends_and_grows() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let p = [1]
  p.push(2)
  p.push(3)
  p.push(4)
  Console.log(p.length.toString())
  Console.log(p[3].toString())
  Console.log(p[0].toString())
}

main()
"#,
        "4\n4\n1\n",
    );
}

#[test]
fn runs_array_push_forces_reallocation_past_initial_capacity() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let p = [1, 2, 3, 4, 5, 6, 7, 8]
  p.push(9)
  p.push(10)
  Console.log(p.length.toString())
  Console.log(p[8].toString())
  Console.log(p[9].toString())
  Console.log(p[0].toString())
}

main()
"#,
        "10\n9\n10\n1\n",
    );
}

#[test]
fn runs_array_index_read_and_write() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a = [10, 20, 30]
  Console.log(a[0].toString())
  Console.log(a[1].toString())
  Console.log(a[2].toString())
  a[1] = 99
  Console.log(a[1].toString())
  a[0] = a[2]
  Console.log(a[0].toString())
}

main()
"#,
        "10\n20\n30\n99\n30\n",
    );
}

#[test]
fn runs_for_of_over_array_sums_elements() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a = [10, 20, 30]
  let total = 0
  for (let v of a) {
    total = total + v
  }
  Console.log(total.toString())
}

main()
"#,
        "60\n",
    );
}

#[test]
fn runs_for_of_over_empty_array_does_not_iterate() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let empty = []
  let count = 0
  for (let v of empty) {
    count = count + 1
  }
  Console.log(count.toString())
  Console.log("done")
}

main()
"#,
        "0\ndone\n",
    );
}

#[test]
fn runs_for_of_break_and_continue() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a = [1, 2, 3, 4, 5]
  for (let v of a) {
    if (v == 2) {
      continue
    }
    if (v == 4) {
      break
    }
    Console.log(v.toString())
  }
}

main()
"#,
        "1\n3\n",
    );
}

#[test]
fn runs_push_then_read_back_then_length() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let p = [1]
  p.push(2)
  p.push(3)
  Console.log(p[0].toString())
  Console.log(p[1].toString())
  Console.log(p[2].toString())
  Console.log(p.length.toString())
}

main()
"#,
        "1\n2\n3\n3\n",
    );
}

#[test]
fn runs_nested_arrays_length_and_index() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let inner = [7, 8]
  Console.log(inner.length.toString())
  let outer = [inner]
  Console.log(outer.length.toString())
  Console.log(outer[0].length.toString())
}

main()
"#,
        "2\n1\n2\n",
    );
}

#[test]
fn runs_string_char_at_extracts_bytes() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let s = "hello"
  Console.log(s.charAt(0))
  Console.log(s.charAt(4))
  Console.log(s.charAt(1) + s.charAt(1))
  Console.log(s.charAt(2) + s.charAt(2))
}

main()
"#,
        "h\no\nee\nll\n",
    );
}

#[test]
fn runs_string_char_at_out_of_range_returns_empty() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let s = "abc"
  Console.log("[" + s.charAt(5) + "]")
  Console.log("[" + s.charAt(-1) + "]")
  let empty = ""
  Console.log("[" + empty.charAt(0) + "]")
  Console.log(empty.length.toString())
}

main()
"#,
        "[]\n[]\n[]\n0\n",
    );
}

#[test]
fn runs_array_destructuring_basic() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [a, b, c] = [1, 2, 3]
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
}

main()
"#,
        "1\n2\n3\n",
    );
}

#[test]
fn runs_array_destructuring_missing_elements_become_zero() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [a, b, c] = [5]
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
}

main()
"#,
        "5\n0\n0\n",
    );
}

#[test]
fn runs_array_destructuring_with_defaults() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [a = 10, b = 20] = [1]
  Console.log(a.toString())
  Console.log(b.toString())
  let [c = 30, d = 40] = [7, 8]
  Console.log(c.toString())
  Console.log(d.toString())
}

main()
"#,
        "1\n20\n7\n8\n",
    );
}

#[test]
fn runs_array_destructuring_with_holes_and_rest() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [, second, ...rest] = [1, 2, 3, 4, 5]
  Console.log(second.toString())
  Console.log(rest.length.toString())
  Console.log(rest[0].toString())
  Console.log(rest[2].toString())
}

main()
"#,
        "2\n3\n3\n5\n",
    );
}

#[test]
fn runs_array_destructuring_rest_past_end_is_empty() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [a, b, ...rest] = [1, 2]
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(rest.length.toString())
  let [x, y, ...more] = []
  Console.log(x.toString())
  Console.log(more.length.toString())
}

main()
"#,
        "1\n2\n0\n0\n0\n",
    );
}

#[test]
fn runs_array_destructuring_from_empty_source() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [a, b, c] = []
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
}

main()
"#,
        "0\n0\n0\n",
    );
}

#[test]
fn runs_nested_array_destructuring() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [[a, b], [c, ...d]] = [[1, 2], [3, 4, 5]]
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
  Console.log(d.length.toString())
  Console.log(d[1].toString())
}

main()
"#,
        "1\n2\n3\n2\n5\n",
    );
}

#[test]
fn runs_nested_array_destructuring_with_defaults() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let [[a = 9]] = [[1]]
  Console.log(a.toString())
  let [[b = 9]] = []
  Console.log(b.toString())
}

main()
"#,
        "1\n9\n",
    );
}

#[test]
fn runs_destructuring_does_not_repeat_side_effects() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function pair(): number[] {
  return [1, 2]
}

function main(): void {
  let [a, b] = pair()
  Console.log(a.toString())
  Console.log(b.toString())
}

main()
"#,
        "1\n2\n",
    );
}

#[test]
fn runs_arrow_function_expression_body() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let add = (x, y) => x + y
  Console.log(add(2, 3).toString())
  Console.log(add(-1, 1).toString())
}

main()
"#,
        "5\n0\n",
    );
}

#[test]
fn runs_arrow_function_block_body() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let square = (n) => {
    return n * n
  }
  Console.log(square(5).toString())
  Console.log(square(-3).toString())
}

main()
"#,
        "25\n9\n",
    );
}

#[test]
fn runs_arrow_function_with_default_parameter() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let greet = (name, greeting = "hello") => greeting + ", " + name
  Console.log(greet("bob"))
  Console.log(greet("bob", "hi"))
}

main()
"#,
        "hello, bob\nhi, bob\n",
    );
}

#[test]
fn runs_function_with_default_parameters() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function greet(name, greeting = "hello"): void {
  Console.log(greeting + ", " + name)
}

function compute(base, factor = 2, offset = 1): number {
  return base * factor + offset
}

function main(): void {
  greet("bob")
  greet("bob", "hi")
  Console.log(compute(5).toString())
  Console.log(compute(5, 10).toString())
  Console.log(compute(5, 10, 100).toString())
}

main()
"#,
        "hello, bob\nhi, bob\n11\n51\n150\n",
    );
}

#[test]
fn runs_function_with_all_defaulted_parameters() {
    // The backend represents a missing argument as zero (callers zero-fill
    // the register) and the default-value prologue treats zero as "omitted",
    // so passing an explicit `0` to a defaulted parameter is indistinguishable
    // from omitting it and receives the default. This is a documented
    // limitation of the sentinel scheme; the assertions here pin the current
    // behaviour so a future change is caught.
    assert_native_stdout(
        r#"import { Console } from "std/process"

function f(a = 1, b = 2, c = 3): number {
  return a * 100 + b * 10 + c
}

function main(): void {
  Console.log(f().toString())
  Console.log(f(9).toString())
  Console.log(f(0).toString())
}

main()
"#,
        "123\n923\n123\n",
    );
}

#[test]
fn runs_function_with_optional_parameter() {
    // An omitted optional parameter arrives as zero, which the default-value
    // prologue turns into the declared default. The `?` marker alone makes a
    // parameter optional, so `factor?` may be omitted; passing it keeps the
    // supplied value and omitting it uses the default. The body stays in the
    // number domain because two untyped parameters under `*` would otherwise
    // infer a numeric result the same way, so this isolates the arity and
    // default behaviour from string-concatenation type inference.
    assert_native_stdout(
        r#"import { Console } from "std/process"

function scale(base, factor?): number {
  return base * (factor == 0 ? 1 : factor)
}

function main(): void {
  Console.log(scale(3).toString())
  Console.log(scale(3, 10).toString())
}

main()
"#,
        "3\n30\n",
    );
}

#[test]
fn runs_default_parameter_expression_reading_earlier_parameter() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function scale(base, factor = base * 2): number {
  return base * factor
}

function main(): void {
  Console.log(scale(3).toString())
  Console.log(scale(3, 10).toString())
}

main()
"#,
        "18\n30\n",
    );
}

#[test]
fn runs_call_with_more_arguments_evaluates_extra_arguments() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let calls = 0

function bump(): number {
  calls += 1
  return calls
}

function one(a: number): void {
  Console.log(a)
}

function main(): void {
  one(1, Console.log("first"), Console.log("second"))
  Console.log(calls)
}

main()
"#,
        "first\nsecond\n1\n0\n",
    );
}

#[test]
fn runs_zeroed_let_then_assignment_and_use() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let a
  Console.log(a.toString())
  a = 7
  Console.log(a.toString())
  let flag
  Console.log(flag.toString())
}

main()
"#,
        "0\n7\n0\n",
    );
}

#[test]
fn runs_match_with_literal_number_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function classify(n): string {
  return match (n) {
    0 => "zero"
    1 => "one"
    _ => "many"
  }
}

function main(): void {
  Console.log(classify(0))
  Console.log(classify(1))
  Console.log(classify(42))
}

main()
"#,
        "zero\none\nmany\n",
    );
}

#[test]
fn match_with_duplicate_pattern_is_rejected() {
    // A repeat of a literal an earlier arm already covers is unreachable, so
    // the front end rejects it before the backend ever sees the module.
    let source = r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (1) {
    1 => "first"
    1 => "second"
    _ => "other"
  })
}

main()
"#;
    let result = tsp_backend_native::emit_module(source, Path::new("in-memory-test.tsp"));
    assert!(result.is_err(), "expected a diagnostic, got assembly");
    let diagnostics = result.unwrap_err();
    assert!(
        diagnostics
            .iter()
            .any(|d| d.to_string().contains("already covered")),
        "unexpected diagnostics: {diagnostics:?}"
    );
}

#[test]
fn runs_match_with_boolean_subject_and_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (true) {
    true => "yes"
    false => "no"
  })
  Console.log(match (false) {
    true => "yes"
    false => "no"
  })
}

main()
"#,
        "yes\nno\n",
    );
}

#[test]
fn runs_match_with_string_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let r = match ("a") {
    "a" => "apple"
    "b" => "banana"
    _ => "other"
  }
  Console.log(r)
}

main()
"#,
        "apple\n",
    );
}

#[test]
fn runs_match_with_nullish_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (undefined) {
    undefined => "undef!"
  })
  Console.log(match (null) {
    null => "null!"
  })
}

main()
"#,
        "undef!\nnull!\n",
    );
}

#[test]
fn runs_match_with_wildcard_and_no_match_falls_through() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match ("z") {
    "a" => "A"
  })
  Console.log(match ("a") {
    "a" => "A"
    _ => "catch"
  })
}

main()
"#,
        "(null)\nA\n",
    );
}

#[test]
fn runs_match_with_binding_capture() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (5) {
    x if (x > 10) => "big"
    x => "small " + x.toString()
  })
  Console.log(match ("hi") {
    s => "got " + s
  })
}

main()
"#,
        "small 5\ngot hi\n",
    );
}

#[test]
fn runs_match_guard_reads_binding_deterministically() {
    // A guard that references the arm's own binding must read the matched
    // subject, not an uninitialized slot; run several values so a stale read
    // (which would be non-deterministic across runs) cannot pass by luck.
    assert_native_stdout(
        r#"import { Console } from "std/process"

function classify(n): string {
  return match (n) {
    x if (x > 10) => "big " + x.toString()
    x => "small " + x.toString()
  }
}

function main(): void {
  Console.log(classify(5))
  Console.log(classify(15))
  Console.log(classify(0))
  Console.log(classify(100))
}

main()
"#,
        "small 5\nbig 15\nsmall 0\nbig 100\n",
    );
}

#[test]
fn runs_match_guard_without_binding() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (5) {
    _ if (true) => "T"
    _ => "F"
  })
  Console.log(match (5) {
    _ if (false) => "T"
    _ => "F"
  })
}

main()
"#,
        "T\nF\n",
    );
}

#[test]
fn runs_match_with_or_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (2) {
    (1 || 2 || 3) => "small"
    _ => "big"
  })
  Console.log(match (9) {
    (1 || 2 || 3) => "small"
    _ => "big"
  })
}

main()
"#,
        "small\nbig\n",
    );
}

#[test]
fn runs_match_with_negative_number_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  Console.log(match (-1) {
    -1 => "neg"
    1 => "pos"
  })
  Console.log(match (1) {
    -1 => "neg"
    1 => "pos"
  })
}

main()
"#,
        "neg\npos\n",
    );
}

#[test]
fn runs_nested_match_expressions() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let r = match (1) {
    1 => match (2) {
      2 => "inner"
      _ => "no"
    }
    _ => "outer"
  }
  Console.log(r)
}

main()
"#,
        "inner\n",
    );
}

#[test]
fn runs_match_inside_conditional_expression() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let flag = true
  let r = flag ? match (1) { 1 => "yes"
_ => "no" } : "no"
  Console.log(r)
}

main()
"#,
        "yes\n",
    );
}

#[test]
fn runs_match_with_string_subject_and_length() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function main(): void {
  let s = "abc"
  Console.log(match (s.length) {
    3 => "three"
    _ => "other"
  })
}

main()
"#,
        "three\n",
    );
}

#[test]
fn runs_match_with_block_arm_body_and_yield() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function classify(n: number): number {
  return match (n) {
    3 => {
      Console.log("hit")
      yield 30
    }
    _ => {
      let doubled = n * 2
      yield doubled + 1
    }
  }
}

Console.log(classify(3))
Console.log(classify(5))
"#,
        "hit\n30\n11\n",
    );
}

#[test]
fn runs_const_and_tagged_enums_with_match() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

enum Color {
  Red,
  Green = 10,
  Blue,
}

enum Option {
  Some(value: number),
  None(),
}

function unwrapOr(opt: Option, fallback: number): number {
  return match (opt) {
    Option.Some(v) if (v > 0) => v * 10,
    Option.Some(v) => v,
    Option.None() => fallback,
  }
}

  Console.log(Color.Red, Color.Green, Color.Blue)
Console.log(match (Color.Blue) {
  Color.Red => "r"
  Color.Blue => "b"
  _ => "other"
})
Console.log(unwrapOr(Option.Some(4), 99))
Console.log(unwrapOr(Option.Some(-2), 99))
Console.log(unwrapOr(Option.None(), 99))
"#,
        "0 10 11\nb\n40\n-2\n99\n",
    );
}

#[test]
fn runs_match_with_array_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function describe(xs: number[]): number {
  return match (xs) {
    [] => 0,
    [single] => single,
    [first, second, ...rest] => first + second + rest.length,
  }
}

Console.log(describe([]))
Console.log(describe([7]))
Console.log(describe([10, 20]))
Console.log(describe([10, 20, 30, 40]))
"#,
        "0\n7\n30\n32\n",
    );
}

#[test]
fn runs_namespaces_including_nested_and_mutable_state() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

namespace Counter {
  export let value = 10
  export function inc(step: number): number {
    value += step
    return value
  }
  export namespace Inner {
    export const factor = 3
    export function triple(n: number): number {
      return n * factor
    }
  }
}

Console.log(Counter.value)
Console.log(Counter.inc(5))
Console.log(Counter.inc(2))
Console.log(Counter.Inner.triple(Counter.value))
"#,
        "10\n15\n17\n51\n",
    );
}

#[test]
fn runs_rest_params_spreads_destructuring_params_and_generics() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function id<T>(x: T): T {
  return x
}

function sumAll(base: number, ...nums: number[]): number {
  let total = base
  for (let n of nums) {
    total += n
  }
  return total
}

function addPair([a, b]: number[]): number {
  return a + b
}

let a = [2, 3]
let b = [4, 5]
let combined = [1, ...a, ...b]
Console.log(id<number>(combined.length).toString())
Console.log(sumAll(100, ...combined).toString())
Console.log(sumAll(50).toString())
Console.log(addPair([12, 30]).toString())
"#,
        "5\n115\n50\n42\n",
    );
}

#[test]
fn runs_closures_first_class_functions_and_trailing_closures() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function double(x: number): number {
  return x * 2
}

function apply(x: number, fn: (n: number) => number): number {
  return fn(x)
}

function makeCounter(start: number): () => number {
  let count = start
  return () => {
    count += 1
    return count
  }
}

function makeAdder(a: number): (b: number) => number {
  return (b: number) => a + b
}

function runThunk(fn: () => number): number {
  return fn()
}

let c = makeCounter(10)
Console.log(c().toString(), c().toString(), c().toString())
Console.log(makeAdder(7)(8).toString())
Console.log(apply(21, double).toString())
let base = 5
Console.log(runThunk { base * base }.toString())
let cube = (n: number) => {
  n * n * n
}
Console.log(cube(3).toString())
"#,
        "11 12 13\n15\n42\n25\n27\n",
    );
}

#[test]
fn runs_optional_chaining_and_for_in_and_destructuring_for_of() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let empty: number[] = null
let nums = [10, 20, 30]
Console.log(empty?.length, nums?.length)
Console.log(empty?.[1].toString(), nums?.[1].toString())

let maybeFn: () => number = null
let realFn = () => 77
Console.log(maybeFn?.().toString(), realFn?.().toString())

let sum = 0
let pairs = [[1, 2], [3, 4], [5, 6]]
for (let [x, y] of pairs) {
  sum += x * y
}
Console.log(sum)

for (let k in nums) {
  Console.log(k)
}
"#,
        "0 3\n0 20\n0 77\n44\n0\n1\n2\n",
    );
}

#[test]
fn runs_classes_inheritance_vtables_getters_setters_and_statics() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Animal {
  static count: number = 0
  static {
    Animal.count = 10
  }

  constructor(public name: string) {
    Animal.count += 1
  }

  speak(): string {
    return "..."
  }

  static total(): number {
    return Animal.count
  }
}

class Dog extends Animal {
  private _energy: number = 5

  constructor(name: string, public breed: string) {
    super(name)
  }

  override speak(): string {
    return this.name + ":" + super.speak() + ":woof"
  }

  get energy(): number {
    return this._energy
  }

  set energy(v: number) {
    this._energy = v
  }
}

function greet(a: Animal): string {
  return a.speak()
}

let d = new Dog("Rex", "Corgi")
let a: Animal = d
Console.log(greet(a))
Console.log(d.breed)
Console.log(d.energy)
d.energy = 42
Console.log(d.energy)
Console.log(Animal.total())
Console.log(d instanceof Dog, d instanceof Animal, a instanceof Dog)
"#,
        "Rex:...:woof\nCorgi\n5\n42\n11\ntrue true true\n",
    );
}

#[test]
fn runs_implicit_protected_super_and_private_factories() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Base {
  protected constructor() {}

  label(): string {
    return "base"
  }
}

class Child extends Base {
  label(): string {
    return super.label() + "-child"
  }
}

class PrivateBox {
  private constructor(public value: number) {}

  static create(value: number): PrivateBox {
    return new PrivateBox(value)
  }
}

let child = new Child()
let box = PrivateBox.create(7)
Console.log(child.label() + "|" + box.value)
"#,
        "base-child|7\n",
    );
}

#[test]
fn runs_match_type_patterns_and_operator_overloading() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Vec2 {
  constructor(public x: number, public y: number) {}

  add(other: Vec2): Vec2 {
    return new Vec2(this.x + other.x, this.y + other.y)
  }

  equals(other: Vec2): boolean {
    return this.x == other.x && this.y == other.y
  }

  negate(): Vec2 {
    return new Vec2(-this.x, -this.y)
  }
}

class Circle {
  constructor(public radius: number) {}
}

function areaTag(shape: Vec2): number {
  return match (shape) {
    (c: Circle) => c.radius * c.radius,
    (v: Vec2) => v.x + v.y,
    _ => 0,
  }
}

let p = new Vec2(3, 4)
let q = new Vec2(1, 2)
let s = p + q
let neg = -q
Console.log(s.x, s.y)
Console.log(neg.x, neg.y)
Console.log(s == new Vec2(4, 6), s != new Vec2(4, 6))
Console.log(areaTag(s))
"#,
        "4 6\n-1 -2\ntrue false\n10\n",
    );
}

#[test]
fn runs_using_disposable_lifo_and_early_return() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Guard {
  constructor(public label: string) {
    Console.log("open:" + label)
  }

  dispose(): void {
    Console.log("close:" + this.label)
  }
}

function work(): number {
  using first = new Guard("A")
  using second = new Guard("B")
  Console.log("body")
  return 99
}

Console.log(work())
"#,
        "open:A\nopen:B\nbody\nclose:B\nclose:A\n99\n",
    );
}

#[test]
fn runs_function_with_more_than_eight_parameters() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function sum10(
  a: number,
  b: number,
  c: number,
  d: number,
  e: number,
  f: number,
  g: number,
  h: number,
  i: number,
  j: number
): number {
  return a + b + c + d + e + f + g + h + i + j
}

Console.log(sum10(1, 2, 3, 4, 5, 6, 7, 8, 9, 10))
"#,
        "55\n",
    );
}

#[test]
fn runs_async_await_and_promises() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

async function doubleAsync(x: number): Promise<number> {
  return x * 2
}

async function compute(): Promise<number> {
  let a = await doubleAsync(10)
  let b = await Promise.resolve(22)
  let c = await new Promise<number>((resolve, reject) => {
    resolve(a + b)
  })
  return c
}

let asyncArrow = async (n: number): Promise<number> => {
  let base = await compute()
  return base + n
}

let res = await asyncArrow(8)
Console.log(res.toString())
"#,
        "50\n",
    );
}

#[test]
fn runs_try_catch_finally_with_typed_error_clauses_and_guards() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

class NetError extends Error {
  constructor(message: string, public code: number) {
    super(message)
  }
}

class AuthError extends Error {
  constructor(message: string) {
    super(message)
  }
}

async function fetchUrl(kind: number): Promise<string, Error> {
  if (kind == 1) {
    await Promise.reject(new NetError("missing", 404))
  }
  if (kind == 2) {
    await Promise.reject(new NetError("timeout", 504))
  }
  if (kind == 3) {
    await Promise.reject(new AuthError("denied"))
  }
  return "ok"
}

async function runCase(kind: number): Promise<string> {
  try {
    let val = await fetchUrl(kind)
    return "val:" + val
  } catch (e: NetError) if (e.code == 404) {
    return "not-found:" + e.message
  } catch (e: NetError) {
    return "net:" + e.code.toString()
  } catch (e: AuthError) {
    return "auth:" + e.message
  } finally {
    Console.log("fin:" + kind.toString())
  }
}

Console.log(await runCase(0))
Console.log(await runCase(1))
Console.log(await runCase(2))
Console.log(await runCase(3))
"#,
        "fin:0\nval:ok\nfin:1\nnot-found:missing\nfin:2\nnet:504\nfin:3\nauth:denied\n",
    );
}

#[test]
fn runs_await_using_and_for_await_of() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

class AsyncRes {
  constructor(public name: string) {
    Console.log("open:" + name)
  }

  async dispose(): Promise<void> {
    Console.log("close:" + this.name)
  }
}

async function run(): Promise<number> {
  await using a = new AsyncRes("first")
  await using b = new AsyncRes("second")
  let items = [Promise.resolve(10), Promise.resolve(20), Promise.resolve(30)]
  let sum = 0
  for await (let v of items) {
    sum += v
  }
  return sum
}

let total = await run()
Console.log(total.toString())
"#,
        "open:first\nopen:second\nclose:second\nclose:first\n60\n",
    );
}

#[test]
fn runs_multi_file_relative_modules_reexports_and_cross_module_inheritance() {
    assert_native_project_stdout(
        &[
            (
                "math.tsp",
                r#"export let counter = 10

export function add(a: number, b: number): number {
  return a + b
}

export function bump(delta: number): number {
  counter += delta
  return counter
}

export default function triple(n: number): number {
  return n * 3
}
"#,
            ),
            (
                "shapes/index.tsp",
                r#"export enum Color {
  Red = 1,
  Green = 2,
  Blue = 3,
}

export enum Opt {
  Some(value: number),
  None(),
}

export class Point {
  constructor(public x: number, public y: number) {}

  sum(): number {
    return this.x + this.y
  }
}

export default 42
"#,
            ),
            (
                "barrel.tsp",
                r#"export { add as plus, bump, counter } from "./math"
export * from "./shapes"
export * as MathNS from "./math"
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import triple from "./math"
import answer from "./shapes"
import * as Barrel from "./barrel"
import { plus, bump, counter, Point, Color, Opt, MathNS } from "./barrel"

class Point3D extends Point {
  constructor(x: number, y: number, public z: number) {
    super(x, y)
  }

  override sum(): number {
    return super.sum() + this.z
  }
}

Console.log(plus(3, 4), triple(5), answer)
Console.log(counter, bump(7), counter)
Console.log(MathNS.add(10, 20), Barrel.Color.Blue)

let p = new Point3D(1, 2, 3)
Console.log(p.sum(), p instanceof Point, p instanceof Point3D)

let o = Opt.Some(99)
let v = match (o) {
  Opt.Some(n) => n + 1,
  Opt.None() => 0,
}
Console.log(v, Color.Green)
"#,
            ),
        ],
        "main.tsp",
        "7 15 42\n10 17 17\n30 3\n6 true true\n100 2\n",
    );
}

fn assert_native_trap(source: &str) {
    let assembly = emit_module(source, Path::new("in-memory-test.tsp")).unwrap();
    let Some(output) = run_native(&assembly) else {
        return;
    };
    let stdout = normalize_stdout(&output.stdout);
    assert!(
        !output.status.success(),
        "expected a trap exit, but the binary succeeded\nstdout:\n{stdout}"
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout.contains("Trap"),
        "expected trap diagnostic on stdout, got:\n{stdout}"
    );
}

#[test]
fn runs_generators_next_yield_return_and_for_of() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function* nums() {
  yield 1
  yield 2
  return 3
}

let g = nums()
let r1 = g.next()
let r2 = g.next()
let r3 = g.next()
let r4 = g.next()
Console.log(match (r1) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.log(match (r2) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.log(match (r3) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.log(match (r4) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
let sum = 0
for (let v of nums()) {
  sum += v
}
Console.log(sum)
"#,
        "y1\ny2\nd3\ndundefined\n3\n",
    );
}

#[test]
fn runs_generator_loops_yield_delegate_and_finally() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function* core() {
  try {
    for (let i = 0; i < 4; i = i + 1) {
      if (i == 1) {
        continue
      }
      yield i
    }
  } finally {
    Console.log("fin")
  }
}

function* outer() {
  yield 10
  yield* core()
  yield* [100, 200]
  yield 20
}

let out = ""
for (let v of outer()) {
  out = out + v.toString() + ","
}
Console.log(out)
"#,
        "fin\n10,0,2,3,100,200,20,\n",
    );
}

#[test]
fn runs_class_generator_methods_and_custom_iterable_for_of() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Range {
  constructor(public limit: number) {}
  *values() {
    yield 10
    yield 20
    yield 30
  }
  iterator() {
    return this.values()
  }
}

let r = new Range(3)
let total = 0
for (let v of r) {
  total += v
}
let it = r.iterator()
Console.log(match (it.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(total)
let direct = 0
for (let v of r.values()) {
  direct += v
}
Console.log(direct)
"#,
        "10\n60\n60\n",
    );
}

#[test]
fn runs_promise_all_over_string_iterable() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

async function main(): Promise<void> {
  let values = await Promise.all("a😀")
  Console.log(values.length.toString())
  Console.log(values[0] + "|" + values[1])
}

await main()
"#,
        "2\na|😀\n",
    );
}

#[test]
fn runs_promise_all_over_custom_iterable() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

class Values {
  *values() {
    yield "x"
    yield "y"
  }
  iterator() {
    return this.values()
  }
}

async function main(): Promise<void> {
  let values = await Promise.all(new Values())
  Console.log(values.length.toString())
  Console.log(values[0] + "|" + values[1])
}

await main()
"#,
        "2\nx|y\n",
    );
}

#[test]
fn runs_async_generator_and_for_await_of() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

async function* nums() {
  yield 1
  yield 2
  yield 3
}

let sum = 0
for await (let v of nums()) {
  sum += v
}
Console.log(sum)
"#,
        "6\n",
    );
}

#[test]
fn runs_interface_default_methods() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

interface Greeter {
  greet(): string {
    return "hello"
  }
}

class Base {
  base(): string { return "base" }
}

class DefaultGreeter extends Base implements Greeter {}

class OverrideGreeter implements Greeter {
  greet(): string { return "override" }
}

Console.log(new DefaultGreeter().greet())
Console.log(new DefaultGreeter().base())
Console.log(new OverrideGreeter().greet())
"#,
        "hello\nbase\noverride\n",
    );
}

#[test]
fn runs_callable_constructors_and_spread_arguments() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

enum Pair {
  Make(left: number, right: number),
}

class Point {
  constructor(public x: number, public y: number) {}
  sum(): number { return this.x + this.y }
}

class Point3D extends Point {
  constructor(x: number, y: number, public z: number) {
    super(...[x, y])
  }
  total(): number { return this.sum() + this.z }
}

let p = Point(2, 3)
let q = new Point(4, 5)
Console.log(p.sum(), q.sum())
let p3 = Point3D(1, 2, 3)
Console.log(p3.total())
let args = [7, 8]
let made = Pair.Make(...args)
Console.log(match (made) {
  Pair.Make(l, r) => l.toString() + "," + r.toString()
})
"#,
        "5 9\n6\n7,8\n",
    );
}

#[test]
fn runs_update_on_fields_and_array_elements_and_multi_var_loops() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Box {
  constructor(public n: number) {}
}

let b = new Box(5)
b.n++
Console.log(b.n)
Console.log(++b.n)
Console.log(--b.n)
let a = [1, 2, 3]
a[1]++
Console.log(a[1])
++a[2]
Console.log(a[2])
--a[0]
Console.log(a[0])

let total = 0
for (let i = 0, j = 10; i < 3; i++) {
  total += i + j
}
Console.log(total)

let pairs = [[1, 2], [3, 4]]
let sum = 0
for (let [k, v] of pairs) {
  sum += k * v
}
Console.log(sum)
"#,
        "6\n7\n6\n3\n4\n0\n33\n14\n",
    );
}

#[test]
fn runs_array_rendering_and_template_interpolation() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let arr = [1, 2, 3]
Console.log(arr)
Console.log("run:" + arr)
Console.log(`values=${arr}`)
"#,
        "1,2,3\nrun:1,2,3\nvalues=1,2,3\n",
    );
}

#[test]
fn runs_expanded_match_patterns() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function classify(x: Int): string {
  return match (x) {
    NaN => "nan",
    Infinity => "inf",
    -Infinity => "-inf",
    _ => "num",
  }
}

function kindInt(x: Int): string {
  return match (x) {
    1 => "one",
    Int => "int",
  }
}

function kindString(x: string): string {
  return match (x) {
    "a" => "letter-a",
    String => "string",
  }
}

function kindBoolean(x: boolean): string {
  return match (x) {
    true => "yes",
    Boolean => "boolean",
  }
}

Console.log(classify(1), classify(Infinity), classify(-Infinity), classify(NaN))
Console.log(kindInt(1), kindInt(2), kindString("a"), kindString("b"), kindBoolean(true), kindBoolean(false))
"#,
        "num inf -inf nan\none int letter-a string yes boolean\n",
    );
}

#[test]
fn runs_constructor_parameter_properties() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class User {
  constructor(public name: string, private readonly age: number, public active: boolean = true) {}
  describe(): string {
    return this.name + ":" + this.age.toString() + ":" + this.active.toString()
  }
}

let u = new User("Ada", 36)
Console.log(u.name, u.active)
Console.log(u.describe())
let v = new User("Bob", 20)
Console.log(v.describe())
"#,
        "Ada true\nAda:36:true\nBob:20:true\n",
    );
}

#[test]
fn traps_on_out_of_bounds_array_and_string_index() {
    assert_native_trap(
        r#"import { Console } from "std/process"

let arr = [1, 2, 3]
let i = 5
Console.log(arr[i])
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let arr = [1, 2, 3]
let i = 5
arr[i] = 9
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let s = "abc"
let i = 5
Console.log(s[i])
"#,
    );
}

#[test]
fn traps_on_int_division_and_remainder_by_zero() {
    assert_native_trap(
        r#"import { Console } from "std/process"

let zero: Int = 0
Console.log((10 / zero).toString())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let zero: Int = 0
Console.log((10 % zero).toString())
"#,
    );
}

#[test]
fn traps_on_failed_runtime_as_cast() {
    assert_native_trap(
        r#"import { Console } from "std/process"

class A {
  a(): number { return 1 }
}

class B {
  b(): number { return 2 }
}

function toB(x: A): B {
  return x as B
}

Console.log(toB(new A()).b())
"#,
    );
}

#[test]
fn runs_interface_instanceof_and_match_including_transitive_extends() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

interface Named {
  name(): string
}

interface Aged extends Named {
  age(): number
}

class Base {
  alive(): boolean { return true }
}

class Dog extends Base implements Aged {
  constructor(public label: string) {
    super()
  }

  name(): string { return this.label }
  age(): number { return 3 }
}

class Cat {
  constructor(public label: string) {}
}

let d: unknown = new Dog("Rex")
let c: unknown = new Cat("Mia")

Console.log(d instanceof Named, d instanceof Aged, c instanceof Named)
Console.log(d instanceof Base, new Dog("A") instanceof Base)
Console.log(match (d) {
  (x: Aged) => "aged",
  (x: Named) => "named",
  _ => "none",
})
Console.log(match (c) {
  (x: Aged) => "aged",
  (x: Named) => "named",
  _ => "none",
})
"#,
        "true true false\ntrue true\naged\nnone\n",
    );
}

#[test]
fn runs_generic_rtti_for_generic_classes_and_functions() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Box<T> {
  constructor(public value: T) {}
}

class Animal {
  kind(): string { return "animal" }
}

class Dog extends Animal {
  kind(): string { return "dog" }
}

class Cat extends Animal {
  kind(): string { return "cat" }
}

function isInstance<T>(v: unknown): boolean {
  return v instanceof T
}

let bn = new Box<number>(1)
let bs = new Box<string>("hi")
let d = new Dog()
let c = new Cat()

Console.log(bn instanceof Box<number>, bn instanceof Box<string>)
Console.log(bs instanceof Box<string>, bs instanceof Box<number>)
Console.log(isInstance<Dog>(d), isInstance<Animal>(d), isInstance<Cat>(d))
Console.log(isInstance(d), isInstance<Animal>(c))
"#,
        "true false\ntrue false\ntrue true false\ntrue true\n",
    );
}

#[test]
fn runs_union_and_intersection_instanceof_and_checked_as() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

interface Runner {
  run(): string
}

class Animal {
  kind(): string { return "animal" }
}

class Dog extends Animal implements Runner {
  constructor(public name: string) {
    super()
  }

  run(): string { return this.name + " runs" }
}

class Rock {}

let d: unknown = new Dog("Rex")
let r: unknown = new Rock()

Console.log(d instanceof (Animal & Runner), d instanceof (Animal | Rock))
Console.log(r instanceof (Animal | Runner), r instanceof (Animal & Runner))
let checked = d as (Animal & Runner)
Console.log(checked instanceof Animal, checked instanceof Runner)
"#,
        "true true\nfalse false\ntrue true\n",
    );
}

#[test]
fn traps_on_failed_intersection_as_cast() {
    assert_native_trap(
        r#"import { Console } from "std/process"

interface Runner {
  run(): string
}

class Rock {}

let r: unknown = new Rock()
let checked = r as (Runner & Rock)
Console.log("unreachable")
"#,
    );
}

#[test]
fn runs_promise_then_catch_finally_chaining_and_microtask_order() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  Promise.resolve(1).then((v: number) => {
    order = order + "a"
  })
  order = order + "sync"
  await Promise.resolve()
  Console.log(order)

  let chained = Promise.resolve(10)
    .then((v: number) => v + 5)
    .then((v: number) => v * 2)
  Console.log((await chained).toString())

  let caught = Promise.reject(new Error("boom"))
    .catch((e: Error) => "caught:" + (e != null).toString())
  Console.log(await caught)

  let fin = Promise.resolve(7).finally(() => {
    order = order + "f"
  })
  Console.log((await fin).toString())
  Console.log(order)
}

await main()
"#,
        "synca\n30\ncaught:true\n7\nsyncaf\n",
    );
}

#[test]
fn runs_promise_combinators_and_with_resolvers() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, PromiseSettledResult } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let all = await Promise.all([
    Promise.resolve(1),
    Promise.resolve(2),
    Promise.resolve(3),
  ])
  let total = 0
  for (let v of all) {
    total += v
  }
  Console.log(all.length.toString(), total.toString())

  let race = await Promise.race([Promise.resolve(9), Promise.resolve(8)])
  Console.log(race.toString())

  let settled = await Promise.allSettled([
    Promise.resolve(5),
    Promise.reject(new Error("bad")),
  ])
  let out = ""
  for (let item of settled) {
    out = out + match (item) {
      PromiseSettledResult.Fulfilled(v) => "F" + v.toString(),
      PromiseSettledResult.Rejected(r) => "R",
    }
  }
  Console.log(out)

  let any = await Promise.any([
    Promise.reject(new Error("x")),
    Promise.resolve(4),
  ])
  Console.log(any.toString())

  let pending = Promise.withResolvers<number>()
  pending.resolve(11)
  Console.log((await pending.promise).toString())
}

await main()
"#,
        "3 6\n9\nF5R\n4\n11\n",
    );
}

#[test]
fn runs_set_timeout_clear_timeout_and_abort_controller() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, AbortController, AbortSignal, setTimeout, clearTimeout } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  setTimeout(() => { order = order + "late" }, 20)
  let cancelled = setTimeout(() => { order = order + "cancel" }, 5)
  clearTimeout(cancelled)
  let done = new Promise<void>((resolve) => {
    setTimeout(() => {
      order = order + "early"
      resolve()
    }, 1)
  })
  await done
  Console.log(order)

  let second = new Promise<void>((resolve) => {
    setTimeout(() => {
      order = order + ",zero"
      resolve()
    }, 0)
  })
  await second
  Console.log(order)

  let ctrl = new AbortController()
  Console.log(ctrl.signal.aborted)
  ctrl.abort(new Error("stop"))
  Console.log(ctrl.signal.aborted)
  let reason = ctrl.signal.reason
  Console.log(reason != null)
  let sig2 = AbortSignal.abort()
  Console.log(sig2.aborted)
}

await main()
"#,
        "early\nearly,zero\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn runs_heap_allocation_stress_loop() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Holder {
  constructor(public v: number) {}
  total(): number { return this.v }
}

let sum = 0
for (let i = 0; i < 20000; i = i + 1) {
  let s = "item-" + i.toString()
  let arr = [i, i + 1, s.length]
  let obj = new Holder(arr[0] + arr[1])
  let fn = (n: number) => n + i
  sum += obj.total() + arr.length + s.length + fn(1)
}
Console.log(sum.toString())
"#,
        "600258890\n",
    );
}

#[test]
fn runs_stdlib_string_methods_and_conversion() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let s = "  Hello World  "
Console.log(s.trim())
Console.log("hello".charAt(1))
Console.log("hello".charCodeAt(0))
Console.log("hello".at(-1))
Console.log("hello".indexOf("l"))
Console.log("hello".lastIndexOf("l"))
Console.log("hello".includes("ell"), "hello".startsWith("he"), "hello".endsWith("lo"))
Console.log("hello".slice(1, 4), "hello".slice(-2), "hello".substring(1, 3))
Console.log("AbC".toLowerCase(), "AbC".toUpperCase())
Console.log("ab".repeat(3))
Console.log("42".padStart(5, "0"), "ab".padEnd(4, "*"))
let parts = "a,b,c".split(",")
Console.log(parts.length, parts.join("|"))
Console.log("hello world".replace("o", "0"))
Console.log("hello world".replaceAll("o", "0"))
Console.log("ab".concat("!", "?"))
Console.log(String(42), String(3.5), String(true), String(null), String(undefined))
Console.log(String(255))
Console.log("abc".length, "abc".toString())
"#,
        "Hello World\ne\n104\no\n2\n3\ntrue true true\nell lo el\nabc ABC\nababab\n00042 ab**\n3 a|b|c\nhell0 world\nhell0 w0rld\nab!?\n42 3.5 true null undefined\n255\n3 abc\n",
    );
}

#[test]
fn runs_stdlib_string_well_formed_and_error_fields() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.log("abc".isWellFormed(), "a💡".isWellFormed(), "".isWellFormed())
Console.log("a💡".toWellFormed())
let root = new Error("root")
let e = new Error("outer", root)
Console.log(e.message, e.name, e.toString(), e.cause?.message)
e.name = "Custom"
e.message = "changed"
e.cause = undefined
Console.log(e.name, e.message, e.toString(), e.cause == undefined, e.stack == undefined)
"#,
        "true true true\na💡\nouter Error Error: outer root\nCustom changed Custom: changed true true\n",
    );
}

#[test]
fn runs_stdlib_float_math_and_json() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.log(Float.getNaN().isNaN(), Float.getPositiveInfinity().isFinite(), Float.getNegativeInfinity().isNaN())
let n: Int = 255
Console.log(n.toString(16), n.toString(2))
let f: Float = 3.14159
Console.log(f.toFixed(2))
Console.log(Math.floor(3.9), Math.ceil(3.1), Math.round(2.5), Math.trunc(-3.9))
Console.log(Math.sign(-7), Math.abs(-4.5), Math.min(3, 7, 2), Math.max(3, 7, 2))
Console.log(Math.pow(2, 8), Math.sqrt(81), Math.cbrt(27))
Console.log(Math.sin(0), Math.cos(0), Math.tan(0))
Console.log(Math.asin(0), Math.acos(1), Math.atan(0), Math.atan2(0, 1))
Console.log(Math.log(1), Math.log2(8), Math.log10(1000), Math.exp(0))
Console.log(Math.hypot(3, 4), Math.clz32(1), Math.imul(3, 4))
Console.log(Math.random() >= 0.0 && Math.random() < 1.0)
Console.log(Math.PI > 3.14, Math.E > 2.7, Math.LN2 > 0.69, Math.LN10 > 2.3, Math.SQRT2 > 1.4)
Console.log(JSON.stringify("hi"))
Console.log(JSON.stringify([1, "a", true]))
Console.log(JSON.parse("42"), JSON.parse("\"ok\""))
"#,
        "true false false\nff 11111111\n3.14\n3 4 3 -3\n-1 4.5 2 7\n256 9 3\n0 1 0\n0 0 0 0\n0 3 3 1\n5 31 12\ntrue\ntrue true true true true\n\"hi\"\n[1,\"a\",true]\n42 ok\n",
    );
}

#[test]
fn runs_math_imul_with_int32_wraparound() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.log(Math.imul(0xffffffff, 5))
Console.log(Math.imul(0x100000001, 2))
Console.log(Math.imul(0x7fffffff, 2))
Console.log(Math.imul(0x80000000, -1))
"#,
        "-5\n2\n-2\n-2147483648\n",
    );
}

#[test]
fn runs_stdlib_int_symbol_object_error() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let b: Int = 255
Console.log(b.toString(16), b.toString(10))
let s1 = Symbol("tag")
let s2 = Symbol("tag")
Console.log(s1 == s2, s1 == s1, s1.description)
Console.log(Symbol.iterator == Symbol.iterator)
let e = new Error("boom")
Console.log(e.message, e.name, e.toString())
Console.log(Boolean(""), Boolean("x"), Boolean(0), Boolean(1))
Console.log(Object.is(0.0, -0.0), Object.is(0.0, 0.0), Object.is(Float.getNaN(), Float.getNaN()))
"#,
        "ff 255\nfalse true tag\ntrue\nboom Error Error: boom\nfalse true false true\nfalse true true\n",
    );
}

#[test]
fn runs_stdlib_array_methods_and_higher_order_closures() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.log(a.length, a[1], a.at(-1))
Console.log(a.indexOf(3), a.lastIndexOf(2), a.includes(4), a.includes(9))
let b = a.slice(1, 3)
Console.log(b.join("-"))
let c = a.concat([5, 6])
Console.log(c.length, c.join(","))
let r = [1, 2, 3].reverse()
Console.log(r.join(","))
let filled = [1, 2, 3, 4].fill(9, 1, 3)
Console.log(filled.join(","))
let sp = [1, 2, 3, 4, 5]
let removed = sp.splice(1, 2, 8, 9)
Console.log(removed.join(","), sp.join(","))
let q = [1, 2]
q.push(3)
Console.log(q.join(","))
Console.log(q.pop(), q.join(","))
q.unshift(0)
Console.log(q.join(","))
Console.log(q.shift(), q.join(","))
let nums = [1, 2, 3, 4, 5]
let doubled = nums.map((x: number) => x * 2)
Console.log(doubled.join(","))
let evens = nums.filter((x: number) => x % 2 == 0)
Console.log(evens.join(","))
Console.log(nums.reduce((acc: number, x: number) => acc + x, 0))
Console.log([1, 2, 3].reduceRight((acc: number, x: number) => acc * 10 + x, 0))
Console.log(nums.find((x: number) => x > 3), nums.findIndex((x: number) => x > 3))
Console.log(nums.some((x: number) => x == 5), nums.every((x: number) => x > 0))
let nested = [[1, 2], [3, [4]]]
Console.log(nested.flat(2).join(","))
let fm = [1, 2].flatMap((x: number) => [x, x * 10])
Console.log(fm.join(","))
let sorted = [3, 1, 2].sort((x: number, y: number) => x - y)
Console.log(sorted.join(","))
Console.log(Array.isArray([1]), Array.isArray("x"), Array.isArray(3))
Console.log(Array.of(7, 8).join(","))
Console.log(Array.from([4, 5]).join(","))
"#,
        "4 2 4\n2 1 true false\n2-3\n6 1,2,3,4,5,6\n3,2,1\n1,9,9,4\n2,3 1,8,9,4,5\n1,2,3\n3 1,2\n0,1,2\n0 1,2\n2,4,6,8,10\n2,4\n15\n321\n4 3\ntrue true\n1,2,3,4\n1,10,2,20\n1,2,3\ntrue false false\n7,8\n4,5\n",
    );
}

#[test]
fn handles_large_integer_array_join_and_default_sort_without_dereferencing_integers() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.log([70000].join(" "))
Console.log([70001, 70000].sort().join(" "))
Console.log(["x", "y"].join(","))
"#,
        "70000\n70000 70001\nx,y\n",
    );
}

#[test]
fn runs_stdlib_array_edge_methods_and_negative_from_index() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.log(a.copyWithin(1, 2).join(","))
Console.log([1, 2, 3, 4].copyWithin(-2, 0, 2).join(","))
Console.log([1, 2, 3, 4].findLast((x: number) => x < 3), [1, 2, 3, 4].findLastIndex((x: number) => x < 3))
Console.log([1, 2, 3].with(-1, 9).join(","))
let orig = [1, 2, 3, 4]
let ts = orig.toSpliced(1, 2, 8, 9)
Console.log(orig.join(","), ts.join(","))
Console.log([1, 2].concat(3, [4, 5]).join(","))
let d = [1, 2, 3]
Console.log(d.get(1))
d.set(1, 8)
Console.log(d.join(","))
Console.log([1, 2, 1].indexOf(1, -1), [1, 2, 1].lastIndexOf(1, -2), [1, 2, 1].includes(2, -1))
Console.log([1, 2].toString())
Console.log(Array.from([1, 2], (x: number) => x * 10).join(","))
"#,
        "1,3,4,4\n1,2,1,2\n2 1\n1,2,9\n1,2,3,4 1,8,9,4\n1,2,3,4,5\n2\n1,8,3\n2 0 false\n1,2\n10,20\n",
    );
}

#[test]
fn runs_stdlib_map_and_set() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let m = new Map()
m.set("a", 1)
m.set("b", 2)
Console.log(m.size, m.has("a"), m.has("c"), m.get("a"))
m.set("a", 9)
Console.log(m.get("a"), m.size)
Console.log(m.delete("a"), m.has("a"), m.size)
let m2 = new Map()
m2.set("x", 10)
m2.set("y", 20)
let ks = ""
for (const k of m2.keys()) {
  ks = ks + k + ","
}
Console.log(ks)
let vs = ""
for (const v of m2.values()) {
  vs = vs + v + ","
}
Console.log(vs)
let m3 = new Map()
m3.set(true, 7)
Console.log(m3.get(true))
let key = Symbol("k")
m3.set(key, 5)
Console.log(m3.get(key), m3.has(key))
let objKey = [1, 2]
m3.set(objKey, 8)
Console.log(m3.get(objKey))
let ec = 0
for (const e of m3.entries()) {
  ec = ec + 1
}
Console.log(ec)
m3.clear()
Console.log(m3.size)
let s = new Set()
s.add(1)
s.add(2)
s.add(2)
Console.log(s.size, s.has(1), s.has(3))
Console.log(s.delete(1), s.size)
let sv = ""
for (const v of s.values()) {
  sv = sv + v
}
Console.log(sv)
s.clear()
Console.log(s.size)
"#,
        "2 true false 1\n9 2\ntrue false 1\nx,y,\n10,20,\n7\n5 true\n8\n3\n0\n2 true false\ntrue 1\n2\n0\n",
    );
}

#[test]
fn runs_stdlib_binary_typed_array_and_dataview() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let buf = new ArrayBuffer(8)
Console.log(buf.byteLength)
let dv = new DataView(buf)
dv.setInt16(0, 258, true)
Console.log(dv.getInt16(0, true), dv.getInt16(0, false))
dv.setUint8(2, 200)
Console.log(dv.getUint8(2))
dv.setFloat64(0, 1.5, true)
Console.log(dv.getFloat64(0, true))
let u8 = new Uint8Array(4)
u8[0] = 7
u8[1] = 255
Console.log(u8[0], u8[1], u8.length, u8.byteLength, u8.byteOffset)
let i16 = new Int16Array([1, -2, 300])
Console.log(i16[0], i16[1], i16[2], i16.length)
let view = new Uint16Array(buf, 2, 2)
view[0] = 400
Console.log(view[0], view.byteOffset, view.length, view.byteLength)
let f32 = new Float32Array([1.5, 2.5])
Console.log(f32[0], f32[1])
"#,
        "8\n258 513\n200\n1.5\n7 255 4 4 0\n1 -2 300 3\n400 2 2 4\n1.5 2.5\n",
    );
}

#[test]
fn runs_stdlib_console_methods_and_operator_protocols() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

Console.log("log")
Console.info("info")
Console.debug("debug")
Console.warn("warn")
Console.error("error")

class Box {
  constructor(public value: number) {}

  compareTo(other: Box): Ordering {
    if (this.value < other.value) {
      return Ordering.Less
    }
    if (this.value > other.value) {
      return Ordering.Greater
    }
    return Ordering.Equal
  }

  get(index: number): number {
    return this.value + index
  }

  set(index: number, value: number): void {
    this.value = value + index
  }

  equals(other: Box): boolean {
    return this.value == other.value
  }
}

let a = new Box(1)
let b = new Box(5)
Console.log(a < b, a > b, a <= b, a >= b, a == new Box(1), a != b)
Console.log(a[2])
a[1] = 10
Console.log(a.value)
"#,
        "log\ninfo\ndebug\nwarn\nerror\ntrue false true false true true\n3\n11\n",
    );
}

#[test]
fn class_and_interface_match_patterns_are_safe_on_primitive_subjects() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

interface Named {
  name(): string
}

class Dog implements Named {
  name(): string { return "dog" }
}

let n = 7
let s = "hi"
Console.log(match (n) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  (x: number) => "number",
  _ => "other",
})
Console.log(match (s) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  "hi" => "string",
  _ => "other",
})
"#,
        "number\nstring\n",
    );
}

#[test]
fn interface_match_binding_dispatches_method_calls() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

interface Named {
  name(): string
}

class Dog implements Named {
  constructor(public label: string) {}
  name(): string { return this.label }
}

class Cat implements Named {
  constructor(public label: string) {}
  greet(): string { return "hi" }
  name(): string { return this.label }
}

let d: unknown = new Dog("Rex")
let c: unknown = new Cat("Mia")
Console.log(match (d) {
  (named: Named) => named.name(),
  _ => "none",
})
Console.log(match (c) {
  (named: Named) => named.name(),
  _ => "none",
})
"#,
        "Rex\nMia\n",
    );
}

#[test]
fn overloaded_equality_result_keeps_boolean_kind_in_locals() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

class Box {
  constructor(public value: number) {}
  equals(other: Box): boolean { return this.value == other.value }
}

let a = new Box(1)
let b = new Box(2)
let same = a == b
let diff = a != b
Console.log(same, same.toString(), diff, diff.toString())
"#,
        "false false true true\n",
    );
}

#[test]
fn generator_next_after_completion_returns_undefined() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

function* nums() {
  yield 1
  return 3
}

let g = nums()
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d",
})
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
"#,
        "y1\nd3\ndundefined\ndundefined\n",
    );
}

#[test]
fn map_and_set_use_hashable_equals_and_hash_code_for_protocol_keys() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import type { Hashable } from "std/types"

class Key implements Hashable {
  constructor(public id: Int) {}

  equals(other: Key): Boolean {
    return this.id == other.id
  }

  hashCode(): Int {
    return this.id * 31
  }
}

let k1 = new Key(1)
let k1b = new Key(1)
let k2 = new Key(2)

let m = new Map()
m.set(k1, "one")
Console.log(m.size, m.has(k1b), m.get(k1b), m.has(k2))
m.set(k1b, "uno")
let kc = 0
for (const k of m.keys()) {
  kc = kc + 1
}
Console.log(m.size, m.get(k1), kc)
Console.log(m.delete(k1b), m.size)
m.set(k2, "two")
let kc2 = 0
for (const k of m.keys()) {
  kc2 = kc2 + 1
}
let vs = ""
for (const v of m.values()) {
  vs = vs + v
}
Console.log(kc2, vs)

let s = new Set()
s.add(k1)
s.add(k1b)
s.add(k2)
Console.log(s.size, s.has(new Key(1)), s.has(new Key(3)))
let removed = s.delete(new Key(2))
let sc = 0
for (const v of s.values()) {
  sc = sc + 1
}
Console.log(removed, s.size, sc)
"#,
        "1 true one false\n1 uno 1\ntrue 0\n1 two\n2 true false\ntrue 1 1\n",
    );
}

#[test]
fn map_and_set_keep_identity_for_equatable_only_reference_keys() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import type { Equatable } from "std/operator"

class EqKey implements Equatable<EqKey> {
  constructor(public id: Int) {}

  equals(other: EqKey): Boolean {
    return this.id == other.id
  }
}

let a = new EqKey(1)
let b = new EqKey(1)
let m = new Map()
m.set(a, "a")
Console.log(m.size, m.has(a), m.has(b), m.has(new EqKey(1)))

let s = new Set()
s.add(a)
s.add(b)
Console.log(s.size, s.has(a), s.has(b), s.has(new EqKey(1)))
"#,
        "1 true false false\n2 true true false\n",
    );
}

#[test]
fn hashable_protocol_propagates_through_interfaces_and_inheritance() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import type { Hashable } from "std/types"

interface Identified extends Hashable {
  id(): Int
}

class BaseKey implements Identified {
  constructor(public value: Int) {}

  id(): Int {
    return this.value
  }

  equals(other: BaseKey): Boolean {
    return this.value == other.value
  }

  hashCode(): Int {
    return this.value
  }
}

class ChildKey extends BaseKey {
  constructor(value: Int) {
    super(value)
  }
}

let m = new Map()
m.set(new ChildKey(7), "seven")
Console.log(m.has(new ChildKey(7)), m.get(new BaseKey(7)))

let s = new Set()
s.add(new ChildKey(8))
s.add(new BaseKey(8))
Console.log(s.size, s.has(new ChildKey(8)))
"#,
        "true seven\n1 true\n",
    );
}

#[test]
fn map_and_set_use_same_value_zero_for_float_keys() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let nan: Float = Float.getNaN()
let m = new Map()
m.set(nan, "nan")
m.set(0.0, "zero")
Console.log(m.has(nan), m.get(Float.getNaN()), m.has(-0.0))

let s = new Set()
s.add(nan)
s.add(Float.getNaN())
s.add(0.0)
s.add(-0.0)
Console.log(s.size, s.has(nan))
"#,
        "true nan true\n2 true\n",
    );
}

#[test]
fn array_iterators_follow_the_iterator_protocol() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let a = [10, 20, 30]
let keys = a.keys()
Console.log(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let entries = a.entries()
let first = entries.next()
Console.log(match (first) {
  IteratorResult.Yield(v) => v[0].toString() + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let values = a.values()
Console.log(match (values.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let it = a.iterator()
let same = it.iterator()
Console.log(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let empty = [].values()
Console.log(match (empty.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
values.dispose()
Console.log(match (values.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
let out = ""
for (const v of a.values()) {
  out = out + v.toString() + ","
}
Console.log(out)
"#,
        "0\n1\n0:10\n10\n10\n20\ndone\ndone\n10,20,30,\n",
    );
}

#[test]
fn map_iterators_and_for_of_follow_insertion_order() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let m = new Map()
m.set("a", 1)
m.set("b", 2)
let it = m.iterator()
let r1 = it.next()
Console.log(match (r1) {
  IteratorResult.Yield(v) => v[0] + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let same = it.iterator()
let r2 = same.next()
Console.log(match (r2) {
  IteratorResult.Yield(v) => v[0] + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(match (same.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
let out = ""
for (const k of m.keys()) {
  out = out + k
}
Console.log(out)
out = ""
for (const v of m.values()) {
  out = out + v.toString()
}
Console.log(out)
out = ""
for (const e of m) {
  out = out + e[0] + "=" + e[1].toString() + ";"
}
Console.log(out)
let empty = new Map()
Console.log(match (empty.keys().next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
"#,
        "a:1\nb:2\ndone\nab\n12\na=1;b=2;\ndone\n",
    );
}

#[test]
fn map_get_or_insert_variants_and_group_by() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let m = new Map()
Console.log(m.getOrInsert("a", 1), m.size)
Console.log(m.getOrInsert("a", 9), m.size)
Console.log(m.getOrInsert("b", undefined) == undefined, m.size, m.has("b"))

let calls = 0
let computed = new Map()
Console.log(computed.getOrInsertComputed("k", (key: String) => {
  calls = calls + 1
  return key + "!"
}))
Console.log(calls, computed.get("k"))
Console.log(computed.getOrInsertComputed("k", (key: String) => {
  calls = calls + 1
  return "other"
}))
Console.log(calls, computed.get("k"))
let neg = new Map()
let seen: Float = neg.getOrInsertComputed(-0.0, (key: Float) => 42.5)
let zero: Float = neg.get(0.0)
Console.log(seen, zero, neg.size)

let grouped = Map.groupBy([1, 2, 3, 4, 5], (value: Int) => value % 2)
Console.log(grouped.size)
let odds = grouped.get(1)
let evens = grouped.get(0)
let oddsOut = ""
for (const v of odds) {
  oddsOut = oddsOut + v.toString() + ","
}
let evensOut = ""
for (const v of evens) {
  evensOut = evensOut + v.toString() + ","
}
Console.log(oddsOut, evensOut)
let words = Map.groupBy("abca", (ch: String) => ch)
let aGroup = words.get("a")
let bGroup = words.get("b")
let aOut = ""
for (const v of aGroup) {
  aOut = aOut + v
}
let bOut = ""
for (const v of bGroup) {
  bOut = bOut + v
}
Console.log(words.size, aOut, bOut)
let groupedMap = Map.groupBy(new Map().set("x", 1), (entry: Array<unknown>) => "k")
Console.log(groupedMap.size)
"#,
        "1 1\n1 1\ntrue 2 true\nk!\n1 k!\nk!\n1 k!\n42.5 42.5 1\n2\n1,3,5, 2,4,\n3 aa b\n1\n",
    );
}

#[test]
fn map_and_set_constructors_consume_iterables() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let fromPairs = new Map([["a", 1], ["b", 2], ["a", 3]])
Console.log(fromPairs.size, fromPairs.get("a"), fromPairs.get("b"))
let copy = new Map(fromPairs)
copy.set("c", 4)
Console.log(fromPairs.size, copy.size, copy.get("b"))

let fromArray = new Set([1, 2, 2, 3])
Console.log(fromArray.size, fromArray.has(2), fromArray.has(9))
let fromString = new Set("a💡a")
Console.log(fromString.size)
let out = ""
for (const ch of fromString) {
  out = out + ch + ","
}
Console.log(out)
let fromSet = new Set(fromArray)
fromSet.add(4)
Console.log(fromArray.size, fromSet.size)
let fromMap = new Set(fromPairs)
Console.log(fromMap.size)
let emptyMap = new Map()
let emptySet = new Set()
Console.log(emptyMap.size, emptySet.size)
let nullSet = new Set(null)
let undefMap = new Map(undefined)
Console.log(nullSet.size, undefMap.size)
"#,
        "2 3 2\n2 3 2\n3 true false\n2\na,💡,\n3 4\n2\n0 0\n0 0\n",
    );
}

#[test]
fn string_normalize_supports_canonical_and_compatibility_forms() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
Console.log("e\u0301".normalize("NFC") == "\u00E9")
Console.log("\u00E9".normalize("NFD") == "e\u0301")
Console.log("e\u0301".normalize() == "\u00E9")
Console.log("\uFB01".normalize("NFKC") == "fi")
Console.log("\uFB01".normalize("NFKD") == "fi")
Console.log("\uFB01".normalize("NFC") == "\uFB01")
Console.log("\uAC00".normalize("NFD") == "\u1100\u1161")
Console.log("\u1100\u1161".normalize("NFC") == "\uAC00")
Console.log("a\u0315\u0300".normalize("NFD") == "a\u0300\u0315")
Console.log("\u212B".normalize("NFC") == "\u00C5")
Console.log("abc".normalize("NFKD"))
"#,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nabc\n",
    );
}

#[test]
fn array_from_async_consumes_iterables_and_awaits_steps() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

class Values {
  *values() {
    yield "x"
    yield "y"
  }
  iterator() {
    return this.values()
  }
}

async function main(): Promise<void> {
  let plain = await Array.fromAsync([1, 2, 3])
  Console.log(plain.length.toString(), plain[0].toString(), plain[2].toString())

  let promised = await Array.fromAsync([Promise.resolve(1), 2, Promise.resolve(3)])
  let total = 0
  for (const v of promised) {
    total += v
  }
  Console.log(total.toString())

  let mapped = await Array.fromAsync([2, 3], (value: number, index: number) => {
    return Promise.resolve(value * 10 + index)
  })
  Console.log(mapped[0].toString(), mapped[1].toString())

  let chars: Array<String> = await Array.fromAsync("a💡")
  Console.log(chars.length.toString(), chars.join(""))

  let fromSet = await Array.fromAsync(new Set([4, 5]))
  Console.log(fromSet.length.toString(), fromSet[0].toString(), fromSet[1].toString())

  let fromMap = await Array.fromAsync(new Map().set("k", 9))
  Console.log(fromMap.length.toString(), fromMap[0][0] + fromMap[0][1].toString())

  let custom: Array<String> = await Array.fromAsync(new Values())
  Console.log(custom.length.toString(), custom.join(""))

  let empty = await Array.fromAsync([])
  Console.log(empty.length.toString())
}

await main()
"#,
        "3 1 3\n6\n20 31\n2 a💡\n2 4 5\n1 k9\n2 xy\n0\n",
    );
}

#[test]
fn array_from_async_rejects_on_step_element_and_mapper_failures() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

class FailingStep {
  next(): Promise<IteratorResult<number, void>> {
    return Promise.reject(new Error("step"))
  }
}

class FailingIterable {
  iterator() {
    return new FailingStep()
  }
}

async function main(): Promise<void> {
  let elementReason = ""
  try {
    await Array.fromAsync([1, Promise.reject(new Error("element")), 3])
  } catch (e: Error) {
    elementReason = e.message
  }
  Console.log(elementReason)

  let mapperReason = ""
  let calls = 0
  try {
    await Array.fromAsync([1, 2, 3], (value: number) => {
      calls += 1
      if (value == 2) {
        return Promise.reject(new Error("mapper"))
      }
      return value
    })
  } catch (e: Error) {
    mapperReason = e.message
  }
  Console.log(mapperReason, calls.toString())

  let stepReason = ""
  try {
    await Array.fromAsync(new FailingIterable())
  } catch (e: Error) {
    stepReason = e.message
  }
  Console.log(stepReason)
}

await main()
"#,
        "element\nmapper 2\nstep\n",
    );
}

#[test]
fn set_iterators_and_algebra_follow_readonly_set_like_contract() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { IteratorResult, ReadonlySetLike } from "std/collections"

class IntBag implements ReadonlySetLike<number> {
  private items: Array<number>

  constructor(items: Array<number>) {
    this.items = items
  }

  get size(): number {
    return this.items.length
  }

  has(value: number): boolean {
    return this.items.includes(value)
  }

  keys(): IteratorObject<number> {
    return this.items.values()
  }
}

class WordBag implements ReadonlySetLike<String> {
  private items: Array<String>

  constructor(items: Array<String>) {
    this.items = items
  }

  get size(): number {
    return this.items.length
  }

  has(value: String): boolean {
    return this.items.includes(value)
  }

  keys(): IteratorObject<String> {
    return this.items.values()
  }
}

let s = new Set()
s.add(3)
s.add(1)
s.add(2)
s.add(1)
let keys = s.keys()
Console.log(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let values = s.values()
Console.log(match (values.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let entries = s.entries()
Console.log(match (entries.next()) {
  IteratorResult.Yield(v) => v[0].toString() + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let it = s.iterator()
let same = it.iterator()
Console.log(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let empty = new Set().values()
Console.log(match (empty.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
keys.dispose()
Console.log(match (keys.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})

let out = ""
let result = new Set([1, 2, 3]).difference(new Set([2]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2, 3]).intersection(new Set([3, 1]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2, 3]).intersection([2, 3, 4])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2, 3]).difference([2])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2]).union([2, 3])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2]).symmetricDifference(new Set([2, 3]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
Console.log(new Set([1, 2]).isDisjointFrom(new Set([3, 4])))
Console.log(new Set([1, 2]).isDisjointFrom(new Set([2, 3])))
Console.log(new Set().isDisjointFrom(new Set([1])))
Console.log(new Set([1, 2]).isSubsetOf(new Set([1, 2, 3])))
Console.log(new Set([1, 2, 3]).isSubsetOf(new Set([1, 2])))
Console.log(new Set().isSubsetOf(new Set([1])))
Console.log(new Set([1, 2, 3]).isSupersetOf(new Set([1, 2])))
Console.log(new Set([1, 2]).isSupersetOf(new Set([1, 2, 3])))
Console.log(new Set([1, 2]).isSupersetOf(new Set()))
out = ""
result = new Set([1, 2, 3]).intersection(new Map().set(2, "x"))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2]).difference(new Map().set(2, "x"))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)

let bag = new IntBag([2, 5])
out = ""
result = new Set([1, 2, 3]).difference(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2, 3]).intersection(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2]).intersection(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
Console.log(new Set([1, 2]).isSubsetOf(bag))
Console.log(new Set([2]).isSubsetOf(bag))
Console.log(new Set([2, 5, 7]).isSupersetOf(bag))
Console.log(new Set([2]).isSupersetOf(bag))
Console.log(new Set([1, 2]).isDisjointFrom(bag))
Console.log(new Set([3, 4]).isDisjointFrom(bag))
out = ""
result = new Set([1, 2]).union(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)
out = ""
result = new Set([1, 2]).symmetricDifference(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.log(out)

let words = new WordBag(["b", "c"])
let wordDiff = new Set(["a", "b"]).difference(new WordBag(["b"]))
Console.log(wordDiff.size, wordDiff.has("a"), wordDiff.has("b"))
let wordInter = new Set(["a", "b"]).intersection(words)
Console.log(wordInter.size, wordInter.has("b"), wordInter.has("a"))
let wordUnion = new Set(["a", "b"]).union(words)
Console.log(wordUnion.size, wordUnion.has("a"), wordUnion.has("b"), wordUnion.has("c"))
Console.log(new Set(["a"]).isSupersetOf(new WordBag(["a"])))
Console.log(new Set(["x"]).isDisjointFrom(new WordBag(["y"])))
"#,
        "3\n3\n3:3\n3\ndone\ndone\n1,3,\n3,1,\n2,3,\n1,3,\n1,2,3,\n1,3,\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\n2,\n1,\n1,3,\n2,\n2,\nfalse\ntrue\ntrue\nfalse\nfalse\ntrue\n1,2,5,\n1,5,\n1 true false\n1 true false\n3 true true true\ntrue\ntrue\n",
    );
}

#[test]
fn promise_try_invokes_synchronously_and_adopts_promises() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  let p = Promise.try(() => {
    order = order + "sync"
    return 5
  })
  Console.log(order)
  Console.log((await p).toString())

  let args = Promise.try((a: number, b: number) => a + b, 2, 3)
  Console.log((await args).toString())

  let adopted = await Promise.try(() => Promise.resolve(9))
  Console.log(adopted.toString())

  let rejectedReason = ""
  try {
    await Promise.try(() => Promise.reject(new Error("no")))
  } catch (e: Error) {
    rejectedReason = e.message
  }
  Console.log(rejectedReason)

  let directReason = ""
  try {
    await Promise.try(() => {
      return Promise.reject(new Error("direct"))
    })
  } catch (e: Error) {
    directReason = e.message
  }
  Console.log(directReason)

  let asyncReason = ""
  try {
    await Promise.try(async () => {
      await Promise.reject(new Error("async"))
      return 1
    })
  } catch (e: Error) {
    asyncReason = e.message
  }
  Console.log(asyncReason)
}

await main()
"#,
        "sync\n5\n5\n9\nno\ndirect\nasync\n",
    );
}

#[test]
fn generator_dispose_terminates_created_and_suspended_generators() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { IteratorResult } from "std/collections"

function* numbers() {
  Console.log("body")
  yield 1
  yield 2
  return 3
}

let created = numbers()
created.dispose()
Console.log(match (created.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})

let g = numbers()
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
g.dispose()
g.dispose()
Console.log(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})

let completed = numbers()
Console.log(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.log(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "y" + v.toString(),
})
completed.dispose()
Console.log(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
"#,
        "done\nbody\ny1\ndone\nbody\ny1\ny2\ny3\ndone\n",
    );
}
