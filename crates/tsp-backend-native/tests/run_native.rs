use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tsp_backend_native::{emit_module, emit_project};

fn run_native(llvm_ir: &str) -> Option<std::process::Output> {
    run_native_with_args(llvm_ir, &[], &[])
}

fn run_native_with_args(
    llvm_ir: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Option<std::process::Output> {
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
        .args(args)
        .envs(envs.iter().copied())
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

fn run_native_source_with(
    source: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Option<std::process::Output> {
    let assembly = emit_module(source, Path::new("in-memory-test.tsp")).unwrap();
    run_native_with_args(&assembly, args, envs)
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

Console.info(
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
Console.info(String.raw(template, 7, true))
Console.info(String.raw(template, "x"))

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
Console.info(String.raw(sourceTemplate, 9))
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
  Console.info("receiver")
  return 7
}
function operand(): Int {
  Console.info("operand")
  return 2
}

Console.info(receiver().add(operand()).subtract(3).multiply(5).divide(2).remainder(4).exponentiate(3))
Console.info((85).bitwiseAnd(15), (80).bitwiseOr(5), (85).bitwiseXor(15))
Console.info((1).leftShift(10), (-16).rightShift(2), (-16).unsignedRightShift(2))
Console.info((5).positive(), (5).negate(), (5).bitwiseNot())
Console.info((7).equals(7), (7).equals(2), (7).hashCode() == (7).hashCode())
Console.info((-1).compareTo(1) == Ordering.Less, (1).compareTo(1) == Ordering.Equal, (2).compareTo(1) == Ordering.Greater)
Console.info(true.not(), false.not().not(), true.equals(false), false.equals(false))
Console.info(true.hashCode() == true.not().not().hashCode())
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
Console.info((1.5).add(2.5).subtract(1).multiply(2.5).divide(1.5).remainder(3.0).exponentiate(2.0))
Console.info(nan.equals(nan), nan == nan, zero.equals(negative), zero.hashCode() == negative.hashCode())
Console.info((1.0).divide(negative).equals(Float.getNegativeInfinity()))
Console.info(nan.compareTo(infinity) == Ordering.Unordered, infinity.compareTo(nan) == Ordering.Unordered)
Console.info(zero.compareTo(negative) == Ordering.Equal, infinity.compareTo(negative) == Ordering.Greater)
Console.info((1.5).positive().compareTo(2) == Ordering.Less, nan < zero, nan >= zero)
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
Console.info(text.equals(same), text.equals("Aé"), text.hashCode() == same.hashCode())
Console.info(text.get(1), text[1], "".compareTo(text) == Ordering.Less)
Console.info("😀".compareTo("\ue000") == Ordering.Less, "😀" < "\ue000", text.compareTo(same) == Ordering.Equal)
let one = text.iterator()
let two = text.iterator()
const first = (): String => {
  return match (one.next()) {
    IteratorResult.Yield(value) => value,
    IteratorResult.Done(_) => "done",
  }
}
Console.info(first(), first())
let rest = ""
for (const value of one) {
  rest = rest.add(value)
}
Console.info(rest, first(), first())
let replay = ""
for (const value of two) {
  replay = replay.add("[").add(value).add("]")
}
Console.info(replay)
Console.info(match ("".iterator().next()) {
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
Console.info(format(error), error.cause == cause)
error.name = ""
Console.info("[" + error.toString() + "]")
error.message = ""
Console.info("[" + error.toString() + "]")
error.name = "Custom"
Console.info(format(error), format(new Error()))
let child = new Derived(cause)
Console.info(format(child), child.cause == cause)
error.cause = undefined
Console.info(error.cause == undefined)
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

Console.info(pick(1))
Console.info(pick("a"))
"#,
        "int\nstring\n",
    );
}

#[test]
fn traps_on_invalid_unicode_code_points() {
    let assembly = emit_module(
        r#"import { Console } from "std/process"
Console.info(String.fromCodePoint(0x110000))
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
    Console.info("tick")
  }
  Console.info("done")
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
    Console.info("tick")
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
      Console.info("cell")
    }
  }
  Console.info("done")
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
    Console.info(i.toString())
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
  Console.info("postfix done")
  let j = 0
  while (j < 3) {
    j += 1
  }
  Console.info("compound done")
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
  Console.info((0).toString())
  Console.info((-1).toString())
  Console.info((65535).toString())
  Console.info((65536).toString())
  Console.info((100000).toString())
  Console.info((-100000).toString())
  Console.info((1000000000).toString())
  Console.info((9007199254740991).toString())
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
  Console.info((~0).toString())
  Console.info((~(-1)).toString())
  Console.info((~5).toString())
  Console.info((+(-5)).toString())
  Console.info((-(-5)).toString())
  Console.info((!true).toString())
  Console.info((!false).toString())
  Console.info((-7 / 2).toString())
  Console.info((-7 % 2).toString())
  Console.info((2 ** 0).toString())
  Console.info((2 ** 10).toString())
  Console.info((3 ** 4).toString())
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
  Console.info((85 & 15).toString())
  Console.info((80 | 5).toString())
  Console.info((85 ^ 15).toString())
  Console.info((1 << 10).toString())
  Console.info(((-16) >> 2).toString())
  if ((-16) >>> 2 > 0) {
    Console.info("positive")
  } else {
    Console.info("not positive")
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
  Console.info("SIDE")
  return true
}

function main(): void {
  let a = false && side()
  let b = true || side()
  let c = true && side()
  let d = false || side()
  Console.info(a.toString() + "," + b.toString() + "," + c.toString() + "," + d.toString())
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
  Console.info(a.toString())
  a -= 3
  Console.info(a.toString())
  a *= 2
  Console.info(a.toString())
  a /= 4
  Console.info(a.toString())
  a %= 3
  Console.info(a.toString())
  a **= 2
  Console.info(a.toString())
  a &= 6
  Console.info(a.toString())
  a |= 1
  Console.info(a.toString())
  a ^= 3
  Console.info(a.toString())
  a <<= 2
  Console.info(a.toString())
  a >>= 1
  Console.info(a.toString())
  a >>>= 1
  Console.info(a.toString())
  let flag = true
  flag &&= false
  Console.info(flag.toString())
  flag ||= true
  Console.info(flag.toString())
  let missing: null = null
  missing ??= "default"
  Console.info(missing)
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
  Console.info(d.toString())
  Console.info(h.toString())
  Console.info((b + 8).toString())
  Console.info((d - 1).toString())
  Console.info((6 * 7).toString())
  Console.info((100 / 3).toString())
  Console.info((100 % 3).toString())
  Console.info((2 ** 10).toString())
  Console.info((h & 0x0f).toString())
  Console.info((1 << 8).toString())
  Console.info((b == 42).toString())
  Console.info((b < 100).toString())
  Console.info((b != 42).toString())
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
  Console.info(("abc" === s).toString())
  Console.info(("abc" !== "abd").toString())
  Console.info(("abc" === "abd").toString())
  Console.info(("a" < "b").toString())
  Console.info(("b" < "a").toString())
  Console.info(("ab" <= "ab").toString())
  Console.info(("z" > "a").toString())
  Console.info(("b" >= "b").toString())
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
  Console.info(null)
  Console.info(undefined)
  let x = null ?? 42
  Console.info(x.toString())
  let y = undefined ?? "hi"
  Console.info(y)
  let z = (42 as number) + 8
  Console.info(z.toString())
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
  Console.info((3.5 + 1.5).toString())
  Console.info((-2.25 + 1e2).toString())
  Console.info((10 + 0.5).toString())
  Console.info((7 / 2.0).toString())
  Console.info((2.5 * 4).toString())
  Console.info((5.5 % 2.0).toString())
  Console.info((2.0 ** 3).toString())
  Console.info((0.5 - 3.5).toString())
  Console.info((1.5 < 2.0).toString())
  Console.info((2.5 > 2.5).toString())
  Console.info((2.5 >= 2.5).toString())
  Console.info((1.5 == 1.5).toString())
  Console.info((1.5 != 2.0).toString())
  let f = 1.5
  f += 2.5
  Console.info(f.toString())
  f *= 2
  Console.info(f.toString())
  f /= 4
  Console.info(f.toString())
  Console.info(half(7).toString())
  Console.info(half(3.5).toString())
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
  Console.info(n > 5 ? 100 : 200)
  Console.info(n > 10 ? 100 : 200)
  Console.info(true ? 1 : 2)
  Console.info(false ? 1 : 2)
  Console.info(0 ? 10 : 20)
  Console.info(1 ? 10 : 20)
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
  Console.info(3 > 2 ? "yes" : "no")
  Console.info(1 > 2 ? "yes" : "no")
  let flag = 5 > 1 ? true : false
  Console.info(flag)
  Console.info(5 > 1 ? true : false)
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
  Console.info((bigger + 1).toString())
  Console.info((a > b ? a : b) * 2 > 10 ? "big" : "small")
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
  Console.info(arr.length.toString())
  let empty = []
  Console.info(empty.length.toString())
  Console.info("hello".length.toString())
  Console.info("".length.toString())
  Console.info([10, 20].length.toString())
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
  Console.info("a", "b", 42, true, null, 3.5)
  Console.info("only")
  Console.info(1, 2, 3)
  Console.info(true, false)
  Console.info("x", 1.25)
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
  Console.info()
  Console.info("after")
  Console.info()
  Console.info()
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
  Console.info(p.length.toString())
  Console.info(p[3].toString())
  Console.info(p[0].toString())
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
  Console.info(p.length.toString())
  Console.info(p[8].toString())
  Console.info(p[9].toString())
  Console.info(p[0].toString())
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
  Console.info(a[0].toString())
  Console.info(a[1].toString())
  Console.info(a[2].toString())
  a[1] = 99
  Console.info(a[1].toString())
  a[0] = a[2]
  Console.info(a[0].toString())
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
  Console.info(total.toString())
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
  Console.info(count.toString())
  Console.info("done")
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
    Console.info(v.toString())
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
  Console.info(p[0].toString())
  Console.info(p[1].toString())
  Console.info(p[2].toString())
  Console.info(p.length.toString())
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
  Console.info(inner.length.toString())
  let outer = [inner]
  Console.info(outer.length.toString())
  Console.info(outer[0].length.toString())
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
  Console.info(s.charAt(0))
  Console.info(s.charAt(4))
  Console.info(s.charAt(1) + s.charAt(1))
  Console.info(s.charAt(2) + s.charAt(2))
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
  Console.info("[" + s.charAt(5) + "]")
  Console.info("[" + s.charAt(-1) + "]")
  let empty = ""
  Console.info("[" + empty.charAt(0) + "]")
  Console.info(empty.length.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  let [c = 30, d = 40] = [7, 8]
  Console.info(c.toString())
  Console.info(d.toString())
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
  Console.info(second.toString())
  Console.info(rest.length.toString())
  Console.info(rest[0].toString())
  Console.info(rest[2].toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(rest.length.toString())
  let [x, y, ...more] = []
  Console.info(x.toString())
  Console.info(more.length.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
  Console.info(c.toString())
  Console.info(d.length.toString())
  Console.info(d[1].toString())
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
  Console.info(a.toString())
  let [[b = 9]] = []
  Console.info(b.toString())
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
  Console.info(a.toString())
  Console.info(b.toString())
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
  Console.info(add(2, 3).toString())
  Console.info(add(-1, 1).toString())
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
  Console.info(square(5).toString())
  Console.info(square(-3).toString())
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
  Console.info(greet("bob"))
  Console.info(greet("bob", "hi"))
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
  Console.info(greeting + ", " + name)
}

function compute(base, factor = 2, offset = 1): number {
  return base * factor + offset
}

function main(): void {
  greet("bob")
  greet("bob", "hi")
  Console.info(compute(5).toString())
  Console.info(compute(5, 10).toString())
  Console.info(compute(5, 10, 100).toString())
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
  Console.info(f().toString())
  Console.info(f(9).toString())
  Console.info(f(0).toString())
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
  Console.info(scale(3).toString())
  Console.info(scale(3, 10).toString())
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
  Console.info(scale(3).toString())
  Console.info(scale(3, 10).toString())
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
  Console.info(a)
}

function main(): void {
  one(1, Console.info("first"), Console.info("second"))
  Console.info(calls)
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
  Console.info(a.toString())
  a = 7
  Console.info(a.toString())
  let flag
  Console.info(flag.toString())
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
  Console.info(classify(0))
  Console.info(classify(1))
  Console.info(classify(42))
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
  Console.info(match (1) {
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
  Console.info(match (true) {
    true => "yes"
    false => "no"
  })
  Console.info(match (false) {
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
  Console.info(r)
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
  Console.info(match (undefined) {
    undefined => "undef!"
  })
  Console.info(match (null) {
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
  Console.info(match ("z") {
    "a" => "A"
  })
  Console.info(match ("a") {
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
  Console.info(match (5) {
    x if (x > 10) => "big"
    x => "small " + x.toString()
  })
  Console.info(match ("hi") {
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
  Console.info(classify(5))
  Console.info(classify(15))
  Console.info(classify(0))
  Console.info(classify(100))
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
  Console.info(match (5) {
    _ if (true) => "T"
    _ => "F"
  })
  Console.info(match (5) {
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
  Console.info(match (2) {
    (1 || 2 || 3) => "small"
    _ => "big"
  })
  Console.info(match (9) {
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
  Console.info(match (-1) {
    -1 => "neg"
    1 => "pos"
  })
  Console.info(match (1) {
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
  Console.info(r)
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
  Console.info(r)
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
  Console.info(match (s.length) {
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
      Console.info("hit")
      yield 30
    }
    _ => {
      let doubled = n * 2
      yield doubled + 1
    }
  }
}

Console.info(classify(3))
Console.info(classify(5))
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

  Console.info(Color.Red, Color.Green, Color.Blue)
Console.info(match (Color.Blue) {
  Color.Red => "r"
  Color.Blue => "b"
  _ => "other"
})
Console.info(unwrapOr(Option.Some(4), 99))
Console.info(unwrapOr(Option.Some(-2), 99))
Console.info(unwrapOr(Option.None(), 99))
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

Console.info(describe([]))
Console.info(describe([7]))
Console.info(describe([10, 20]))
Console.info(describe([10, 20, 30, 40]))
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

Console.info(Counter.value)
Console.info(Counter.inc(5))
Console.info(Counter.inc(2))
Console.info(Counter.Inner.triple(Counter.value))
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
Console.info(id<number>(combined.length).toString())
Console.info(sumAll(100, ...combined).toString())
Console.info(sumAll(50).toString())
Console.info(addPair([12, 30]).toString())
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
Console.info(c().toString(), c().toString(), c().toString())
Console.info(makeAdder(7)(8).toString())
Console.info(apply(21, double).toString())
let base = 5
Console.info(runThunk { base * base }.toString())
let cube = (n: number) => {
  n * n * n
}
Console.info(cube(3).toString())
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
Console.info(empty?.length, nums?.length)
Console.info(empty?.[1].toString(), nums?.[1].toString())

let maybeFn: () => number = null
let realFn = () => 77
Console.info(maybeFn?.().toString(), realFn?.().toString())

let sum = 0
let pairs = [[1, 2], [3, 4], [5, 6]]
for (let [x, y] of pairs) {
  sum += x * y
}
Console.info(sum)

for (let k in nums) {
  Console.info(k)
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
Console.info(greet(a))
Console.info(d.breed)
Console.info(d.energy)
d.energy = 42
Console.info(d.energy)
Console.info(Animal.total())
Console.info(d instanceof Dog, d instanceof Animal, a instanceof Dog)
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
Console.info(child.label() + "|" + box.value)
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
Console.info(s.x, s.y)
Console.info(neg.x, neg.y)
Console.info(s == new Vec2(4, 6), s != new Vec2(4, 6))
Console.info(areaTag(s))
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
    Console.info("open:" + label)
  }

  dispose(): void {
    Console.info("close:" + this.label)
  }
}

function work(): number {
  using first = new Guard("A")
  using second = new Guard("B")
  Console.info("body")
  return 99
}

Console.info(work())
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

Console.info(sum10(1, 2, 3, 4, 5, 6, 7, 8, 9, 10))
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
Console.info(res.toString())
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
    Console.info("fin:" + kind.toString())
  }
}

Console.info(await runCase(0))
Console.info(await runCase(1))
Console.info(await runCase(2))
Console.info(await runCase(3))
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
    Console.info("open:" + name)
  }

  async dispose(): Promise<void> {
    Console.info("close:" + this.name)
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
Console.info(total.toString())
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

Console.info(plus(3, 4), triple(5), answer)
Console.info(counter, bump(7), counter)
Console.info(MathNS.add(10, 20), Barrel.Color.Blue)

let p = new Point3D(1, 2, 3)
Console.info(p.sum(), p instanceof Point, p instanceof Point3D)

let o = Opt.Some(99)
let v = match (o) {
  Opt.Some(n) => n + 1,
  Opt.None() => 0,
}
Console.info(v, Color.Green)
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
Console.info(match (r1) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.info(match (r2) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.info(match (r3) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d" + v.toString(),
})
Console.info(match (r4) {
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
Console.info(sum)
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
    Console.info("fin")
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
Console.info(out)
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
Console.info(match (it.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(total)
let direct = 0
for (let v of r.values()) {
  direct += v
}
Console.info(direct)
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
  Console.info(values.length.toString())
  Console.info(values[0] + "|" + values[1])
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
  Console.info(values.length.toString())
  Console.info(values[0] + "|" + values[1])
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
Console.info(sum)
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

Console.info(new DefaultGreeter().greet())
Console.info(new DefaultGreeter().base())
Console.info(new OverrideGreeter().greet())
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
Console.info(p.sum(), q.sum())
let p3 = Point3D(1, 2, 3)
Console.info(p3.total())
let args = [7, 8]
let made = Pair.Make(...args)
Console.info(match (made) {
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
Console.info(b.n)
Console.info(++b.n)
Console.info(--b.n)
let a = [1, 2, 3]
a[1]++
Console.info(a[1])
++a[2]
Console.info(a[2])
--a[0]
Console.info(a[0])

let total = 0
for (let i = 0, j = 10; i < 3; i++) {
  total += i + j
}
Console.info(total)

let pairs = [[1, 2], [3, 4]]
let sum = 0
for (let [k, v] of pairs) {
  sum += k * v
}
Console.info(sum)
"#,
        "6\n7\n6\n3\n4\n0\n33\n14\n",
    );
}

#[test]
fn runs_array_rendering_and_template_interpolation() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let arr = [1, 2, 3]
Console.info(arr)
Console.info("run:" + arr)
Console.info(`values=${arr}`)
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

Console.info(classify(1), classify(Infinity), classify(-Infinity), classify(NaN))
Console.info(kindInt(1), kindInt(2), kindString("a"), kindString("b"), kindBoolean(true), kindBoolean(false))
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
Console.info(u.name, u.active)
Console.info(u.describe())
let v = new User("Bob", 20)
Console.info(v.describe())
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
Console.info(arr[i])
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
Console.info(s[i])
"#,
    );
}

#[test]
fn traps_on_int_division_and_remainder_by_zero() {
    assert_native_trap(
        r#"import { Console } from "std/process"

let zero: Int = 0
Console.info((10 / zero).toString())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let zero: Int = 0
Console.info((10 % zero).toString())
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

Console.info(toB(new A()).b())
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

Console.info(d instanceof Named, d instanceof Aged, c instanceof Named)
Console.info(d instanceof Base, new Dog("A") instanceof Base)
Console.info(match (d) {
  (x: Aged) => "aged",
  (x: Named) => "named",
  _ => "none",
})
Console.info(match (c) {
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

Console.info(bn instanceof Box<number>, bn instanceof Box<string>)
Console.info(bs instanceof Box<string>, bs instanceof Box<number>)
Console.info(isInstance<Dog>(d), isInstance<Animal>(d), isInstance<Cat>(d))
Console.info(isInstance(d), isInstance<Animal>(c))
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

Console.info(d instanceof (Animal & Runner), d instanceof (Animal | Rock))
Console.info(r instanceof (Animal | Runner), r instanceof (Animal & Runner))
let checked = d as (Animal & Runner)
Console.info(checked instanceof Animal, checked instanceof Runner)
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
Console.info("unreachable")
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
  Console.info(order)

  let chained = Promise.resolve(10)
    .then((v: number) => v + 5)
    .then((v: number) => v * 2)
  Console.info((await chained).toString())

  let caught = Promise.reject(new Error("boom"))
    .catch((e: Error) => "caught:" + (e != null).toString())
  Console.info(await caught)

  let fin = Promise.resolve(7).finally(() => {
    order = order + "f"
  })
  Console.info((await fin).toString())
  Console.info(order)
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
import { Promise, SettleMode } from "std/async"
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
  Console.info(all.length.toString(), total.toString())

  let race = await Promise.race([Promise.resolve(9), Promise.resolve(8)])
  Console.info(race.toString())

  let settled = await Promise.all([
    Promise.resolve(5),
    Promise.reject(new Error("bad")),
  ], SettleMode.AllSettled)
  let out = ""
  for (let item of settled) {
    out = out + match (item) {
      Promise.SettledResult.Fulfilled(v) => "F" + v.toString(),
      Promise.SettledResult.Rejected(r) => "R",
    }
  }
  Console.info(out)

  let any = await Promise.any([
    Promise.reject(new Error("x")),
    Promise.resolve(4),
  ])
  Console.info(any.toString())

  let pending = Promise.withResolvers<number>()
  pending.resolve(11)
  Console.info((await pending.promise).toString())

  let emptyFailFast = await Promise.all([])
  let emptyAllSettled = await Promise.all([], SettleMode.AllSettled)
  Console.info(emptyFailFast.length.toString(), emptyAllSettled.length.toString())

  let anyEmpty = ""
  try {
    await Promise.any([])
  } catch (e: Error) {
    anyEmpty = e.message
  }
  Console.info(anyEmpty)
}

await main()
"#,
        "3 6\n9\nF5R\n4\n11\n0 0\nAll promises were rejected\n",
    );
}

#[test]
fn promise_self_resolution_traps() {
    assert_native_trap(
        r#"import { Promise } from "std/async"

let saved: unknown = undefined
let p = new Promise<number>((resolve) => {
  saved = resolve
})
saved(p)
"#,
    );
    assert_native_trap(
        r#"import { Promise } from "std/async"

let wr = Promise.withResolvers<number>()
wr.resolve(wr.promise)
"#,
    );
}

#[test]
fn promise_all_modes_and_empty_inputs() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, SettleMode } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let failFast = ""
  try {
    await Promise.all([Promise.resolve(1), Promise.reject(new Error("ff"))], SettleMode.FailFast)
  } catch (e: Error) {
    failFast = e.message
  }
  Console.info(failFast)

  let omitted = ""
  try {
    await Promise.all([Promise.reject(new Error("omit"))])
  } catch (e: Error) {
    omitted = e.message
  }
  Console.info(omitted)

  let settled = await Promise.all([Promise.resolve(7), Promise.reject(new Error("all"))], SettleMode.AllSettled)
  let out = ""
  for (let item of settled) {
    out = out + match (item) {
      Promise.SettledResult.Fulfilled(v) => "F" + v.toString() + ";",
      Promise.SettledResult.Rejected(e) => "R;",
    }
  }
  Console.info(out)

  let emptyFailFast = await Promise.all([])
  let emptyExplicit = await Promise.all([], SettleMode.FailFast)
  let emptyAllSettled = await Promise.all([], SettleMode.AllSettled)
  Console.info(emptyFailFast.length.toString(), emptyExplicit.length.toString(), emptyAllSettled.length.toString())

  let anyError = ""
  try {
    await Promise.any([])
  } catch (e: Error) {
    anyError = e.name + ":" + e.message
  }
  Console.info(anyError)
}

await main()
"#,
        "ff\nomit\nF7;R;\n0 0 0\nError:All promises were rejected\n",
    );
}

#[test]
fn abort_controller_and_signal_listeners() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { AbortController, AbortSignal } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let ctrl = new AbortController()
  let sig = ctrl.signal
  let order = ""
  let reg1 = sig.onAbort((reason: Error | undefined) => {
    order = order + "1:" + (reason == undefined ? "none" : reason.message)
  })
  let reg2 = sig.onAbort((reason: Error | undefined) => {
    order = order + "2;"
  })
  reg1.dispose()
  ctrl.abort(new Error("first"))
  ctrl.abort(new Error("second"))
  Console.info(order, sig.aborted, sig.reason == undefined ? "none" : sig.reason.message)

  let late = ""
  sig.onAbort((reason: Error | undefined) => {
    late = late + (reason == undefined ? "none" : reason.message)
  })
  Console.info(late)

  let stopped = new AbortController()
  let never = ""
  let sub = stopped.signal.onAbort((reason: Error | undefined) => {
    never = never + "x"
  })
  sub.dispose()
  stopped.abort()
  Console.info(never, stopped.signal.aborted, stopped.signal.reason == undefined)

  let viaDispose = new AbortController()
  viaDispose.abort(new Error("keep"))
  viaDispose.dispose()
  Console.info(viaDispose.signal.aborted, viaDispose.signal.reason == undefined ? "none" : viaDispose.signal.reason.message)

  let staticSig = AbortSignal.abort(new Error("static"))
  let staticMsg = ""
  staticSig.onAbort((reason: Error | undefined) => {
    staticMsg = (reason == undefined ? "none" : reason.message)
  })
  Console.info(staticSig.aborted, staticMsg)

  let plain = AbortSignal.abort()
  let plainReason = ""
  plain.onAbort((reason: Error | undefined) => {
    plainReason = reason == undefined ? "none" : reason.message
  })
  Console.info(plainReason)

  let waited = ""
  let pending = new AbortController()
  let waitPromise = pending.signal.waitAborted()
  pending.abort(new Error("awaited"))
  let waitedReason = await waitPromise
  waited = waitedReason == undefined ? "none" : waitedReason.message
  Console.info(waited)

  let already = AbortSignal.abort(new Error("already"))
  Console.info((await already.waitAborted()) == undefined ? "none" : "already")
}

await main()
"#,
        "2; true first\nfirst\n true true\ntrue keep\ntrue static\nnone\nawaited\nalready\n",
    );
}

#[test]
fn abort_signal_timeout_and_any() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { AbortController, AbortSignal } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let timed = AbortSignal.timeout(0)
  let timedReason = await timed.waitAborted()
  let msg = timedReason == undefined ? "none" : timedReason.message
  Console.info(timed.aborted, msg)

  let first = new AbortController()
  let second = new AbortController()
  let combined = AbortSignal.any([first.signal, second.signal])
  let seen = ""
  combined.onAbort((reason: Error | undefined) => {
    seen = (reason == undefined ? "none" : reason.message)
  })
  second.abort(new Error("second"))
  first.abort(new Error("first"))
  Console.info(combined.aborted, seen)

  let pre = AbortSignal.any([AbortSignal.abort(new Error("pre"))])
  Console.info(pre.aborted, pre.reason == undefined ? "none" : pre.reason.message)

  let empty = AbortSignal.any([])
  Console.info(empty.aborted, empty.reason == undefined)
}

await main()
"#,
        "true The operation was aborted due to timeout\ntrue second\ntrue pre\nfalse true\n",
    );
    assert_native_trap(
        r#"import { AbortSignal } from "std/async"

AbortSignal.timeout(-1)
"#,
    );
}

#[test]
fn using_abort_controller_disposes_signal() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { AbortController } from "std/async"

function run(): void {
  using ctrl = new AbortController()
  Console.info(ctrl.signal.aborted)
}

run()
"#,
        "false\n",
    );
}

#[test]
fn runs_timer_and_abort_controller() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, AbortController, AbortSignal, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  using late = Timer.timeout(20, () => { order = order + "late" })
  let cancelled = Timer.timeout(5, () => { order = order + "cancel" })
  cancelled.dispose()
  await Timer.sleep(1)
  order = order + "early"
  Console.info(order)

  await Timer.sleep(0)
  order = order + ",zero"
  Console.info(order)

  let ctrl = new AbortController()
  Console.info(ctrl.signal.aborted)
  ctrl.abort(new Error("stop"))
  Console.info(ctrl.signal.aborted)
  let reason = ctrl.signal.reason
  Console.info(reason != null)
  let sig2 = AbortSignal.abort()
  Console.info(sig2.aborted)
}

await main()
"#,
        "early\nearly,zero\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn timer_sleep_and_signal_cancellation() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { AbortController, AbortSignal, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  await Timer.sleep(1)
  Console.info("slept")

  let controller = new AbortController()
  let waiting = Timer.sleep(50, controller.signal)
  controller.abort(new Error("cancel sleep"))
  let message = ""
  try {
    await waiting
  } catch (error: Error) {
    message = error.message
  }
  Console.info("cancel:" + message)

  let withoutReason = new AbortController()
  let second = Timer.sleep(50, withoutReason.signal)
  withoutReason.abort()
  let fallback = ""
  try {
    await second
  } catch (error: Error) {
    fallback = error.message
  }
  Console.info("fallback:" + fallback)

  let preAborted = ""
  try {
    await Timer.sleep(50, AbortSignal.abort(new Error("pre")))
  } catch (error: Error) {
    preAborted = error.message
  }
  Console.info("pre:" + preAborted)
}

await main()
"#,
        "slept\ncancel:cancel sleep\nfallback:Aborted\npre:pre\n",
    );
}

#[test]
fn timer_timeout_callback_using_reset_and_active() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Timer } from "std/async"

async function main(): Promise<void> {
  let fired = 0
  let timer = Timer.timeout(2, () => { fired = fired + 1 })
  Console.info("active:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("fired:" + fired.toString() + ":" + timer.active.toString())

  timer.reset(2)
  Console.info("resetActive:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("resetFired:" + fired.toString() + ":" + timer.active.toString())

  timer.reset()
  Console.info("reuseDelay:" + timer.active.toString())
  timer.dispose()
  timer.dispose()
  Console.info("disposed:" + timer.active.toString())

  timer.reset(2)
  Console.info("reactivated:" + timer.active.toString())
  await Timer.sleep(30)
  Console.info("reactivatedFired:" + fired.toString() + ":" + timer.active.toString())

  let scopedFired = false
  {
    using scoped = Timer.timeout(2, () => { scopedFired = true })
    Console.info("scopedActive:" + scoped.active.toString())
  }
  await Timer.sleep(30)
  Console.info("scopedFired:" + scopedFired.toString())
}

await main()
"#,
        "active:true\nfired:1:false\nresetActive:true\nresetFired:2:false\nreuseDelay:true\ndisposed:false\nreactivated:true\nreactivatedFired:3:false\nscopedActive:true\nscopedFired:false\n",
    );
}

#[test]
fn timer_timeout_attaches_limit_to_promise() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let value = await Timer.timeout(1000, Promise.resolve(7))
  Console.info("value:" + value.toString())

  let taskError = ""
  try {
    await Timer.timeout(1000, Promise.reject(new Error("task")))
  } catch (error: Error) {
    taskError = error.message
  }
  Console.info("taskError:" + taskError)

  let pending = Promise.withResolvers<number>()
  let timeoutMessage = ""
  try {
    await Timer.timeout(2, pending.promise)
  } catch (error: Error) {
    timeoutMessage = error.message
  }
  Console.info("timeout:" + timeoutMessage)
}

await main()
"#,
        "value:7\ntaskError:task\ntimeout:Operation timed out\n",
    );
}

#[test]
fn timer_interval_yields_ticks_and_stops_on_early_exit() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise, Timer } from "std/async"
import { Error } from "std"

async function collect(): Promise<string> {
  let text = ""
  for await (let tick of Timer.interval(1)) {
    text = text + tick.toString()
    if (tick === 1) {
      return text
    }
  }
  return text
}

async function fail(): Promise<void> {
  for await (let tick of Timer.interval(1)) {
    if (tick === 1) {
      await Promise.reject(new Error("boom"))
    }
  }
}

async function main(): Promise<void> {
  let ticks = ""
  for await (let tick of Timer.interval(1)) {
    ticks = ticks + tick.toString()
    if (tick === 2) {
      break
    }
  }
  Console.info("break:" + ticks)
  Console.info("return:" + (await collect()))

  let caught = ""
  try {
    await fail()
  } catch (error: Error) {
    caught = error.message
  }
  Console.info("throw:" + caught)
}

await main()
"#,
        "break:012\nreturn:01\nthrow:boom\n",
    );
}

#[test]
fn timer_interval_signal_cancellation() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { AbortController, AbortSignal, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let controller = new AbortController()
  let ticks = ""
  let message = ""
  try {
    for await (let tick of Timer.interval(1, controller.signal)) {
      ticks = ticks + tick.toString()
      if (tick === 1) {
        controller.abort(new Error("stopped"))
      }
    }
  } catch (error: Error) {
    message = error.message
  }
  Console.info("signal:" + ticks + ":" + message)

  let preMessage = ""
  try {
    for await (let tick of Timer.interval(1, AbortSignal.abort())) {
      preMessage = "yielded"
    }
  } catch (error: Error) {
    preMessage = error.message
  }
  Console.info("pre:" + preMessage)

  let withoutReason = new AbortController()
  let fallback = ""
  try {
    for await (let tick of Timer.interval(1, withoutReason.signal)) {
      withoutReason.abort()
    }
  } catch (error: Error) {
    fallback = error.message
  }
  Console.info("fallback:" + fallback)
}

await main()
"#,
        "signal:01:stopped\npre:Aborted\nfallback:Aborted\n",
    );
}

#[test]
fn timer_negative_milliseconds_trigger_trap() {
    assert_native_trap(
        r#"import { Timer } from "std/async"
Timer.sleep(-1)
Console.info("unreachable")
"#,
    );
    assert_native_trap(
        r#"import { Timer } from "std/async"
Timer.timeout(-1, () => {})
Console.info("unreachable")
"#,
    );
    assert_native_trap(
        r#"import { Promise, Timer } from "std/async"
Timer.timeout(-1, Promise.resolve(1))
Console.info("unreachable")
"#,
    );
    assert_native_trap(
        r#"import { Timer } from "std/async"
Timer.interval(-1)
Console.info("unreachable")
"#,
    );
    assert_native_trap(
        r#"import { Timer } from "std/async"
let timer = Timer.timeout(10, () => {})
timer.reset(-1)
Console.info("unreachable")
"#,
    );
    assert_native_trap(
        r#"import { AbortSignal } from "std/async"
AbortSignal.timeout(-1)
Console.info("unreachable")
"#,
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
Console.info(sum.toString())
"#,
        "600258890\n",
    );
}

#[test]
fn runs_stdlib_string_methods_and_conversion() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let s = "  Hello World  "
Console.info(s.trim())
Console.info("hello".charAt(1))
Console.info("hello".charCodeAt(0))
Console.info("hello".at(-1))
Console.info("hello".indexOf("l"))
Console.info("hello".lastIndexOf("l"))
Console.info("hello".includes("ell"), "hello".startsWith("he"), "hello".endsWith("lo"))
Console.info("hello".slice(1, 4), "hello".slice(-2), "hello".substring(1, 3))
Console.info("AbC".toLowerCase(), "AbC".toUpperCase())
Console.info("ab".repeat(3))
Console.info("42".padStart(5, "0"), "ab".padEnd(4, "*"))
let parts = "a,b,c".split(",")
Console.info(parts.length, parts.join("|"))
Console.info("hello world".replace("o", "0"))
Console.info("hello world".replaceAll("o", "0"))
Console.info("ab".concat("!", "?"))
Console.info(String(42), String(3.5), String(true), String(null), String(undefined))
Console.info(String(255))
Console.info("abc".length, "abc".toString())
"#,
        "Hello World\ne\n104\no\n2\n3\ntrue true true\nell lo el\nabc ABC\nababab\n00042 ab**\n3 a|b|c\nhell0 world\nhell0 w0rld\nab!?\n42 3.5 true null undefined\n255\n3 abc\n",
    );
}

#[test]
fn runs_stdlib_string_well_formed_and_error_fields() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.info("abc".isWellFormed(), "a💡".isWellFormed(), "".isWellFormed())
Console.info("a💡".toWellFormed())
let root = new Error("root")
let e = new Error("outer", root)
Console.info(e.message, e.name, e.toString(), e.cause?.message)
e.name = "Custom"
e.message = "changed"
e.cause = undefined
Console.info(e.name, e.message, e.toString(), e.cause == undefined, e.stack == undefined)
"#,
        "true true true\na💡\nouter Error Error: outer root\nCustom changed Custom: changed true true\n",
    );
}

#[test]
fn runs_stdlib_float_formatting() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.info(Float.getNaN().isNaN(), Float.getPositiveInfinity().isFinite(), Float.getNegativeInfinity().isNaN())
let n: Int = 255
Console.info(n.toString(16), n.toString(2))
let f: Float = 3.14159
Console.info(f.toFixed(2))
"#,
        "true false false\nff 11111111\n3.14\n",
    );
}

#[test]
fn runs_stdlib_int_symbol_object_error() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let b: Int = 255
Console.info(b.toString(16), b.toString(10))
let s1 = Symbol("tag")
let s2 = Symbol("tag")
Console.info(s1 == s2, s1 == s1, s1.description)
Console.info(Symbol.iterator == Symbol.iterator)
let e = new Error("boom")
Console.info(e.message, e.name, e.toString())
Console.info(Boolean(""), Boolean("x"), Boolean(0), Boolean(1))
Console.info(Object.is(0.0, -0.0), Object.is(0.0, 0.0), Object.is(Float.getNaN(), Float.getNaN()))
"#,
        "ff 255\nfalse true tag\ntrue\nboom Error Error: boom\nfalse true false true\nfalse true true\n",
    );
}

#[test]
fn runs_stdlib_array_methods_and_higher_order_closures() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.info(a.length, a[1], a.at(-1))
Console.info(a.firstIndexOf(3), a.lastIndexOf(2), a.includes(4), a.includes(9))
let b = a.slice(1, 3)
Console.info(b.join("-"))
let c = a.concat([5, 6])
Console.info(c.length, c.join(","))
let r = [1, 2, 3].reverse()
Console.info(r.join(","))
let filled = [1, 2, 3, 4].fill(9, 1, 3)
Console.info(filled.join(","))
let sp = [1, 2, 3, 4, 5]
let removed = sp.splice(1, 2, 8, 9)
Console.info(removed.join(","), sp.join(","))
let q = [1, 2]
q.push(3)
Console.info(q.join(","))
Console.info(q.pop(), q.join(","))
q.unshift(0)
Console.info(q.join(","))
Console.info(q.shift(), q.join(","))
let nums = [1, 2, 3, 4, 5]
let doubled = nums.map((x: number) => x * 2)
Console.info(doubled.join(","))
let evens = nums.filter((x: number) => x % 2 == 0)
Console.info(evens.join(","))
Console.info(nums.reduce((acc: number, x: number) => acc + x, 0))
Console.info([1, 2, 3].reduceRight((acc: number, x: number) => acc * 10 + x, 0))
Console.info(nums.findFirst((x: number) => x > 3), nums.findFirstIndex((x: number) => x > 3))
Console.info(nums.some((x: number) => x == 5), nums.every((x: number) => x > 0))
let nested = [[1, 2], [3, [4]]]
Console.info(nested.flat(2).join(","))
let fm = [1, 2].flatMap((x: number) => [x, x * 10])
Console.info(fm.join(","))
let sorted = [3, 1, 2].sort()
Console.info(sorted.join(","))
Console.info(Array.from([7, 8]).join(","))
Console.info(Array.from([4, 5]).join(","))
"#,
        "4 2 4\n2 1 true false\n2-3\n6 1,2,3,4,5,6\n3,2,1\n1,9,9,4\n2,3 1,8,9,4,5\n1,2,3\n3 1,2\n0,1,2\n0 1,2\n2,4,6,8,10\n2,4\n15\n321\n4 3\ntrue true\n1,2,3,4\n1,10,2,20\n1,2,3\n7,8\n4,5\n",
    );
}

#[test]
fn handles_large_integer_array_join_and_default_sort_without_dereferencing_integers() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

Console.info([70000].join(" "))
Console.info([70001, 70000].sort().join(" "))
Console.info(["x", "y"].join(","))
"#,
        "70000\n70000 70001\nx,y\n",
    );
}

#[test]
fn runs_stdlib_array_edge_methods_and_negative_from_index() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.info(a.copyWithin(1, 2).join(","))
Console.info([1, 2, 3, 4].copyWithin(-2, 0, 2).join(","))
Console.info([1, 2, 3, 4].findLast((x: number) => x < 3), [1, 2, 3, 4].findLastIndex((x: number) => x < 3))
Console.info([1, 2, 3].with(-1, 9).join(","))
let orig = [1, 2, 3, 4]
let ts = orig.toSpliced(1, 2, 8, 9)
Console.info(orig.join(","), ts.join(","))
Console.info([1, 2].concat(3, [4, 5]).join(","))
let d = [1, 2, 3]
Console.info(d.get(1))
d.set(1, 8)
Console.info(d.join(","))
Console.info([1, 2, 1].firstIndexOf(1, -1), [1, 2, 1].lastIndexOf(1, -2), [1, 2, 1].includes(2, -1))
Console.info([1, 2].toString())
Console.info(Array.from([1, 2], (x: number) => x * 10).join(","))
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
Console.info(m.size, m.has("a"), m.has("c"), m.get("a"))
m.set("a", 9)
Console.info(m.get("a"), m.size)
Console.info(m.delete("a"), m.has("a"), m.size)
let m2 = new Map()
m2.set("x", 10)
m2.set("y", 20)
let ks = ""
for (const k of m2.keys()) {
  ks = ks + k + ","
}
Console.info(ks)
let vs = ""
for (const v of m2.values()) {
  vs = vs + v + ","
}
Console.info(vs)
let m3 = new Map()
m3.set(true, 7)
Console.info(m3.get(true))
let key = Symbol("k")
m3.set(key, 5)
Console.info(m3.get(key), m3.has(key))
let objKey = [1, 2]
m3.set(objKey, 8)
Console.info(m3.get(objKey))
let ec = 0
for (const e of m3.entries()) {
  ec = ec + 1
}
Console.info(ec)
m3.clear()
Console.info(m3.size)
let s = new Set()
s.add(1)
s.add(2)
s.add(2)
Console.info(s.size, s.has(1), s.has(3))
Console.info(s.delete(1), s.size)
let sv = ""
for (const v of s.values()) {
  sv = sv + v
}
Console.info(sv)
s.clear()
Console.info(s.size)
"#,
        "2 true false 1\n9 2\ntrue false 1\nx,y,\n10,20,\n7\n5 true\n8\n3\n0\n2 true false\ntrue 1\n2\n0\n",
    );
}

#[test]
fn runs_stdlib_console_methods_and_operator_protocols() {
    let source = r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

Console.info("info")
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
Console.info(a < b, a > b, a <= b, a >= b, a == new Box(1), a != b)
Console.info(a[2])
a[1] = 10
Console.info(a.value)
"#;
    let Some(output) = run_native_source_with(source, &[], &[]) else {
        return;
    };
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        normalize_stdout(&output.stdout),
        "info\ntrue false true false true true\n3\n11\n"
    );
    assert_eq!(normalize_stdout(&output.stderr), "warn\nerror\n");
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
Console.info(match (n) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  (x: number) => "number",
  _ => "other",
})
Console.info(match (s) {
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
Console.info(match (d) {
  (named: Named) => named.name(),
  _ => "none",
})
Console.info(match (c) {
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
Console.info(same, same.toString(), diff, diff.toString())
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
Console.info(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "d",
})
Console.info(match (g.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
Console.info(match (g.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => match (v) {
    undefined => "dundefined",
    _ => "d" + v.toString(),
  }
})
Console.info(match (g.next()) {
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
Console.info(m.size, m.has(k1b), m.get(k1b), m.has(k2))
m.set(k1b, "uno")
let kc = 0
for (const k of m.keys()) {
  kc = kc + 1
}
Console.info(m.size, m.get(k1), kc)
Console.info(m.delete(k1b), m.size)
m.set(k2, "two")
let kc2 = 0
for (const k of m.keys()) {
  kc2 = kc2 + 1
}
let vs = ""
for (const v of m.values()) {
  vs = vs + v
}
Console.info(kc2, vs)

let s = new Set()
s.add(k1)
s.add(k1b)
s.add(k2)
Console.info(s.size, s.has(new Key(1)), s.has(new Key(3)))
let removed = s.delete(new Key(2))
let sc = 0
for (const v of s.values()) {
  sc = sc + 1
}
Console.info(removed, s.size, sc)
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
Console.info(m.size, m.has(a), m.has(b), m.has(new EqKey(1)))

let s = new Set()
s.add(a)
s.add(b)
Console.info(s.size, s.has(a), s.has(b), s.has(new EqKey(1)))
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
Console.info(m.has(new ChildKey(7)), m.get(new BaseKey(7)))

let s = new Set()
s.add(new ChildKey(8))
s.add(new BaseKey(8))
Console.info(s.size, s.has(new ChildKey(8)))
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
Console.info(m.has(nan), m.get(Float.getNaN()), m.has(-0.0))

let s = new Set()
s.add(nan)
s.add(Float.getNaN())
s.add(0.0)
s.add(-0.0)
Console.info(s.size, s.has(nan))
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
Console.info(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let entries = a.entries()
let first = entries.next()
Console.info(match (first) {
  IteratorResult.Yield(v) => v[0].toString() + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let values = a.values()
Console.info(match (values.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let it = a.iterator()
let same = it.iterator()
Console.info(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let empty = [].values()
Console.info(match (empty.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
values.dispose()
Console.info(match (values.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
let out = ""
for (const v of a.values()) {
  out = out + v.toString() + ","
}
Console.info(out)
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
Console.info(match (r1) {
  IteratorResult.Yield(v) => v[0] + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let same = it.iterator()
let r2 = same.next()
Console.info(match (r2) {
  IteratorResult.Yield(v) => v[0] + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(match (same.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
let out = ""
for (const k of m.keys()) {
  out = out + k
}
Console.info(out)
out = ""
for (const v of m.values()) {
  out = out + v.toString()
}
Console.info(out)
out = ""
for (const e of m) {
  out = out + e[0] + "=" + e[1].toString() + ";"
}
Console.info(out)
let empty = new Map()
Console.info(match (empty.keys().next()) {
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
Console.info(m.getOrInsert("a", 1), m.size)
Console.info(m.getOrInsert("a", 9), m.size)
Console.info(m.getOrInsert("b", undefined) == undefined, m.size, m.has("b"))

let calls = 0
let computed = new Map()
Console.info(computed.getOrInsertComputed("k", (key: String) => {
  calls = calls + 1
  return key + "!"
}))
Console.info(calls, computed.get("k"))
Console.info(computed.getOrInsertComputed("k", (key: String) => {
  calls = calls + 1
  return "other"
}))
Console.info(calls, computed.get("k"))
let neg = new Map()
let seen: Float = neg.getOrInsertComputed(-0.0, (key: Float) => 42.5)
let zero: Float = neg.get(0.0)
Console.info(seen, zero, neg.size)

let grouped = Map.groupBy([1, 2, 3, 4, 5], (value: Int) => value % 2)
Console.info(grouped.size)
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
Console.info(oddsOut, evensOut)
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
Console.info(words.size, aOut, bOut)
let groupedMap = Map.groupBy(new Map().set("x", 1), (entry: Array<unknown>) => "k")
Console.info(groupedMap.size)
"#,
        "1 1\n1 1\ntrue 2 true\nk!\n1 k!\nk!\n1 k!\n42.5 42.5 1\n2\n1,3,5, 2,4,\n3 aa b\n1\n",
    );
}

#[test]
fn map_and_set_constructors_consume_iterables() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let fromPairs = new Map([["a", 1], ["b", 2], ["a", 3]])
Console.info(fromPairs.size, fromPairs.get("a"), fromPairs.get("b"))
let copy = new Map(fromPairs)
copy.set("c", 4)
Console.info(fromPairs.size, copy.size, copy.get("b"))

let fromArray = new Set([1, 2, 2, 3])
Console.info(fromArray.size, fromArray.has(2), fromArray.has(9))
let fromString = new Set("a💡a")
Console.info(fromString.size)
let out = ""
for (const ch of fromString) {
  out = out + ch + ","
}
Console.info(out)
let fromSet = new Set(fromArray)
fromSet.add(4)
Console.info(fromArray.size, fromSet.size)
let fromMap = new Set(fromPairs)
Console.info(fromMap.size)
let emptyMap = new Map()
let emptySet = new Set()
Console.info(emptyMap.size, emptySet.size)
let nullSet = new Set(null)
let undefMap = new Map(undefined)
Console.info(nullSet.size, undefMap.size)
"#,
        "2 3 2\n2 3 2\n3 true false\n2\na,💡,\n3 4\n2\n0 0\n0 0\n",
    );
}

#[test]
fn string_normalize_supports_canonical_and_compatibility_forms() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
Console.info("e\u0301".normalize("NFC") == "\u00E9")
Console.info("\u00E9".normalize("NFD") == "e\u0301")
Console.info("e\u0301".normalize() == "\u00E9")
Console.info("\uFB01".normalize("NFKC") == "fi")
Console.info("\uFB01".normalize("NFKD") == "fi")
Console.info("\uFB01".normalize("NFC") == "\uFB01")
Console.info("\uAC00".normalize("NFD") == "\u1100\u1161")
Console.info("\u1100\u1161".normalize("NFC") == "\uAC00")
Console.info("a\u0315\u0300".normalize("NFD") == "a\u0300\u0315")
Console.info("\u212B".normalize("NFC") == "\u00C5")
Console.info("abc".normalize("NFKD"))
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
  let plain = await Array.from([1, 2, 3])
  Console.info(plain.length.toString(), plain[0].toString(), plain[2].toString())

  let promised = Array.from([Promise.resolve(1), 2, Promise.resolve(3)])
  Console.info(promised.length.toString(), promised[1].toString())
  let total = 0
  for (const v of promised) {
    total += await v
  }
  Console.info(total.toString())

  let mapped = await Array.from([2, 3], (value: number, index: number) => {
    return Promise.resolve(value * 10 + index)
  })
  Console.info(mapped[0].toString(), mapped[1].toString())

  let chars: Array<String> = await Array.from("a💡")
  Console.info(chars.length.toString(), chars.join(""))

  let fromSet = await Array.from(new Set([4, 5]))
  Console.info(fromSet.length.toString(), fromSet[0].toString(), fromSet[1].toString())

  let fromMap = await Array.from(new Map().set("k", 9))
  Console.info(fromMap.length.toString(), fromMap[0][0] + fromMap[0][1].toString())

  let custom: Array<String> = await Array.from(new Values())
  Console.info(custom.length.toString(), custom.join(""))

  let empty = await Array.from([])
  Console.info(empty.length.toString())
}

await main()
"#,
        "3 1 3\n3 2\n6\n20 31\n2 a💡\n2 4 5\n1 k9\n2 xy\n0\n",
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
  let mapperReason = ""
  let calls = 0
  try {
    await Array.from([1, 2, 3], (value: number) => {
      calls += 1
      if (value == 2) {
        return Promise.reject(new Error("mapper"))
      }
      return value
    })
  } catch (e: Error) {
    mapperReason = e.message
  }
  Console.info(mapperReason, calls.toString())

  let stepReason = ""
  try {
    await Array.from(new FailingIterable())
  } catch (e: Error) {
    stepReason = e.message
  }
  Console.info(stepReason)
}

await main()
"#,
        "mapper 2\nstep\n",
    );
}

#[test]
fn array_1_15_6_search_flat_sort_clone_and_chain_contract() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

function itemRank(item: Item): number {
  return item.rank
}

class Item {
  constructor(public rank: number) {}

  compareTo(other: Item): Ordering {
    if (this.rank < other.rank) {
      return Ordering.Less
    }
    if (this.rank > other.rank) {
      return Ordering.Greater
    }
    return Ordering.Equal
  }
}

let nan = Float.getNaN()
let search = [1, 2, 3, 2]
Console.info(search.firstIndexOf(2), search.firstIndexOf(2, 2), search.firstIndexOf(9))
Console.info([nan].includes(nan), [nan, 1].firstIndexOf(nan))
Console.info([1, 2, 3, 4].findFirst((x: number) => x > 2), [1, 2, 3, 4].findFirstIndex((x: number) => x > 2))
Console.info([1, 2, 3, 4].findLast((x: number) => x < 3), [1, 2, 3, 4].findLastIndex((x: number) => x < 3))
let deep = [1, [2, [3, [4]]]]
Console.info(deep.flat().join(","))
let shallow = deep.flat(0)
shallow.push(9)
Console.info(deep.flat(1).length.toString(), deep.flat(2).length.toString(), deep.length.toString(), shallow.length.toString())
let nums = [10, 2, 1]
Console.info(nums.sort().join(","), nums.toSorted().join(","))
Console.info(["b", "A", "a"].sort().join(","))
let items = [new Item(3), new Item(1), new Item(2)]
items.sort()
Console.info(itemRank(items[0]), itemRank(items[1]), itemRank(items[2]))
let desc = [1, 3, 2].toSorted((left: number, right: number) => right.compareTo(left))
Console.info(desc.join(","))
let asc = [3, 1, 2]
let ascSorted = asc.sort((left: number, right: number) => left.compareTo(right))
Console.info(asc.join(","), ascSorted.join(","))
let fillArr = [1, 2, 3, 4]
let fillRet = fillArr.fill(9, 1, 3)
fillRet[0] = 7
Console.info(fillArr.join(","), fillArr.length.toString())
let copyArr = [1, 2, 3, 4]
let copyRet = copyArr.copyWithin(1, 2)
copyRet[0] = 7
Console.info(copyArr.join(","), copyArr.length.toString())
let reverseArr = [1, 2, 3]
let reverseRet = reverseArr.reverse()
reverseRet[0] = 7
Console.info(reverseArr.join(","), reverseArr.length.toString())
let sortArr = [3, 1, 2]
let sortRet = sortArr.sort()
sortRet[0] = 7
Console.info(sortArr.join(","), sortArr.length.toString())
let original = [1, 2, 3]
let cloned = original.clone()
cloned.push(4)
Console.info(original.length.toString(), cloned.length.toString())
"#,
        "1 3 -1\ntrue -1\n3 2\n2 1\n1,2,3,4\n3 4 2 3\n1,2,10 1,2,10\nA,a,b\n1 2 3\n3,2,1\n1,2,3 1,2,3\n7,9,9,4 4\n7,3,4,4 4\n7,2,1 3\n7,2,3 3\n3 4\n",
    );
}

#[test]
fn array_1_15_6_traps_on_negative_flat_unordered_sort_and_empty_reduce() {
    assert_native_trap(
        r#"import { Console } from "std/process"

let a = [1, [2]]
Console.info(a.flat(-1).length.toString())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"

let a = [2, 1]
Console.info(a.sort((left: number, right: number) => Ordering.Unordered).join(","))
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let a: Array<number> = []
Console.info(a.reduce((acc: number, x: number) => acc + x).toString())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

let a: Array<number> = []
Console.info(a.reduceRight((acc: number, x: number) => acc + x).toString())
"#,
    );
}

#[test]
fn array_from_keeps_sync_promises_and_supports_async_mapper() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

async function main(): Promise<void> {
  let promised = Array.from([Promise.resolve(1), 2, Promise.resolve(3)])
  Console.info(promised.length.toString(), promised[1].toString())
  let total = 0
  for (const value of promised) {
    total += await value
  }
  Console.info(total.toString())

  let mapped = await Array.from([1, 2], async (value: number, index: number): Promise<number> => {
    return value * 10 + index
  })
  Console.info(mapped.join(","))

  let syncMapped = Array.from([1, 2], (value: number, index: number) => value + index)
  Console.info(syncMapped.join(","))
}

await main()
"#,
        "3 2\n6\n10,21\n1,3\n",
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
Console.info(match (keys.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let values = s.values()
Console.info(match (values.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let entries = s.entries()
Console.info(match (entries.next()) {
  IteratorResult.Yield(v) => v[0].toString() + ":" + v[1].toString(),
  IteratorResult.Done(v) => "done",
})
let it = s.iterator()
let same = it.iterator()
Console.info(match (same.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
let empty = new Set().values()
Console.info(match (empty.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})
keys.dispose()
Console.info(match (keys.next()) {
  IteratorResult.Yield(v) => "y",
  IteratorResult.Done(v) => "done",
})

let out = ""
let result = new Set([1, 2, 3]).difference(new Set([2]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2, 3]).intersection(new Set([3, 1]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2, 3]).intersection([2, 3, 4])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2, 3]).difference([2])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2]).union([2, 3])
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2]).symmetricDifference(new Set([2, 3]))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
Console.info(new Set([1, 2]).isDisjointFrom(new Set([3, 4])))
Console.info(new Set([1, 2]).isDisjointFrom(new Set([2, 3])))
Console.info(new Set().isDisjointFrom(new Set([1])))
Console.info(new Set([1, 2]).isSubsetOf(new Set([1, 2, 3])))
Console.info(new Set([1, 2, 3]).isSubsetOf(new Set([1, 2])))
Console.info(new Set().isSubsetOf(new Set([1])))
Console.info(new Set([1, 2, 3]).isSupersetOf(new Set([1, 2])))
Console.info(new Set([1, 2]).isSupersetOf(new Set([1, 2, 3])))
Console.info(new Set([1, 2]).isSupersetOf(new Set()))
out = ""
result = new Set([1, 2, 3]).intersection(new Map().set(2, "x"))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2]).difference(new Map().set(2, "x"))
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)

let bag = new IntBag([2, 5])
out = ""
result = new Set([1, 2, 3]).difference(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2, 3]).intersection(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2]).intersection(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
Console.info(new Set([1, 2]).isSubsetOf(bag))
Console.info(new Set([2]).isSubsetOf(bag))
Console.info(new Set([2, 5, 7]).isSupersetOf(bag))
Console.info(new Set([2]).isSupersetOf(bag))
Console.info(new Set([1, 2]).isDisjointFrom(bag))
Console.info(new Set([3, 4]).isDisjointFrom(bag))
out = ""
result = new Set([1, 2]).union(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)
out = ""
result = new Set([1, 2]).symmetricDifference(bag)
for (const v of result) {
  out = out + v.toString() + ","
}
Console.info(out)

let words = new WordBag(["b", "c"])
let wordDiff = new Set(["a", "b"]).difference(new WordBag(["b"]))
Console.info(wordDiff.size, wordDiff.has("a"), wordDiff.has("b"))
let wordInter = new Set(["a", "b"]).intersection(words)
Console.info(wordInter.size, wordInter.has("b"), wordInter.has("a"))
let wordUnion = new Set(["a", "b"]).union(words)
Console.info(wordUnion.size, wordUnion.has("a"), wordUnion.has("b"), wordUnion.has("c"))
Console.info(new Set(["a"]).isSupersetOf(new WordBag(["a"])))
Console.info(new Set(["x"]).isDisjointFrom(new WordBag(["y"])))
"#,
        "3\n3\n3:3\n3\ndone\ndone\n1,3,\n3,1,\n2,3,\n1,3,\n1,2,3,\n1,3,\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\n2,\n1,\n1,3,\n2,\n2,\nfalse\ntrue\ntrue\nfalse\nfalse\ntrue\n1,2,5,\n1,5,\n1 true false\n1 true false\n3 true true true\ntrue\ntrue\n",
    );
}

#[test]
fn generator_dispose_terminates_created_and_suspended_generators() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { IteratorResult } from "std/collections"

function* numbers() {
  Console.info("body")
  yield 1
  yield 2
  return 3
}

let created = numbers()
created.dispose()
Console.info(match (created.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})

let g = numbers()
Console.info(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
g.dispose()
g.dispose()
Console.info(match (g.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})

let completed = numbers()
Console.info(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
Console.info(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "y" + v.toString(),
})
completed.dispose()
Console.info(match (completed.next()) {
  IteratorResult.Yield(v) => "y" + v.toString(),
  IteratorResult.Done(v) => "done",
})
"#,
        "done\nbody\ny1\ndone\nbody\ny1\ny2\ny3\ndone\n",
    );
}

#[test]
fn runs_iterator_from_concat_and_helpers() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Iterable, Iterator, IteratorResult } from "std/collections"

let lazyCalls = 0
let lazy = Iterator.from([1, 2, 3, 4]).map((value: Int, index: Int) => {
  lazyCalls += 1
  return value * 10 + index
})
let beforeConsumption = lazyCalls
let mapped = lazy.toArray()
let afterConsumption = lazyCalls
let mappedOut = ""
for (let v of mapped) {
  mappedOut = mappedOut + v.toString() + ","
}
Console.info(beforeConsumption.toString() + ":" + afterConsumption.toString() + ":" + mappedOut)

let chained = Iterator.from([1, 2, 3, 4, 5])
  .filter((value: Int, index: Int) => index % 2 == 0)
  .flatMap((value: Int, index: Int) => [value, -value])
  .drop(1)
  .take(3)
  .toArray()
let chainedOut = ""
for (let v of chained) {
  chainedOut = chainedOut + v.toString() + ","
}
Console.info(chainedOut)

let flatFrom = Iterator.from([1, 2]).flatMap((x: Int) => Iterator.from([x, x * 10])).toArray()
let flatFromOut = ""
for (let v of flatFrom) {
  flatFromOut = flatFromOut + v.toString() + ","
}
Console.info(flatFromOut)

class Boxes implements Iterable<Int> {
  start: Int
  constructor(start: Int) {
    this.start = start
  }
  *values() {
    yield this.start
    yield this.start + 1
  }
  iterator() {
    return this.values()
  }
}
let flatBoxes = Iterator.from([1, 2]).flatMap((x: Int) => new Boxes(x)).toArray()
let flatBoxesOut = ""
for (let v of flatBoxes) {
  flatBoxesOut = flatBoxesOut + v.toString() + ","
}
Console.info(flatBoxesOut)

function drain(source: Iterable<Int>): string {
  let out = ""
  for (let v of Iterator.from(source)) {
    out = out + v.toString() + ","
  }
  return out
}
Console.info(drain(new Boxes(5)))
Console.info(drain([7, 8]))

function* numbers() {
  yield 5
  yield 6
}
let concatenated = Iterator.concat([1, 2], numbers()).toArray()
let concatOut = ""
for (let v of concatenated) {
  concatOut = concatOut + v.toString() + ","
}
Console.info(concatOut)

let forEachSum = 0
Iterator.from([2, 4, 6]).forEach((value: Int, index: Int) => {
  forEachSum += value + index
})
let reduced = Iterator.from([2, 4, 6]).reduce((acc: Int, value: Int, index: Int) => acc + value + index)
let seeded = Iterator.from([2, 4, 6]).reduce((acc: String, value: Int, index: Int) => acc + value.toString() + index.toString(), "s")
let allPositive = Iterator.from([2, 4, 6]).every((value: Int, index: Int) => value > index)
let anySix = Iterator.from([2, 4, 6]).some((value: Int, index: Int) => value == 6)
let found = Iterator.from([2, 4, 6]).find((value: Int, index: Int) => index == 1)
let missing = Iterator.from([2, 4, 6]).find((value: Int) => value == 5)
Console.info(
  forEachSum.toString() + ":" + reduced.toString() + ":" + seeded + ":" +
  allPositive.toString() + ":" + anySix.toString() + ":" +
  (found ?? -1).toString() + ":" + (missing ?? -1).toString()
)

let cursor = Iterator.from([1, 2, 3])
let firstStep = match (cursor.next()) {
  IteratorResult.Yield(value) => value.toString(),
  IteratorResult.Done(value) => "done",
}
cursor.dispose()
let afterDispose = match (cursor.next()) {
  IteratorResult.Yield(value) => "yielded",
  IteratorResult.Done(value) => "done",
}
Console.info(firstStep + ":" + afterDispose)
"#,
        "0:4:10,21,32,43,\n-1,3,-3,\n1,10,2,20,\n1,2,2,3,\n5,6,\n7,8,\n1,2,5,6,\n15:15:s204162:true:true:4:-1\n1:done\n",
    );
}

#[test]
fn runs_custom_iterator_object_defaults_and_disposal() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Iterator, IteratorResult } from "std/collections"

class Counter implements Iterator.Object<Int> {
  current: Int = 0
  disposed: Int = 0
  next(): IteratorResult<Int, void> {
    this.current += 1
    if (this.current > 4) return IteratorResult.Done(undefined)
    return IteratorResult.Yield(this.current)
  }
  iterator(): Counter { return this }
  dispose(): void { this.disposed += 1 }
}

let counter = new Counter()
let custom = counter
  .map((value: Int, index: Int) => value * 10 + index)
  .filter((value: Int) => value > 10)
  .toArray()
let customOut = ""
for (let v of custom) {
  customOut = customOut + v.toString() + ","
}
Console.info(customOut + ":" + counter.disposed.toString())

let takeSource = new Counter()
let firstTwo = takeSource.take(2).toArray()
let takeOut = ""
for (let v of firstTwo) {
  takeOut = takeOut + v.toString() + ","
}
Console.info(takeOut + ":" + takeSource.disposed.toString())

let findSource = new Counter()
let foundValue = findSource.find((value: Int) => value == 2)
Console.info((foundValue ?? -1).toString() + ":" + findSource.disposed.toString())

let direct = new Counter()
let viaFrom = Iterator.from(direct)
let directResult = viaFrom.map((value: Int) => value + 1).take(2).toArray()
let directOut = ""
for (let v of directResult) {
  directOut = directOut + v.toString() + ","
}
Console.info(directOut + ":" + direct.disposed.toString())

class PlainCursor implements Iterator<Int, void> {
  static disposed: Int = 0
  current: Int = 0
  next(): IteratorResult<Int, void> {
    this.current += 1
    if (this.current > 3) return IteratorResult.Done(undefined)
    return IteratorResult.Yield(this.current)
  }
  iterator(): PlainCursor { return this }
  dispose(): void { PlainCursor.disposed += 1 }
}

function runScope(): void {
  using cursor = Iterator.from(new PlainCursor())
  let result = cursor.take(1).toArray()
  let out = ""
  for (let v of result) {
    out = out + v.toString() + ","
  }
  Console.info(out)
}
runScope()
Console.info(PlainCursor.disposed.toString())

let plain = new PlainCursor()
let wrapped = Iterator.from(plain)
let wrappedResult = wrapped.drop(1).toArray()
let wrappedOut = ""
for (let v of wrappedResult) {
  wrappedOut = wrappedOut + v.toString() + ","
}
Console.info(wrappedOut + ":" + PlainCursor.disposed.toString())
"#,
        "21,32,43,:0\n1,2,:1\n2:1\n2,3,:1\n1,\n1\n2,3,:1\n",
    );
}

#[test]
fn traps_on_iterator_negative_limits_and_empty_reduce() {
    assert_native_trap(
        r#"import { Iterator } from "std/collections"
let result = Iterator.from([1, 2, 3]).take(-1).toArray()
"#,
    );
    assert_native_trap(
        r#"import { Iterator } from "std/collections"
let result = Iterator.from([1, 2, 3]).drop(-1).toArray()
"#,
    );
    assert_native_trap(
        r#"import { Iterator } from "std/collections"
let result = Iterator.from([]).reduce((acc: Int, value: Int) => acc + value)
"#,
    );
}

#[test]
fn runs_iterator_helpers_on_collections_and_concat_disposal() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Iterator, IteratorResult } from "std/collections"

class Tracked implements Iterator.Object<Int> {
  static disposed: Int = 0
  current: Int = 0
  next(): IteratorResult<Int, void> {
    this.current += 1
    if (this.current > 3) return IteratorResult.Done(undefined)
    return IteratorResult.Yield(this.current)
  }
  iterator(): Tracked { return this }
  dispose(): void { Tracked.disposed += 1 }
}

function joinInts(values: Array<Int>): string {
  let out = ""
  for (let v of values) {
    out = out + v.toString() + ","
  }
  return out
}

let arr = [1, 2, 3]
Console.info(joinInts(arr.keys().toArray()))
Console.info(joinInts(arr.values().filter((v: Int, i: Int) => i % 2 == 1).toArray()))
Console.info(joinInts(arr.iterator().take(2).toArray()))
Console.info(arr.values().every((v: Int) => v > 0), arr.values().some((v: Int) => v == 3))
Console.info(arr.values().find((v: Int) => v == 2), arr.values().reduce((acc: Int, v: Int) => acc + v))

let m = new Map()
m.set("a", 1)
m.set("b", 2)
m.set("c", 3)
let keysOut = ""
for (let k of m.keys().map((k: String, i: Int) => k + i.toString()).toArray()) {
  keysOut = keysOut + k + ","
}
Console.info(keysOut)
Console.info(joinInts(m.values().filter((v: Int) => v > 1).toArray()))
Console.info(m.entries().take(2).toArray().length.toString())

let s = new Set()
s.add(1)
s.add(2)
s.add(3)
Console.info(joinInts(s.values().drop(1).toArray()))
Console.info(joinInts(s.keys().take(2).toArray()))

let strOut = ""
for (let ch of "abc".iterator().map((ch: String) => ch + ch).toArray()) {
  strOut = strOut + ch + ","
}
Console.info(strOut)

let firstConcat = Iterator.concat([10, 20], new Tracked()).take(1).toArray()
Console.info(joinInts(firstConcat) + ":" + Tracked.disposed.toString())
let secondConcat = Iterator.concat([10], new Tracked()).take(2).toArray()
Console.info(joinInts(secondConcat) + ":" + Tracked.disposed.toString())
let thirdConcat = Iterator.concat([10, 20], new Tracked()).drop(2).toArray()
Console.info(joinInts(thirdConcat) + ":" + Tracked.disposed.toString())

let direct = Iterator.concat([7, 8])
let viaIterator = direct.iterator()
let firstStep = match (viaIterator.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
}
direct.dispose()
let afterDispose = match (direct.next()) {
  IteratorResult.Yield(v) => "yielded",
  IteratorResult.Done(v) => "done",
}
Console.info(firstStep + ":" + afterDispose)
"#,
        "0,1,2,\n2,\n1,2,\ntrue true\n2 6\na0,b1,c2,\n2,3,\n2\n2,3,\n1,2,\naa,bb,cc,\n10,:0\n10,1,:1\n1,2,3,:1\n7:done\n",
    );
}

#[test]
fn map_1_15_6_covers_clone_get_or_insert_group_by_for_each_and_iterators() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { ReadonlyMap } from "std/collections"

function readOnlyMapSummary(view: ReadonlyMap<String, Int>): string {
  let out = ""
  for (const k of view.keys()) {
    out = out + k + "=" + view.get(k).toString() + ","
  }
  let seen = ""
  view.forEach((value: Int, key: String, source: unknown) => {
    seen = seen + key + ":" + value.toString() + ":" + (source === view).toString() + ";"
  })
  return out + view.size.toString() + ":" + view.has("a").toString() + ":" + seen
}

let m = new Map()
let chainedSet = m.set("a", 1)
chainedSet.set("b", 2)
Console.info(chainedSet === m, m.size, m.get("a"), m.get("b"))
Console.info(readOnlyMapSummary(m))

let copy = m.clone()
copy.set("c", 3)
copy.delete("a")
Console.info(m.size, m.has("a"), m.has("c"), copy.size, copy.has("a"), copy.has("c"), copy.get("b"))

let g = new Map()
g.set("u", undefined)
Console.info(g.getOrInsert("x", 5), g.size)
Console.info(g.getOrInsert("x", 9), g.size)
Console.info(g.getOrInsert("u", 7) == undefined, g.size)

let computedCalls = 0
let computed = new Map()
Console.info(computed.getOrInsertComputed("k", (key: String) => {
  computedCalls = computedCalls + 1
  return key + "!"
}))
Console.info(computed.getOrInsertComputed("k", (key: String) => {
  computedCalls = computedCalls + 1
  return "nope"
}))
Console.info(computedCalls, computed.get("k"))

let grouped = Map.groupBy([10, 20, 30, 40], (value: Int, index: Int) => (value + index) % 3)
let g0 = grouped.get(0)
let g1 = grouped.get(1)
let g2 = grouped.get(2)
let g0Out = ""
for (const v of g0) {
  g0Out = g0Out + v.toString() + ","
}
let g1Out = ""
for (const v of g1) {
  g1Out = g1Out + v.toString() + ","
}
let g2Out = ""
for (const v of g2) {
  g2Out = g2Out + v.toString() + ","
}
Console.info(grouped.size, g0Out, g1Out, g2Out)

let forEachLog = ""
m.forEach((value: Int, key: String, source: unknown) => {
  let sameSource = source === m
  forEachLog = forEachLog + key + "=" + value.toString() + ":" + sameSource.toString() + ";"
})
Console.info(forEachLog)

let keyOut = ""
for (const k of m.keys().map((k: String, i: Int) => k + i.toString()).toArray()) {
  keyOut = keyOut + k + ","
}
Console.info(keyOut)
let valueOut = ""
for (const v of m.values().map((v: Int) => v * 10).toArray()) {
  valueOut = valueOut + v.toString() + ","
}
Console.info(valueOut)
let entryArr = m.entries().take(2).toArray()
let entryOut = ""
for (const e of entryArr) {
  entryOut = entryOut + e[0] + "=" + e[1].toString() + ";"
}
Console.info(entryOut)
let iterArr = m.iterator().take(2).toArray()
let iterOut = ""
for (const e of iterArr) {
  iterOut = iterOut + e[0] + ":" + e[1].toString() + ","
}
Console.info(iterOut)

let empty = new Map()
let fromPairs = new Map([["z", 9]])
Console.info(empty.size, fromPairs.size, fromPairs.get("z"))
"#,
        "true 2 1 2\na=1,b=2,2:true:a:1:true;b:2:true;\n2 true false 2 false true 2\n5 2\n5 2\ntrue 2\nk!\nk!\n1 k!\n3 20, 10,40, 30,\na=1:true;b=2:true;\na0,b1,\n10,20,\na=1;b=2;\na:1,b:2,\n0 1 9\n",
    );
}

#[test]
fn set_1_15_6_covers_clone_add_algebra_for_each_iterators_and_negative_size_trap() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { ReadonlySet, ReadonlySetLike } from "std/collections"

function readOnlySetSummary(view: ReadonlySet<Int>): string {
  let out = ""
  view.forEach((value: Int, key: Int, source: unknown) => {
    out = out + value.toString() + "/" + key.toString() + "/" + (source === view).toString() + ","
  })
  let unionSize = view.union(new Set([9])).size.toString()
  let valuesOut = view.values().map((v: Int) => v * 3).toArray().join(",")
  return out + view.size.toString() + ":" + view.has(1).toString() + ":" + unionSize + ":" + valuesOut
}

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

let s = new Set([1, 2, 3])
let chainedAdd = s.add(4)
chainedAdd.add(5)
Console.info(chainedAdd === s, s.size, s.has(4), s.has(5))
Console.info(readOnlySetSummary(s))

let copy = s.clone()
copy.add(9)
copy.delete(1)
Console.info(s.size, s.has(1), s.has(9), copy.size, copy.has(1), copy.has(9), copy.has(2))

let forEachLog = ""
s.forEach((value: Int, key: Int, source: unknown) => {
  let sameSource = source === s
  forEachLog = forEachLog + value.toString() + ":" + key.toString() + ":" + sameSource.toString() + ","
})
Console.info(forEachLog)

let keyOut = ""
for (const v of s.keys().map((v: Int, i: Int) => v + i).toArray()) {
  keyOut = keyOut + v.toString() + ","
}
Console.info(keyOut)
let valueOut = ""
for (const v of s.values().map((v: Int) => v * 2).take(3).toArray()) {
  valueOut = valueOut + v.toString() + ","
}
Console.info(valueOut)
let entryArr = s.entries().take(2).toArray()
let entryOut = ""
for (const e of entryArr) {
  entryOut = entryOut + e[0].toString() + "=" + e[1].toString() + ";"
}
Console.info(entryOut)
let iterOut = ""
for (const v of s.iterator().map((v: Int) => v + 10).take(2).toArray()) {
  iterOut = iterOut + v.toString() + ","
}
Console.info(iterOut)

let a = new Set([1, 2, 3])
let otherSet = new Set([2, 3, 4])
let otherMap = new Map().set(2, "two").set(3, "three")
let bag = new IntBag([2, 5])

Console.info(a.union(otherSet).values().toArray().join(","))
Console.info(a.intersection(otherSet).values().toArray().join(","))
Console.info(a.difference(otherSet).values().toArray().join(","))
Console.info(a.symmetricDifference(otherSet).values().toArray().join(","))
Console.info(a.isSubsetOf(otherSet), a.isSupersetOf(otherSet), a.isDisjointFrom(otherSet))

Console.info(a.union(otherMap).values().toArray().join(","))
Console.info(a.intersection(otherMap).values().toArray().join(","))
Console.info(a.difference(otherMap).values().toArray().join(","))
Console.info(a.symmetricDifference(otherMap).values().toArray().join(","))
Console.info(a.isSubsetOf(otherMap), a.isSupersetOf(otherMap), a.isDisjointFrom(otherMap))

Console.info(a.union(bag).values().toArray().join(","))
Console.info(a.intersection(bag).values().toArray().join(","))
Console.info(a.difference(bag).values().toArray().join(","))
Console.info(a.symmetricDifference(bag).values().toArray().join(","))
Console.info(a.isSubsetOf(bag), a.isSupersetOf(bag), a.isDisjointFrom(bag))
"#,
        "true 5 true true\n1/1/true,2/2/true,3/3/true,4/4/true,5/5/true,5:true:6:3,6,9,12,15\n5 true false 5 false true true\n1:1:true,2:2:true,3:3:true,4:4:true,5:5:true,\n1,3,5,7,9,\n2,4,6,\n1=1;2=2;\n11,12,\n1,2,3,4\n2,3\n1\n1,4\nfalse false false\n1,2,3\n2,3\n1\n1\nfalse true false\n1,2,3,5\n2\n1,3\n1,3,5\nfalse false false\n",
    );

    let trap = r#"import { Console } from "std/process"
import { ReadonlySetLike } from "std/collections"

class BadBag implements ReadonlySetLike<number> {
  private items: Array<number>

  constructor() {
    this.items = []
  }

  get size(): number {
    return -1
  }

  has(value: number): boolean {
    return false
  }

  keys(): IteratorObject<number> {
    return this.items.values()
  }
}

let result = new Set([1, 2]).OPERATION(new BadBag())
PRINT
"#;
    assert_native_trap(
        &trap
            .replace("OPERATION", "union")
            .replace("PRINT", "Console.info(result.size.toString())"),
    );
    assert_native_trap(
        &trap
            .replace("OPERATION", "difference")
            .replace("PRINT", "Console.info(result.size.toString())"),
    );
    assert_native_trap(
        &trap
            .replace("OPERATION", "isSubsetOf")
            .replace("PRINT", "Console.info(result.toString())"),
    );
}

#[test]
fn runs_stdlib_process_console_and_process() {
    let source = r#"import { Console, Process } from "std/process"

Console.info("info-line")
Console.warn("warn-line")
Console.error("error-line")
let proc = Process.getCurrentProcess()
let args = proc.getArguments()
Console.info(args.length, args[1], args[2])
Console.info(proc.getEnvironmentVariable("TSP_NATIVE_TEST_PRESENT"))
Console.info(proc.getEnvironmentVariable("TSP_NATIVE_TEST_PRESENT") == undefined)
Console.info(proc.getEnvironmentVariable("TSP_NATIVE_TEST_MISSING") == undefined)
Console.info(proc.getCurrentWorkingDirectory())
"#;
    let Some(output) = run_native_source_with(
        source,
        &["alpha", "beta"],
        &[("TSP_NATIVE_TEST_PRESENT", "present-value")],
    ) else {
        return;
    };
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = normalize_stdout(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 6, "unexpected stdout: {stdout}");
    assert_eq!(lines[0], "info-line");
    assert_eq!(lines[1], "3 alpha beta");
    assert_eq!(lines[2], "present-value");
    assert_eq!(lines[3], "false");
    assert_eq!(lines[4], "true");
    let expected_cwd = std::env::current_dir().expect("current directory");
    let canonical_cwd = expected_cwd
        .canonicalize()
        .unwrap_or_else(|_| expected_cwd.clone());
    let actual_cwd = lines[5];
    assert!(
        actual_cwd == expected_cwd.to_string_lossy()
            || actual_cwd == canonical_cwd.to_string_lossy(),
        "unexpected cwd: {actual_cwd:?} (expected {expected_cwd:?})"
    );
    assert_eq!(normalize_stdout(&output.stderr), "warn-line\nerror-line\n");
}

#[test]
fn runs_stdlib_process_exit() {
    let source = r#"import { Console, Process } from "std/process"

Console.info("before-exit")
Console.warn("warn-before-exit")
Console.error("error-before-exit")
Process.getCurrentProcess().exit(7)
Console.info("after-exit")
"#;
    let Some(output) = run_native_source_with(source, &[], &[]) else {
        return;
    };
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(normalize_stdout(&output.stdout), "before-exit\n");
    assert_eq!(
        normalize_stdout(&output.stderr),
        "warn-before-exit\nerror-before-exit\n"
    );

    let default_source = r#"import { Console, Process } from "std/process"

Console.info("default-exit")
Process.getCurrentProcess().exit()
Console.info("unreachable")
"#;
    let Some(output) = run_native_source_with(default_source, &[], &[]) else {
        return;
    };
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(normalize_stdout(&output.stdout), "default-exit\n");
}

#[test]
fn runs_stdlib_math_constants_and_general_operations() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { getEulerNumber, getPi, getNaturalLogarithmOf2, getNaturalLogarithmOf10, getLogarithm2OfE, getLogarithm10OfE, getSquareRootOf2, getSquareRootOfHalf, absolute, sign, minimum, maximum, clamp } from "std/math"
import * as math from "std/math"

Console.info(getEulerNumber() > 2.718 && getEulerNumber() < 2.719, getPi() > 3.141 && getPi() < 3.142, getNaturalLogarithmOf2() > 0.693 && getNaturalLogarithmOf2() < 0.694, getNaturalLogarithmOf10() > 2.302 && getNaturalLogarithmOf10() < 2.303)
Console.info(getLogarithm2OfE() > 1.442 && getLogarithm2OfE() < 1.443, getLogarithm10OfE() > 0.434 && getLogarithm10OfE() < 0.435, getSquareRootOf2() > 1.414 && getSquareRootOf2() < 1.415, getSquareRootOfHalf() > 0.707 && getSquareRootOfHalf() < 0.708)
Console.info(math.getPi() > 3.141 && math.getPi() < 3.142, math.absolute(-4) == 4, math.absolute(-1.5) == 1.5)
Console.info(absolute(-7), absolute(7), absolute(-3.5) == 3.5, absolute(-0.0) == 0.0)
Console.info(sign(-5), sign(0), sign(9), sign(-2.5) == -1.0, sign(2.5) == 1.0)
Console.info(Object.is(sign(-0.0), -0.0), Object.is(sign(0.0), 0.0), sign(Float.getNaN()).isNaN())
Console.info(minimum(3, 7, 2), maximum(3, 7, 2), minimum(5), maximum(5))
Console.info(minimum(1.5, -2.5, 0.0) == -2.5, maximum(1.5, -2.5, 0.0) == 1.5)
Console.info(minimum() == Float.getPositiveInfinity(), maximum() == Float.getNegativeInfinity())
Console.info(minimum(1.0, Float.getNaN()).isNaN(), maximum(Float.getNaN(), 1.0).isNaN())
Console.info(Object.is(minimum(0.0, -0.0), -0.0), Object.is(maximum(-0.0, 0.0), 0.0))
Console.info(clamp(5, 1, 3), clamp(-1, 0, 10), clamp(5, 0, 10))
Console.info(clamp(2.5, 0.0, 1.0) == 1.0, clamp(-0.5, 0.0, 1.0) == 0.0, clamp(0.5, 0.0, 1.0) == 0.5)
"#,
        "true true true true\ntrue true true true\ntrue true true\n7 7 true true\n-1 0 1 true true\ntrue true true\n2 7 5 5\ntrue true\ntrue true\ntrue true\ntrue true\n3 0 5\ntrue true true\n",
    );
}

#[test]
fn runs_stdlib_math_rounding_roots_and_logs() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { ceiling, floor, round, truncate, power, squareRoot, cubeRoot, hypotenuse, sumPrecise, exponential, exponentialMinusOne, naturalLogarithm, naturalLogarithmOnePlus, logarithm2, logarithm10, getEulerNumber } from "std/math"

Console.info(ceiling(1.2) == 2.0, ceiling(-1.2) == -1.0, Object.is(ceiling(-0.5), -0.0))
Console.info(floor(1.8) == 1.0, floor(-1.2) == -2.0, floor(-0.5) == -1.0)
Console.info(round(2.5) == 3.0, round(-1.5) == -1.0, round(-0.5) == 0.0)
Console.info(Object.is(round(-0.5), -0.0), Object.is(round(-0.2), -0.0), round(-0.6) == -1.0)
Console.info(truncate(-1.9) == -1.0, truncate(1.9) == 1.0, Object.is(truncate(-0.5), -0.0))
Console.info(power(2.0, 8.0) == 256.0, power(2.0, -3.0) == 0.125)
Console.info(squareRoot(81.0) == 9.0, Object.is(squareRoot(-0.0), -0.0), squareRoot(-1.0).isNaN())
Console.info(cubeRoot(27.0) == 3.0, cubeRoot(-8.0) == -2.0)
Console.info(hypotenuse(3.0, 4.0) == 5.0, hypotenuse() == 0.0, hypotenuse(3.0, 4.0, 12.0) == 13.0)
Console.info(sumPrecise([1e20, 1.0, -1e20]) == 1.0, sumPrecise([1.0, 2.0, 3.0]) == 6.0, Object.is(sumPrecise([]), -0.0), sumPrecise(new Set([1.5, 2.5])) == 4.0, sumPrecise(new Set([1.5, 2.5]).values()) == 4.0)
Console.info(exponential(0.0) == 1.0, exponentialMinusOne(0.0) == 0.0)
Console.info(naturalLogarithm(1.0) == 0.0, naturalLogarithm(getEulerNumber()) > 0.999999 && naturalLogarithm(getEulerNumber()) < 1.000001)
Console.info(naturalLogarithmOnePlus(0.0) == 0.0)
Console.info(logarithm2(8.0) == 3.0, logarithm10(1000.0) == 3.0)
"#,
        "true true true\ntrue true true\ntrue true true\ntrue true true\ntrue true true\ntrue true\ntrue true true\ntrue true\ntrue true true\ntrue true true true true\ntrue true\ntrue true\ntrue\ntrue true\n",
    );
}

#[test]
fn runs_stdlib_math_trigonometric_and_hyperbolic() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { sine, cosine, tangent, arcSine, arcCosine, arcTangent, arcTangent2, hyperbolicSine, hyperbolicCosine, hyperbolicTangent, inverseHyperbolicSine, inverseHyperbolicCosine, inverseHyperbolicTangent, getPi } from "std/math"

Console.info(sine(0.0) == 0.0, cosine(0.0) == 1.0, tangent(0.0) == 0.0)
Console.info(arcSine(0.0) == 0.0, arcCosine(1.0) == 0.0, arcTangent(0.0) == 0.0)
Console.info(arcTangent2(0.0, 1.0) == 0.0, arcTangent2(1.0, 0.0) > 1.5707 && arcTangent2(1.0, 0.0) < 1.5708)
Console.info(arcTangent2(0.0, -1.0) > 3.1415 && arcTangent2(0.0, -1.0) < 3.1416)
Console.info(hyperbolicSine(0.0) == 0.0, hyperbolicCosine(0.0) == 1.0, hyperbolicTangent(0.0) == 0.0)
Console.info(inverseHyperbolicSine(0.0) == 0.0, inverseHyperbolicCosine(1.0) == 0.0, inverseHyperbolicTangent(0.0) == 0.0)
Console.info(sine(getPi() / 2.0) > 0.999999, cosine(getPi()) > -1.000001 && cosine(getPi()) < -0.999999)
Console.info(arcSine(1.0) > 1.5707, arcCosine(-1.0) > 3.1415)
Console.info(hyperbolicTangent(20.0) > 0.999999, inverseHyperbolicTangent(0.5) > 0.549 && inverseHyperbolicTangent(0.5) < 0.550)
"#,
        "true true true\ntrue true true\ntrue true\ntrue\ntrue true true\ntrue true true\ntrue true\ntrue true\ntrue true\n",
    );
}

#[test]
fn runs_stdlib_math_random() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { random } from "std/math"

let r = random()
Console.info(r >= 0.0 && r < 1.0)
let n = random(3, 5)
Console.info(n >= 3 && n <= 5)
Console.info(random(2, 2) == 2)
Console.info(random(-5, -5) == -5)
"#,
        "true\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn traps_stdlib_math_invalid_arguments() {
    let cases = [
        (
            "import { Console } from \"std/process\"\nimport { absolute } from \"std/math\"\nConsole.info(absolute(Int.getMinValue()))\n",
            "Trap: integer absolute value overflow",
        ),
        (
            "import { Console } from \"std/process\"\nimport { clamp } from \"std/math\"\nConsole.info(clamp(5, 10, 0))\n",
            "Trap: clamp minimum > maximum",
        ),
        (
            "import { Console } from \"std/process\"\nimport { random } from \"std/math\"\nConsole.info(random(5, 1))\n",
            "Trap: random minimum > maximum",
        ),
    ];
    for (source, expected) in cases {
        let Some(output) = run_native_source_with(source, &[], &[]) else {
            return;
        };
        assert!(
            !output.status.success(),
            "expected trap `{expected}` but binary succeeded"
        );
        assert_eq!(output.status.code(), Some(1));
        let stdout = normalize_stdout(&output.stdout);
        assert!(stdout.contains(expected), "stdout was: {stdout:?}");
    }
}

// ---------------------------------------------------------------------------
// std/time (v1.15.9)
// ---------------------------------------------------------------------------

#[test]
fn runs_stdlib_time_enums_factories_and_component_getters() {
    assert_native_stdout(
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
fn runs_stdlib_time_parse_offsets_fractions_and_extended_years() {
    assert_native_stdout(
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

  const utcZ = await Date.parse("2024-02-29T12:00Z")
  out.push(utcZ.toIsoString() + "|" + utcZ.getTimezoneOffsetMinutes().toString())

  const lower = await Date.parse("2024-02-29t12:00:00z")
  out.push(lower.toIsoString())

  const nineDigits = await Date.parse("2024-02-29T12:00:00.123456789Z")
  out.push(nineDigits.toIsoString())

  const maxOffset = await Date.parse("2024-02-29T12:00:00+14:00")
  out.push(
    maxOffset.toIsoString() + "|" + maxOffset.getTimezoneOffsetMinutes().toString()
  )

  const negativeYear = await Date.parse("-000001-01-01T00:00:00.000Z")
  out.push(negativeYear.toIsoString() + "|" + negativeYear.getYear().toString())

  const zeroYear = await Date.parse("0000-01-01T00:00:00.000Z")
  out.push(zeroYear.toIsoString() + "|" + zeroYear.getYear().toString())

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
         true\n\
         2024-02-29T12:00:00.000Z|0\n\
         2024-02-29T12:00:00.000Z\n\
         2024-02-29T12:00:00.123Z\n\
         2024-02-28T22:00:00.000Z|-840\n\
         -000001-01-01T00:00:00.000Z|-1\n\
         0000-01-01T00:00:00.000Z|0\n",
    );
}

#[test]
fn runs_stdlib_time_parse_and_create_reject_invalid_values() {
    assert_native_stdout(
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
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:00+14:01")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:00.1234567890Z")))
  out.push(await parseFailure(Date.parse("2024-02-29T12:00:00.")))
  out.push(await parseFailure(Date.parse("2024-02-30T12:00:00+15:00")))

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
         time zone offset is outside the legal range\n\
         invalid ISO 8601 date-time\n\
         invalid ISO 8601 date-time\n\
         day is outside the selected month\n\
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
fn runs_stdlib_time_derivations_and_protocols() {
    assert_native_stdout(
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

  out.push(
    (base != utc).toString() + "|" + (base != plusOne).toString() + "|" +
    (base == plusOne).toString() + "|" + (base < plusOne).toString() + "|" +
    (base <= utc).toString() + "|" + (base > plusOne).toString() + "|" +
    (plusOne >= base).toString() + "|" + (plusOne > base).toString() + "|" +
    (base <= plusOne).toString()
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
         true|false|true|1|0|2|true\n\
         false|true|false|true|true|false|true|true|true\n",
    );
}

#[test]
fn traps_stdlib_time_add_milliseconds_overflow() {
    let source = r#"
import { Console } from "std/process"
import { Date } from "std/time"

const max = Date.fromTimestamp(Int.getMaxValue())
const result = max.addMilliseconds(1)
Console.info(result.getTimestamp().toString())
"#;
    let Some(output) = run_native_source_with(source, &[], &[]) else {
        return;
    };
    assert!(
        !output.status.success(),
        "expected integer overflow trap but binary succeeded"
    );
    assert_eq!(output.status.code(), Some(1));
    let stdout = normalize_stdout(&output.stdout);
    assert!(
        stdout.contains("Trap: integer overflow"),
        "stdout was: {stdout:?}"
    );
}

#[test]
fn runs_stdlib_time_month_and_weekday_constants() {
    assert_native_stdout(
        r#"
import { Console } from "std/process"
import { Date, Month, Weekday } from "std/time"

Console.info(
  Month.January.toString() + "," + Month.February.toString() + "," +
  Month.March.toString() + "," + Month.April.toString() + "," +
  Month.May.toString() + "," + Month.June.toString() + "," +
  Month.July.toString() + "," + Month.August.toString() + "," +
  Month.September.toString() + "," + Month.October.toString() + "," +
  Month.November.toString() + "," + Month.December.toString()
)
Console.info(
  Weekday.Monday.toString() + "," + Weekday.Tuesday.toString() + "," +
  Weekday.Wednesday.toString() + "," + Weekday.Thursday.toString() + "," +
  Weekday.Friday.toString() + "," + Weekday.Saturday.toString() + "," +
  Weekday.Sunday.toString()
)
Console.info(
  Date.fromTimestamp(1708905600000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1708992000000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1709078400000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1709164800000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1709251200000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1709337600000).toUtc().getWeekday().toString() + "," +
  Date.fromTimestamp(1709424000000).toUtc().getWeekday().toString()
)
"#,
        "1,2,3,4,5,6,7,8,9,10,11,12\n\
         1,2,3,4,5,6,7\n\
         1,2,3,4,5,6,7\n",
    );
}

#[cfg(unix)]
#[test]
fn runs_stdlib_time_host_offset_respects_tz() {
    let source = r#"
import { Console } from "std/process"
import { Date, Month } from "std/time"

async function main(): Promise<void, Error> {
  const epoch = Date.fromTimestamp(0)
  Console.info(epoch.getTimezoneOffsetMinutes().toString())

  const local = await Date.create(2024, Month.January, 1, 0, 0, 0, 0)
  Console.info(local.getTimestamp().toString())
  Console.info(
    local.getYear().toString() + "|" + local.getMonth().toString() + "|" +
    local.getDay().toString() + "|" + local.getHour().toString() + "|" +
    local.getTimezoneOffsetMinutes().toString()
  )
  Console.info(local.toUtc().toIsoString())

  const parsed = await Date.parse("2024-01-01T00:00:00")
  Console.info(parsed.getTimestamp().toString() + "|" + parsed.getHour().toString())

  Console.info(Date.now().getTimezoneOffsetMinutes().toString())
}

await main()
"#;
    let Some(output) = run_native_source_with(source, &[], &[("TZ", "EST5")]) else {
        return;
    };
    assert!(
        output.status.success(),
        "binary exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        normalize_stdout(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = normalize_stdout(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 6, "stdout was: {stdout:?}");
    assert_eq!(lines[0], "300");
    // 2024-01-01T00:00 at UTC-5 is 2024-01-01T05:00:00Z.
    assert_eq!(lines[1], "1704085200000");
    assert_eq!(lines[2], "2024|1|1|0|300");
    assert_eq!(lines[3], "2024-01-01T05:00:00.000Z");
    assert_eq!(lines[4], "1704085200000|0");
    assert_eq!(lines[5], "300");
}

#[test]
fn runs_stdlib_encoding_base64() {
    assert_native_stdout(
        r#"
import { Console } from "std/process"
import { Base64 } from "std/encoding"
import { Error } from "std"
import type { Array, ReadonlyArray } from "std/collections"

function bytesToText(bytes: ReadonlyArray<Int.UInt8>): String {
  let text = ""
  for (let i = 0; i < bytes.length; i += 1) {
    if (i > 0) text += ","
    text += bytes[i].toString()
  }
  return text
}

async function decodeFailure(
  promise: Promise<Array<Int.UInt8>, Error>,
): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []

  out.push(Base64.encode([104, 105]))
  out.push(Base64.encode([104]))
  out.push(Base64.encode([104, 105, 106]))
  out.push(Base64.encode([104, 105, 106, 107]))
  out.push(Base64.encode([]))
  out.push(Base64.encode([251, 255]))
  out.push(Base64.encode([251, 255], Base64.Alphabet.UrlSafe))
  out.push(Base64.encode([251, 255], Base64.Alphabet.Standard))

  out.push(bytesToText(await Base64.decode("")))
  out.push(bytesToText(await Base64.decode("aGk=")))
  out.push(bytesToText(await Base64.decode("+/8=")))
  out.push(bytesToText(await Base64.decode("-_8=", Base64.Alphabet.UrlSafe)))
  out.push(bytesToText(await Base64.decode("aGk=", Base64.Alphabet.Standard)))

  out.push(await decodeFailure(Base64.decode("aGk")))
  out.push(await decodeFailure(Base64.decode("a===")))
  out.push(await decodeFailure(Base64.decode("ab=c")))
  out.push(await decodeFailure(Base64.decode("!!!!")))
  out.push(await decodeFailure(Base64.decode("aB==")))
  out.push(await decodeFailure(Base64.decode("aBl=")))
  out.push(await decodeFailure(Base64.decode("+/8=", Base64.Alphabet.UrlSafe)))

  Console.info(out.join("\n"))
}

await main()
"#,
        "aGk=\n\
         aA==\n\
         aGlq\n\
         aGlqaw==\n\
         \n\
         +/8=\n\
         -_8=\n\
         +/8=\n\
         \n\
         104,105\n\
         251,255\n\
         251,255\n\
         104,105\n\
         invalid Base64 length\n\
         invalid Base64 padding\n\
         invalid Base64 padding\n\
         invalid Base64 character\n\
         invalid Base64 padding bits\n\
         invalid Base64 padding bits\n\
         invalid Base64 character\n",
    );
}

#[test]
fn runs_stdlib_encoding_text_encoding() {
    assert_native_stdout(
        r#"
import { Console } from "std/process"
import { TextEncoding } from "std/encoding"
import { Error } from "std"
import type { Array, ReadonlyArray } from "std/collections"

function bytesToText(bytes: ReadonlyArray<Int.UInt8>): String {
  let text = ""
  for (let i = 0; i < bytes.length; i += 1) {
    if (i > 0) text += ","
    text += bytes[i].toString()
  }
  return text
}

async function decodeFailure(
  promise: Promise<String, Error>,
): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return error.message
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []

  out.push(bytesToText(TextEncoding.encode("")))
  out.push(bytesToText(TextEncoding.encode("hi")))
  out.push(bytesToText(TextEncoding.encode("hi", TextEncoding.Utf8)))
  out.push(bytesToText(TextEncoding.encode("你好")))
  out.push(bytesToText(TextEncoding.encode("😀")))
  out.push(bytesToText(TextEncoding.encode("hi你好😀")))

  out.push(await TextEncoding.decode(TextEncoding.encode("")))
  out.push(await TextEncoding.decode(TextEncoding.encode("hi")))
  out.push(await TextEncoding.decode(TextEncoding.encode("你好")))
  out.push(await TextEncoding.decode(TextEncoding.encode("😀")))
  out.push(
    await TextEncoding.decode(TextEncoding.encode("hi你好😀"), TextEncoding.Utf8),
  )
  out.push(await TextEncoding.decode([104, 105]))

  out.push(await decodeFailure(TextEncoding.decode([255])))
  out.push(await decodeFailure(TextEncoding.decode([192, 175])))
  out.push(await decodeFailure(TextEncoding.decode([237, 160, 128])))
  out.push(await decodeFailure(TextEncoding.decode([228, 189])))
  out.push(await decodeFailure(TextEncoding.decode([244, 144, 128, 128])))
  out.push(await decodeFailure(TextEncoding.decode([128])))

  Console.info(out.join("\n"))
}

await main()
"#,
        "\n\
         104,105\n\
         104,105\n\
         228,189,160,229,165,189\n\
         240,159,152,128\n\
         104,105,228,189,160,229,165,189,240,159,152,128\n\
         \n\
         hi\n\
         你好\n\
         😀\n\
         hi你好😀\n\
         hi\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n\
         invalid UTF-8\n",
    );
}

const ENCODING_JSON_HELPERS: &str = r#"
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
      entries.forEach((entry: JsonValue, key: String) => {
        parts.push("\"" + key + "\":" + compact(entry))
      })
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
"#;

fn encoding_json_source(body: &str) -> String {
    format!(
        "import {{ Console }} from \"std/process\"\nimport {{ Json, JsonValue }} from \"std/encoding\"\nimport {{ Map }} from \"std/collections\"\nimport {{ Error }} from \"std\"\nimport type {{ Array }} from \"std/collections\"\n{}\n{}",
        ENCODING_JSON_HELPERS, body
    )
}

#[test]
fn runs_stdlib_encoding_json_variants_and_parse() {
    let source = encoding_json_source(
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

  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_native_stdout(
        &source,
        "null|bool:true|num:1.5|str:hi|arr:2|obj:1|1|true\n\
         {\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
         3:true:false:1.5\n",
    );
}

#[test]
fn runs_stdlib_encoding_json_stringify_and_indent() {
    let source = encoding_json_source(
        r#"
async function main(): Promise<void, Error> {
  const out: Array<String> = []

  const arrayItems: Array<JsonValue> = [JsonValue.Number(1.5), JsonValue.String("x")]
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
    assert_native_stdout(
        &source,
        "{\"count\":2,\"list\":[true,null,\"x\"],\"ratio\":1.5}\n\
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
fn runs_stdlib_encoding_json_rejects_invalid_input_and_cycles() {
    let source = encoding_json_source(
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
  out.push(await parseFailure(Json.parse("01")))
  out.push(await parseFailure(Json.parse("[1,]")))
  out.push(await parseFailure(Json.parse("1 2")))
  out.push(await parseFailure(Json.parse("\"\\q\"")))
  out.push(await parseFailure(Json.parse("\"\\u12G4\"")))
  out.push(await parseFailure(Json.parse("\"\\uD800\"")))
  out.push(await parseFailure(Json.parse("\"\\uDC00\"")))
  out.push(await parseFailure(Json.parse("\"a\nb\"")))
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
    assert_native_stdout(
        &source,
        "invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
         invalid JSON\n\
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
fn runs_stdlib_encoding_json_escapes_unicode_and_round_trip() {
    let source = encoding_json_source(
        r#"
function describeString(value: JsonValue): String {
  return match (value) {
    JsonValue.String(text) => "len:" + text.length.toString() + ":" + text,
    _ => "not-string",
  }
}

function describeNumber(value: JsonValue): String {
  return match (value) {
    JsonValue.Number(number) => "num:" + (number + 0.5).toString(),
    _ => "not-number",
  }
}

async function main(): Promise<void, Error> {
  const out: Array<String> = []

  const escaped = await Json.parse("\"a\\\"b\\\\c\\/d\\b\\f\\n\\r\\t\"")
  out.push(await Json.stringify(escaped))
  out.push(describeString(escaped))

  const unicode = await Json.parse("\"\\u4e2d\\u6587\"")
  out.push(await Json.stringify(unicode))
  out.push(describeString(unicode))

  const emoji = await Json.parse("\"x\\uD83D\\uDE00y\"")
  out.push(await Json.stringify(emoji))
  out.push(describeString(emoji))

  const control = await Json.parse("\"\\u0001\\u001F\"")
  out.push(await Json.stringify(control))

  const keyed = await Json.parse("{\"\\u4e2d\":1}")
  out.push(compact(keyed))

  const numbers = await Json.parse("[0,-0,1.0,1.5,100,1e21,1e-7,1e-6,123.456,-2.5e-3]")
  out.push(await Json.stringify(numbers))
  out.push(describeNumber(JsonValue.Number(1.25)))

  const literals = await Json.parse("[null,true,false]")
  out.push(await Json.stringify(literals))
  const emptyObject = await Json.parse("{}")
  const emptyArray = await Json.parse("[]")
  out.push(await Json.stringify(emptyObject) + "|" + await Json.stringify(emptyArray))

  const nestedText = "{\"name\":\"tsp\",\"tags\":[\"a\",\"b\"],\"meta\":{\"ok\":true,\"count\":2,\"ratio\":1.5,\"nothing\":null}}"
  const nested = await Json.parse(nestedText)
  out.push(await Json.stringify(nested))
  out.push(await Json.stringify(nested, 2))

  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_native_stdout(
        &source,
        "\"a\\\"b\\\\c/d\\b\\f\\n\\r\\t\"\n\
         len:12:a\"b\\c/d\u{8}\u{c}\n\r\t\n\
         \"中文\"\n\
         len:2:中文\n\
         \"x😀y\"\n\
         len:4:x😀y\n\
         \"\\u0001\\u001f\"\n\
         {\"中\":1}\n\
         [0,0,1,1.5,100,1e+21,1e-7,0.000001,123.456,-0.0025]\n\
         num:1.75\n\
         [null,true,false]\n\
         {}|[]\n\
         {\"name\":\"tsp\",\"tags\":[\"a\",\"b\"],\"meta\":{\"ok\":true,\"count\":2,\"ratio\":1.5,\"nothing\":null}}\n\
         {\n  \"name\": \"tsp\",\n  \"tags\": [\n    \"a\",\n    \"b\"\n  ],\n  \"meta\": {\n    \"ok\": true,\n    \"count\": 2,\n    \"ratio\": 1.5,\n    \"nothing\": null\n  }\n}\n",
    );
}

#[test]
fn runs_stdlib_encoding_json_number_formatting() {
    let source = encoding_json_source(
        r#"
async function main(): Promise<void, Error> {
  const out: Array<String> = []
  out.push(await Json.stringify(JsonValue.Number(0.1 + 0.2)))
  out.push(await Json.stringify(JsonValue.Number(0.1)))
  out.push(await Json.stringify(JsonValue.Number(1.0 / 3.0)))
  out.push(await Json.stringify(JsonValue.Number(100000.0)))
  out.push(await Json.stringify(JsonValue.Number(1e20)))
  out.push(await Json.stringify(JsonValue.Number(1e21)))
  out.push(await Json.stringify(JsonValue.Number(1e-5)))
  out.push(await Json.stringify(JsonValue.Number(1e-6)))
  out.push(await Json.stringify(JsonValue.Number(1e-7)))
  out.push(await Json.stringify(JsonValue.Number(1.234e-7)))
  out.push(await Json.stringify(JsonValue.Number(9007199254740992.0)))
  out.push(await Json.stringify(JsonValue.Number(-0.0)))
  out.push(await Json.stringify(JsonValue.Number(5e-324)))
  out.push(await Json.stringify(JsonValue.Number(1.7976931348623157e308)))
  Console.info(out.join("\n"))
}

await main()
"#,
    );
    assert_native_stdout(
        &source,
        "0.30000000000000004\n\
         0.1\n\
         0.3333333333333333\n\
         100000\n\
         100000000000000000000\n\
         1e+21\n\
         0.00001\n\
         0.000001\n\
         1e-7\n\
         1.234e-7\n\
         9007199254740992\n\
         0\n\
         5e-324\n\
         1.7976931348623157e+308\n",
    );
}
