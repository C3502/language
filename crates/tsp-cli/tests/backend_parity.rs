use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RUN_TIMEOUT: Duration = Duration::from_secs(15);

fn unique_stem(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "tsp-parity-{tag}-{}-{unique}-{sequence}",
        std::process::id()
    ))
}

fn wait_with_timeout(mut child: Child, label: &str) -> Output {
    let deadline = Instant::now() + RUN_TIMEOUT;
    loop {
        match child.try_wait().expect("failed to poll child process") {
            Some(_) => return child.wait_with_output().expect("collect child output"),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label} timed out after {RUN_TIMEOUT:?}");
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn normalize(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn run_node_script_with_environment(
    path: &Path,
    environment: &[(&str, &str)],
    removed_environment: &[&str],
) -> Option<Output> {
    let mut command = Command::new("node");
    command
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in environment {
        command.env(name, value);
    }
    for name in removed_environment {
        command.env_remove(name);
    }
    let spawned = command.spawn();
    match spawned {
        Ok(child) => Some(wait_with_timeout(child, "node")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("TSP_REQUIRE_NODE is set but node was not found: {error}");
            }
            eprintln!("skipping JavaScript parity assertions: node was not found");
            None
        }
        Err(error) => panic!("failed to run node: {error}"),
    }
}

fn run_node_script(path: &Path) -> Option<Output> {
    run_node_script_with_environment(path, &[], &[])
}

fn run_javascript(javascript: &str) -> Option<Output> {
    run_javascript_with_environment(javascript, &[], &[])
}

fn run_javascript_with_environment(
    javascript: &str,
    environment: &[(&str, &str)],
    removed_environment: &[&str],
) -> Option<Output> {
    let file = unique_stem("js").with_extension("mjs");
    fs::write(&file, javascript).expect("write generated module");
    let output = run_node_script_with_environment(&file, environment, removed_environment);
    let _ = fs::remove_file(&file);
    output
}

fn native_compiler() -> OsString {
    std::env::var_os("TSP_CLANG").unwrap_or_else(|| OsString::from("clang"))
}

fn run_llvm_ir(llvm_ir: &str) -> Option<Output> {
    run_llvm_ir_with_environment(llvm_ir, &[], &[])
}

fn run_llvm_ir_with_environment(
    llvm_ir: &str,
    environment: &[(&str, &str)],
    removed_environment: &[&str],
) -> Option<Output> {
    let stem = unique_stem("native");
    let ir_path = stem.with_extension("ll");
    let binary_path = if cfg!(windows) {
        stem.with_extension("exe")
    } else {
        stem.with_extension("bin")
    };

    fs::write(&ir_path, llvm_ir).expect("write generated LLVM IR");
    let compiler = native_compiler();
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
    let _ = fs::remove_file(&ir_path);
    let link = match link {
        Ok(link) => link,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NATIVE_CLANG").is_some() {
                panic!("TSP_REQUIRE_NATIVE_CLANG is set but clang was not found: {error}");
            }
            eprintln!("skipping native parity assertions: clang was not found");
            return None;
        }
        Err(error) => panic!("failed to run clang: {error}"),
    };
    if !link.status.success() {
        let _ = fs::remove_file(&binary_path);
        panic!(
            "clang failed with {}\nstderr:\n{}\nLLVM IR:\n{}",
            link.status,
            String::from_utf8_lossy(&link.stderr),
            llvm_ir
        );
    }

    let mut command = Command::new(&binary_path);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    for (name, value) in environment {
        command.env(name, value);
    }
    for name in removed_environment {
        command.env_remove(name);
    }
    let child = command
        .spawn()
        .expect("the linked binary should be executable");
    let output = wait_with_timeout(child, "native binary");
    let _ = fs::remove_file(&binary_path);
    Some(output)
}

fn emit_javascript(name: &str, source: &str) -> String {
    let path = unique_stem(name);
    tsp_backend_js::emit_module(source, &path).unwrap_or_else(|diagnostics| {
        panic!("JavaScript emission failed for {name}:\n{diagnostics:#?}\nsource:\n{source}")
    })
}

fn emit_llvm(name: &str, source: &str) -> String {
    let path = unique_stem(name);
    tsp_backend_native::emit_module(source, &path).unwrap_or_else(|diagnostics| {
        panic!("native emission failed for {name}:\n{diagnostics:#?}\nsource:\n{source}")
    })
}

fn assert_outputs(name: &str, javascript: &str, llvm_ir: &str, expected: &str) {
    let mut js_stdout = None;
    if let Some(output) = run_javascript(javascript) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{name}: node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
            output.status
        );
        assert_eq!(
            stdout, expected,
            "{name}: JavaScript stdout mismatch\nstderr:\n{stderr}"
        );
        js_stdout = Some(stdout);
    }

    let mut native_stdout = None;
    if let Some(output) = run_llvm_ir(llvm_ir) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{name}: native binary exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\nLLVM IR:\n{llvm_ir}",
            output.status
        );
        assert_eq!(
            stdout, expected,
            "{name}: native stdout mismatch\nstderr:\n{stderr}"
        );
        native_stdout = Some(stdout);
    }

    if let (Some(js), Some(native)) = (js_stdout, native_stdout) {
        assert_eq!(js, native, "{name}: JavaScript and native stdout diverged");
    }
}

fn assert_parity(name: &str, source: &str, expected: &str) {
    let javascript = emit_javascript(name, source);
    let llvm_ir = emit_llvm(name, source);
    assert_outputs(name, &javascript, &llvm_ir, expected);
}

fn assert_parity_streams(
    name: &str,
    source: &str,
    environment: &[(&str, &str)],
    removed_environment: &[&str],
    expected_stdout: &str,
    expected_stderr: &str,
) {
    let javascript = emit_javascript(name, source);
    let llvm_ir = emit_llvm(name, source);

    let mut js_outputs = None;
    if let Some(output) =
        run_javascript_with_environment(&javascript, environment, removed_environment)
    {
        let stdout = normalize(&output.stdout);
        let stderr = normalize(&output.stderr);
        assert!(
            output.status.success(),
            "{name}: node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
            output.status
        );
        assert_eq!(
            stdout, expected_stdout,
            "{name}: JavaScript stdout mismatch\nstderr:\n{stderr}"
        );
        assert_eq!(
            stderr, expected_stderr,
            "{name}: JavaScript stderr mismatch\nstdout:\n{stdout}"
        );
        js_outputs = Some((stdout, stderr));
    }

    let mut native_outputs = None;
    if let Some(output) = run_llvm_ir_with_environment(&llvm_ir, environment, removed_environment) {
        let stdout = normalize(&output.stdout);
        let stderr = normalize(&output.stderr);
        assert!(
            output.status.success(),
            "{name}: native binary exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\nLLVM IR:\n{llvm_ir}",
            output.status
        );
        assert_eq!(
            stdout, expected_stdout,
            "{name}: native stdout mismatch\nstderr:\n{stderr}"
        );
        assert_eq!(
            stderr, expected_stderr,
            "{name}: native stderr mismatch\nstdout:\n{stdout}"
        );
        native_outputs = Some((stdout, stderr));
    }

    if let (Some(js), Some(native)) = (js_outputs, native_outputs) {
        assert_eq!(js, native, "{name}: JavaScript and native streams diverged");
    }
}

fn assert_project_parity(name: &str, files: &[(&str, &str)], entry: &str, expected: &str) {
    let root = unique_stem(name);
    fs::create_dir_all(&root).expect("create temporary project");
    for (relative, content) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create project directory");
        }
        fs::write(&path, content).expect("write project file");
    }

    let js_result = tsp_backend_js::emit_project(&root, entry);
    let native_result = tsp_backend_native::emit_project(&root, entry);
    let _ = fs::remove_dir_all(&root);

    let javascript = js_result.unwrap_or_else(|diagnostics| {
        panic!("JavaScript project emission failed for {name}:\n{diagnostics:#?}")
    });
    let llvm_ir = native_result.unwrap_or_else(|diagnostics| {
        panic!("native project emission failed for {name}:\n{diagnostics:#?}")
    });
    assert_outputs(name, &javascript, &llvm_ir, expected);
}

/// Emits a whole project through both backends and returns the generated
/// JavaScript module together with the generated LLVM IR.
fn emit_project_outputs(name: &str, files: &[(&str, &str)], entry: &str) -> (String, String) {
    let root = unique_stem(name);
    fs::create_dir_all(&root).expect("create temporary project");
    for (relative, content) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create project directory");
        }
        fs::write(&path, content).expect("write project file");
    }

    let js_result = tsp_backend_js::emit_project(&root, entry);
    let native_result = tsp_backend_native::emit_project(&root, entry);
    let _ = fs::remove_dir_all(&root);

    let javascript = js_result.unwrap_or_else(|diagnostics| {
        panic!("JavaScript project emission failed for {name}:\n{diagnostics:#?}")
    });
    let llvm_ir = native_result.unwrap_or_else(|diagnostics| {
        panic!("native project emission failed for {name}:\n{diagnostics:#?}")
    });
    (javascript, llvm_ir)
}

/// Collects the runtime module variables (`__tsp_module_<id>`) a generated
/// JavaScript module refers to. A module that is only imported for its
/// compile-time declarations never becomes one of them.
fn runtime_module_ids(javascript: &str) -> BTreeSet<String> {
    const MARKER: &str = "__tsp_module_";

    let mut ids = BTreeSet::new();
    let mut rest = javascript;
    while let Some(index) = rest.find(MARKER) {
        rest = &rest[index + MARKER.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        ids.insert(digits);
    }
    ids
}

fn assert_trap_parity(name: &str, source: &str) {
    let javascript = emit_javascript(name, source);
    let llvm_ir = emit_llvm(name, source);

    if let Some(output) = run_javascript(&javascript) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "{name}: node unexpectedly succeeded\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            !stdout.contains("unreachable"),
            "{name}: JavaScript continued after trap:\n{stdout}"
        );
    }

    if let Some(output) = run_llvm_ir(&llvm_ir) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "{name}: native binary unexpectedly succeeded\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            !stdout.contains("unreachable"),
            "{name}: native continued after trap:\n{stdout}"
        );
    }
}

#[test]
fn parity_arithmetic_and_unary_operators() {
    assert_parity(
        "arithmetic",
        r#"import { Console } from "std/process"

function main(): void {
  Console.info((2 + 3 * 4).toString())
  Console.info(((2 + 3) * 4).toString())
  Console.info((10 - 3 - 2).toString())
  Console.info((-8 / 2).toString())
  Console.info((-7 % 2).toString())
  Console.info((2 ** 10).toString())
  Console.info((~5).toString())
  Console.info((+(-5)).toString())
  Console.info((-(-5)).toString())
  Console.info((!true).toString())
  Console.info((!false).toString())
  Console.info(1 < 2 ? "lt" : "ge")
}

main()
"#,
        "14\n20\n5\n-4\n-1\n1024\n-6\n-5\n5\nfalse\ntrue\nlt\n",
    );
}

#[test]
fn parity_string_raw_templates() {
    assert_parity(
        "string-raw",
        r#"import { Console } from "std/process"

class Template {
  constructor(public raw: String[]) {}
}

let template = new Template(["a\\n", "b", "c"])
Console.info(String.raw(template, 7, true))
Console.info(String.raw(template, "x"))
"#,
        "a\\n7btruec\na\\nxbc\n",
    );
}

#[test]
fn parity_floating_point_arithmetic() {
    assert_parity(
        "floats",
        r#"import { Console } from "std/process"

function half(n: Float): Float {
  return n / 2.0
}

function main(): void {
  Console.info((3.5 + 1.5).toString())
  Console.info((-2.25 + 1e2).toString())
  Console.info((10.0 + 0.5).toString())
  Console.info((7.0 / 2.0).toString())
  Console.info((2.5 * 4.0).toString())
  Console.info((5.5 % 2.0).toString())
  Console.info((2.0 ** 3.0).toString())
  Console.info((0.5 - 3.5).toString())
  Console.info((1.5 < 2.0).toString())
  Console.info((2.5 > 2.5).toString())
  Console.info((2.5 >= 2.5).toString())
  Console.info((1.5 == 1.5).toString())
  Console.info((1.5 != 2.0).toString())
  let f = 1.5
  f += 2.5
  Console.info(f.toString())
  f *= 2.0
  Console.info(f.toString())
  f /= 4.0
  Console.info(f.toString())
  Console.info(half(7.0).toString())
  Console.info(half(3.5).toString())
}

main()
"#,
        "5\n97.75\n10.5\n3.5\n10\n1.5\n8\n-3\ntrue\nfalse\ntrue\ntrue\ntrue\n4\n8\n2\n3.5\n1.75\n",
    );
}

#[test]
fn parity_int64_arithmetic() {
    assert_parity(
        "bigint",
        r#"import { Console } from "std/process"

function main(): void {
  let a = 0
  let b = 42
  let c = -100
  let d = 1_000_000
  let h = 0xff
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
fn parity_int_float_integer_semantics_and_conversions() {
    assert_parity(
        "int-float-semantics",
        r#"import { Console } from "std/process"

let intValue: Int = 42
let floatValue: Float = 3.75
let wide = 1 << 62
let max = Int.getMaxValue()

Console.info(String((7 / 2).toString()) + " " + String((-7 / 2).toString()) + " " + String((7 % 2).toString()) + " " + String((-7 % 2).toString()))
Console.info(String((wide & max).toString()) + " " + String((wide | 3).toString()) + " " + String((wide ^ 3).toString()) + " " + String((wide >> 60).toString()) + " " + String(((-1) >>> 1).toString()))
Console.info(String(intValue.toFloat().toString()) + " " + String((127).toInt8().toString()))
Console.info(String(floatValue.toInt().toString()) + " " + String((1.5).toFloat32().toString()))
"#,
        "3 -3 1 -1\n4611686018427387904 4611686018427387907 4611686018427387907 4 9223372036854775807\n42 127\n3 1.5\n",
    );
}

#[test]
fn parity_int_float_and_regexp_parse_success_and_failure() {
    assert_parity(
        "int-float-regexp-parse",
        r#"import { Console } from "std/process"

let parsedInt = await Int.parse("7f", 16)
let parsedFloat = await Float.parse("3.5")
let parsedRegExp = await RegExp.parse("a+")
Console.info(String(parsedInt.toString()) + " " + String(parsedFloat.toString()))
Console.info("regexp parse succeeded")

try {
  await Int.parse("not an integer")
  Console.info("unexpected int success")
} catch (error: Error) {
  Console.info("caught Int.parse error")
}

try {
  await Float.parse("not a float")
  Console.info("unexpected float success")
} catch (error: Error) {
  Console.info("caught Float.parse error")
}

try {
  await RegExp.parse("[")
  Console.info("unexpected regexp success")
} catch (error: Error) {
  Console.info("caught RegExp.parse error")
}

if (parsedRegExp === undefined) {
  Console.info("unexpected regexp value")
}
"#,
        "127 3.5\nregexp parse succeeded\ncaught Int.parse error\ncaught Float.parse error\ncaught RegExp.parse error\n",
    );
}

#[test]
fn parity_string_code_unit_and_code_point_optionals() {
    assert_parity(
        "string-code-indexes",
        r#"import { Console } from "std/process"

let text = "A"
Console.info(String(text.charCodeAt(0)) + " " + String(text.codePointAt(0)))
Console.info(String((text.charCodeAt(99) === undefined).toString()) + " " + String((text.codePointAt(99) === undefined).toString()))
"#,
        "65 65\ntrue true\n",
    );
}

#[test]
fn parity_unicode_string_code_units_and_code_points() {
    assert_parity(
        "unicode-string-semantics",
        r#"import { Console } from "std/process"

const text = "é😀a"
Console.info(text.length.toString())
Console.info(text[0] + "|" + text[1] + "|" + text[2] + "|" + text[3])
Console.info(text.charAt(0) + "|" + text.charAt(1) + "|" + (text.at(-1) ?? ""))
Console.info((text.charCodeAt(0) ?? -1).toString() + "|" +
  (text.charCodeAt(1) ?? -1).toString() + "|" +
  (text.codePointAt(1) ?? -1).toString())

let out = ""
for (const ch of text) {
  out = out + "[" + ch + "]"
}
Console.info(out)
"#,
        "4\né|�|�|a\né|�|a\n233|55357|128512\n[é][😀][a]\n",
    );
}

#[test]
fn parity_int_division_by_zero_traps() {
    assert_trap_parity(
        "int-division-by-zero",
        r#"function divide(value: Int, divisor: Int): Int {
  return value / divisor
}

divide(7, 0)
"#,
    );
}

#[test]
fn parity_int_min_division_overflow_traps() {
    assert_trap_parity(
        "int-min-division-overflow",
        r#"function divideByNegativeOne(value: Int): Int {
  let divisor: Int = -1
  return value / divisor
}

divideByNegativeOne(Int.getMinValue())
"#,
    );
}

#[test]
fn parity_bitwise_and_shift_operators() {
    assert_parity(
        "bitwise",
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
fn parity_compound_assignments() {
    assert_parity(
        "compound",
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
fn parity_short_circuit_and_conditional_logic() {
    assert_parity(
        "short-circuit",
        r#"import { Console } from "std/process"

function side(): Boolean {
  Console.info("SIDE")
  return true
}

function main(): void {
  let a = false && side()
  let b = true || side()
  let c = true && side()
  let d = false || side()
  Console.info(a.toString() + "," + b.toString() + "," + c.toString() + "," + d.toString())
  Console.info((null ?? 42).toString())
  Console.info(undefined ?? "hi")
  Console.info(3 > 2 ? "yes" : "no")
  Console.info(2 > 3 ? "yes" : "no")
}

main()
"#,
        "SIDE\nSIDE\nfalse,true,true,true\n42\nhi\nyes\nno\n",
    );
}

#[test]
fn parity_update_expressions_on_locals_fields_and_indices() {
    assert_parity(
        "updates",
        r#"import { Console } from "std/process"

class Box {
  constructor(public n: Int) {}
}

let local = 5
local++
local++
Console.info(local)
Console.info(--local)
local--
Console.info(local)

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
        "7\n6\n5\n6\n7\n6\n3\n4\n0\n33\n14\n",
    );
}

#[test]
fn parity_control_flow_loops_and_nested_break_continue() {
    assert_parity(
        "control-flow",
        r#"import { Console } from "std/process"

function main(): void {
  let out = ""
  for (let i = 0; i < 5; i++) {
    if (i == 1) {
      continue
    }
    if (i == 4) {
      break
    }
    out = out + i.toString()
  }
  Console.info(out)

  let w = 0
  while (w < 3) {
    w += 1
  }
  Console.info(w)
  w = 1
  while (w < 2) {
    w += 1
  }
  Console.info(w)

  let d = 0
  do {
    d += 5
  } while (d < 12)
  Console.info(d)

  let nested = 0
  for (let i = 0; i < 3; i++) {
    for (let j = 0; j < 3; j++) {
      if (j == 1) {
        continue
      }
      if (i == 2) {
        break
      }
      nested += 1
    }
  }
  Console.info(nested)

  let sum = 0
  for (let v of [10, 20, 30]) {
    sum += v
  }
  Console.info(sum)

  for (let k in ["x", "y"]) {
    Console.info(k)
  }

  let cond = ""
  for (let i = 0; i < 3; i++) {
    if (i == 0) {
      cond = cond + "a"
    } else if (i == 1) {
      cond = cond + "b"
    } else {
      cond = cond + "c"
    }
  }
  Console.info(cond)
}

main()
"#,
        "023\n3\n2\n15\n4\n60\n0\n1\nabc\n",
    );
}

#[test]
fn parity_functions_defaults_optional_rest_spread_and_destructuring() {
    assert_parity(
        "functions",
        r#"import { Console } from "std/process"

function collect(
  first: Int,
  second: Int = 5,
  ...rest: Int[]
): String {
  return first.toString() + ":" + second.toString() + ":" + rest.length.toString()
}

function destructured([a, , b = 9, ...rest]: Int[]): String {
  return a.toString() + ":" + b.toString() + ":" + rest.length.toString()
}

function addPair([a, b]: Int[]): Int {
  return a + b
}

function scale(base: Int, factor?: Int): Int {
  let chosen = factor ? factor : 1
  return base * chosen
}

function divide(value: Int, factor: Int = 2): Int {
  return value / factor
}

function sumAll(base: Int, ...nums: Int[]): Int {
  let total = base
  for (let n of nums) {
    total += n
  }
  return total
}

let pair = [2, 3]
let extra = [4, 5]
let combined = [1, ...pair, ...extra]
Console.info(collect(1))
Console.info(collect(1, 2, 3, 4))
Console.info(destructured([1, 2, 3, 4]))
Console.info(destructured([1]))
Console.info(addPair([12, 30]))
Console.info(scale(3).toString())
Console.info(scale(3, 10).toString())
Console.info(divide(10).toString())
Console.info(divide(10, 5).toString())
Console.info(combined.length.toString())
Console.info(sumAll(100, ...combined).toString())
Console.info(sumAll(50).toString())
"#,
        "1:5:0\n1:2:2\n1:3:1\n1:9:0\n42\n3\n30\n5\n2\n5\n115\n50\n",
    );
}

#[test]
fn parity_closures_first_class_functions_and_trailing_closures() {
    assert_parity(
        "closures",
        r#"import { Console } from "std/process"

function double(x: Int): Int {
  return x * 2
}

function apply(x: Int, fn: (n: Int) => Int): Int {
  return fn(x)
}

function makeCounter(start: Int): () => Int {
  let count = start
  return () => {
    count += 1
    return count
  }
}

function makeAdder(a: Int): (b: Int) => Int {
  return (b: Int) => a + b
}

function runThunk(fn: () => Int): Int {
  return fn()
}

let c = makeCounter(10)
Console.info(c().toString() + " " + c().toString() + " " + c().toString())
Console.info(makeAdder(7)(8).toString())
Console.info(apply(21, double).toString())
let base = 5
Console.info(runThunk { base * base }.toString())
let cube = (n: Int) => {
  n * n * n
}
Console.info(cube(3).toString())
"#,
        "11 12 13\n15\n42\n25\n27\n",
    );
}

#[test]
fn parity_classes_inheritance_vtables_getters_setters_and_statics() {
    assert_parity(
        "classes",
        r#"import { Console } from "std/process"

class Animal {
  static count: Int = 10

  constructor(public name: String) {
    Animal.count += 1
  }

  speak(): String {
    return "..."
  }

  static total(): Int {
    return Animal.count
  }
}

class Dog extends Animal {
  private _energy: Int = 5

  constructor(name: String, public breed: String) {
    super(name)
  }

  override speak(): String {
    return this.name + ":" + super.speak() + ":woof"
  }

  get energy(): Int {
    return this._energy
  }

  set energy(v: Int) {
    this._energy = v
  }
}

function greet(a: Animal): String {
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
Console.info((d instanceof Dog).toString() + " " +
  (d instanceof Animal).toString() + " " +
  (a instanceof Dog).toString())
"#,
        "Rex:...:woof\nCorgi\n5\n42\n11\ntrue true true\n",
    );
}

#[test]
fn parity_interface_default_methods() {
    assert_parity(
        "interface-defaults",
        r#"import { Console } from "std/process"

interface Greeter {
  greet(): String {
    return "hello"
  }
}

class Base {
  base(): String {
    return "base"
  }
}

class DefaultGreeter extends Base implements Greeter {}

class OverrideGreeter implements Greeter {
  greet(): String {
    return "override"
  }
}

Console.info(new DefaultGreeter().greet())
Console.info(new DefaultGreeter().base())
Console.info(new OverrideGreeter().greet())
"#,
        "hello\nbase\noverride\n",
    );
}

#[test]
fn parity_callable_constructors_and_spread_arguments() {
    assert_parity(
        "callable-constructors",
        r#"import { Console } from "std/process"

enum Pair {
  Make(left: Int, right: Int),
}

class Point {
  constructor(public x: Int, public y: Int) {}
  sum(): Int {
    return this.x + this.y
  }
}

class Point3D extends Point {
  constructor(x: Int, y: Int, public z: Int) {
    super(...[x, y])
  }
  total(): Int {
    return this.sum() + this.z
  }
}

let p = Point(2, 3)
let q = new Point(4, 5)
Console.info(p.sum().toString() + " " + q.sum().toString())
let p3 = Point3D(1, 2, 3)
Console.info(p3.total())
let args = [7, 8]
let made = Pair.Make(...args)
Console.info(match (made) {
  Pair.Make(l, r) => l.toString() + "," + r.toString(),
})
"#,
        "5 9\n6\n7,8\n",
    );
}

#[test]
fn parity_constant_and_tagged_enums_with_match() {
    assert_parity(
        "enums",
        r#"import { Console } from "std/process"

enum Color {
  Red,
  Green = 10,
  Blue,
}

enum Option {
  Some(value: Int),
  None(),
}

function unwrapOr(opt: Option, fallback: Int): Int {
  return match (opt) {
    Option.Some(v) if (v > 0) => v * 10,
    Option.Some(v) => v,
    Option.None() => fallback,
  }
}

Console.info(Color.Red.toString() + " " +
  Color.Green.toString() + " " +
  Color.Blue.toString())
Console.info(match (Color.Blue) {
  Color.Red => "r",
  Color.Blue => "b",
  _ => "other",
})
Console.info(unwrapOr(Option.Some(4), 99))
Console.info(unwrapOr(Option.Some(-2), 99))
Console.info(unwrapOr(Option.None(), 99))
"#,
        "0 10 11\nb\n40\n-2\n99\n",
    );
}

#[test]
fn parity_match_literals_wildcards_bindings_guards_or_arrays_and_blocks() {
    assert_parity(
        "match-core",
        r#"import { Console } from "std/process"

function classify(n: Int): String {
  return match (n) {
    (1 || 2) => "small",
    x if (x > 10) => {
      Console.info("big")
      yield "big:" + x.toString()
    }
    x => "num:" + x.toString(),
  }
}

function describe(xs: Int[]): Int {
  return match (xs) {
    [] => 0,
    [single] => single,
    [first, second, ...rest] => first + second + rest.length,
  }
}

Console.info(match ("z") {
  "a" => "A",
  _ => "other",
})
Console.info(classify(2))
Console.info(classify(15))
Console.info(classify(5))
Console.info(classify(0))
Console.info(describe([]))
Console.info(describe([7]))
Console.info(describe([10, 20]))
Console.info(describe([10, 20, 30, 40]))
"#,
        "other\nsmall\nbig\nbig:15\nnum:5\nnum:0\n0\n7\n30\n32\n",
    );
}

#[test]
fn parity_match_class_and_interface_type_patterns() {
    assert_parity(
        "match-type-patterns",
        r#"import { Console } from "std/process"

interface Named {
  name(): String
}

class Animal {
  kind(): String {
    return "animal"
  }
}

class Dog extends Animal implements Named {
  constructor(public label: String) {
    super()
  }
  name(): String {
    return this.label
  }
}

class Cat implements Named {
  constructor(public label: String) {}
  name(): String {
    return this.label
  }
}

class Rock {}

function tag(value: unknown): String {
  return match (value) {
    (dog: Dog) => "dog:" + dog.label,
    (named: Named) => "named",
    (animal: Animal) => "animal",
    _ => "other",
  }
}

Console.info(tag(new Dog("Rex")))
Console.info(tag(new Cat("Mia")))
Console.info(tag(new Animal()))
Console.info(tag(new Rock()))
"#,
        "dog:Rex\nnamed\nanimal\nother\n",
    );
}

#[test]
fn parity_namespaces_nested_merged_and_mutable_state() {
    assert_parity(
        "namespaces",
        r#"import { Console } from "std/process"

namespace Counter {
  export let value = 10
  export function inc(step: Int): Int {
    value += step
    return value
  }
  export namespace Inner {
    export const factor = 3
    export function triple(n: Int): Int {
      return n * factor
    }
  }
}

namespace Counter {
  export let extra = 1
  export function bumpExtra(step: Int): Int {
    extra += step
    return extra
  }
}

Console.info(Counter.value)
Console.info(Counter.inc(5))
Console.info(Counter.Inner.triple(Counter.value))
Console.info(Counter.bumpExtra(4))
Console.info(Counter.extra)
"#,
        "10\n15\n45\n5\n5\n",
    );
}

#[test]
fn parity_generators_yield_yield_star_and_finally() {
    assert_parity(
        "generators",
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
fn parity_generator_next_and_custom_iterable() {
    assert_parity(
        "generator-next-iterable",
        r#"import { Console } from "std/process"
import { IteratorResult } from "std/collections"

function* nums() {
  yield 1
  yield 2
  return 3
}

let g = nums()
let r1 = g.next()
let r2 = g.next()
let r3 = g.next()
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
let sum = 0
for (let v of nums()) {
  sum += v
}
Console.info(sum)

class Range {
  constructor(public limit: Int) {}
  *values() {
    yield 10
    yield 20
    yield 30
  }
  iterator() {
    return this.values()
  }
}

let total = 0
for (let v of new Range(3)) {
  total += v
}
Console.info(total)
let it = new Range(3).iterator()
Console.info(match (it.next()) {
  IteratorResult.Yield(v) => v.toString(),
  IteratorResult.Done(v) => "done",
})
"#,
        "y1\ny2\nd3\n3\n60\n10\n",
    );
}

#[test]
fn parity_using_disposal_lifo_and_early_return() {
    assert_parity(
        "using",
        r#"import { Console } from "std/process"

class Guard {
  constructor(public label: String) {
    Console.info("open:" + label)
  }
  dispose(): void {
    Console.info("close:" + this.label)
  }
}

function work(): Int {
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
fn parity_await_using_and_for_await_of() {
    assert_parity(
        "await-using",
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

class AsyncRes {
  constructor(public name: String) {
    Console.info("open:" + name)
  }
  async dispose(): Promise<void> {
    Console.info("close:" + this.name)
  }
}

async function run(): Promise<Int> {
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
fn parity_async_await_and_promise_microtask_order() {
    assert_parity(
        "async-promises",
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  Promise.resolve(1).then((v: Int) => {
    order = order + "a"
  })
  order = order + "sync"
  await Promise.resolve()
  Console.info(order)

  let chained = Promise.resolve(10)
    .then((v: Int) => v + 5)
    .then((v: Int) => v * 2)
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
fn parity_promise_combinators() {
    assert_parity(
        "promise-combinators",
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
  Console.info(all.length.toString() + " " + total.toString())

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

  let pending = Promise.withResolvers<Int>()
  pending.resolve(11)
  Console.info((await pending.promise).toString())
}

await main()
"#,
        "3 6\n9\nF5R\n4\n11\n",
    );
}

#[test]
fn parity_promise_combinators_accept_strings_as_iterables() {
    assert_parity(
        "promise-string-iterables",
        r#"import { Console } from "std/process"
import { Promise, SettleMode } from "std/async"

async function main(): Promise<void> {
  let all = await Promise.all("a😀")
  Console.info(all.length.toString() + ":" + all[0] + "|" + all[1])

  let settled = await Promise.all("ab", SettleMode.AllSettled)
  let settled_out = ""
  for (let item of settled) {
    settled_out = settled_out + match (item) {
      Promise.SettledResult.Fulfilled(value) => value,
      Promise.SettledResult.Rejected(_) => "error",
    }
  }
  Console.info(settled_out)

  Console.info(await Promise.any("xyz"))
  Console.info(await Promise.race("xyz"))
}

await main()
"#,
        "2:a|😀\nab\nx\nx\n",
    );
}

#[test]
fn parity_promise_combinators_accept_custom_iterables() {
    assert_parity(
        "promise-custom-iterables",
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
  let all = await Promise.all(new Values())
  Console.info(all.length.toString() + ":" + all[0] + "|" + all[1])
}

await main()
"#,
        "2:x|y\n",
    );
}

#[test]
fn parity_timeout_and_abort_controller() {
    assert_parity(
        "timeout-abort",
        r#"import { Console } from "std/process"
import { Promise, AbortController, AbortSignal, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  let late = Timer.timeout(500, () => {
    order = order + "late"
  })
  let cancelled = Timer.timeout(5, () => {
    order = order + "cancel"
  })
  cancelled.dispose()
  let done = new Promise<void>((resolve) => {
    Timer.timeout(1, () => {
      order = order + "early"
      resolve()
    })
  })
  await done
  Console.info(order)

  await Timer.sleep(0)
  order = order + ",zero"
  Console.info(order)
  late.dispose()

  let ctrl = new AbortController()
  Console.info(ctrl.signal.aborted.toString())
  ctrl.abort(new Error("stop"))
  Console.info(ctrl.signal.aborted.toString())
  let reason = ctrl.signal.reason
  Console.info((reason != null).toString())
  let sig2 = AbortSignal.abort()
  Console.info(sig2.aborted.toString())
}

await main()
"#,
        "early\nearly,zero\nfalse\ntrue\ntrue\ntrue\n",
    );
}

#[test]
fn parity_std_async_1_15_7_promise_and_settle_mode() {
    assert_parity(
        "std-async-promise-1-15-7",
        r#"import { Console } from "std/process"
import { Promise, SettleMode } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"

function describe(outcome: Promise.SettledResult<Int, Error>): String {
  return match (outcome) {
    Promise.SettledResult.Fulfilled(value) => "F:" + value.toString(),
    Promise.SettledResult.Rejected(reason) => "R:" + reason.message,
  }
}

async function main(): Promise<void> {
  let omitted = await Promise.all([Promise.resolve(1), Promise.resolve(2)])
  Console.info("omitted:" + omitted.length.toString() + ":" + omitted[0].toString() + omitted[1].toString())

  let explicit = await Promise.all([3, Promise.resolve(4)], SettleMode.FailFast)
  Console.info("explicit:" + explicit.length.toString() + ":" + explicit[0].toString() + explicit[1].toString())

  let omittedFailure = ""
  try {
    await Promise.all([
      Promise.resolve(1),
      Promise.reject(new Error("first")),
      Promise.reject(new Error("second")),
    ])
  } catch (error: Error) {
    omittedFailure = error.message
  }
  Console.info("omittedFailure:" + omittedFailure)

  let explicitFailure = ""
  try {
    await Promise.all([Promise.reject(new Error("explicit"))], SettleMode.FailFast)
  } catch (error: Error) {
    explicitFailure = error.message
  }
  Console.info("explicitFailure:" + explicitFailure)

  let outcomes = await Promise.all(
    [Promise.resolve(5), Promise.reject(new Error("bad")), Promise.resolve(7)],
    SettleMode.AllSettled,
  )
  let parts: Array<String> = []
  for (let outcome of outcomes) {
    parts.push(describe(outcome))
  }
  Console.info("allSettled:" + parts.join("|"))

  let plain = await Promise.all([8, 9], SettleMode.AllSettled)
  let plainParts: Array<String> = []
  for (let outcome of plain) {
    plainParts.push(describe(outcome))
  }
  Console.info("allSettledPlain:" + plainParts.join("|"))

  let empty: Array<Promise<Int, Error>> = []
  let emptyFailFast = await Promise.all(empty)
  let emptyAllSettled = await Promise.all(empty, SettleMode.AllSettled)
  Console.info("empty:" + emptyFailFast.length.toString() + ":" + emptyAllSettled.length.toString())

  let anyEmpty = ""
  try {
    await Promise.any(empty)
  } catch (error: Error) {
    anyEmpty = error.name + ":" + error.message
  }
  Console.info("anyEmpty:" + anyEmpty)

  let resolvers = Promise.withResolvers<Int>()
  resolvers.resolve(11)
  Console.info("withResolvers:" + (await resolvers.promise).toString())

  let rejected = Promise.withResolvers<Int, Error>()
  rejected.reject(new Error("rejected"))
  let rejectedMessage = ""
  try {
    await rejected.promise
  } catch (error: Error) {
    rejectedMessage = error.message
  }
  Console.info("withResolversReject:" + rejectedMessage)

  let order = ""
  let chained = Promise.resolve(2)
    .then((value: Int) => {
      order = order + "then;"
      return value + 1
    })
    .then((value: Int) => value * 2)
    .finally(() => {
      order = order + "finally;"
    })
  Console.info("chain:" + (await chained).toString() + ":" + order)

  let recovered = Promise.reject(new Error("recover"))
    .catch((error: Error) => "caught:" + error.message)
    .finally(() => {
      order = order + "catchFinally;"
    })
  Console.info("catch:" + (await recovered) + ":" + order)

  let finallyReject = ""
  try {
    await Promise.reject(new Error("original")).finally(() =>
      Promise.reject(new Error("cleanup"))
    )
  } catch (error: Error) {
    finallyReject = error.message
  }
  Console.info("finallyReject:" + finallyReject)
}

await main()
"#,
        "omitted:2:12\nexplicit:2:34\nomittedFailure:first\nexplicitFailure:explicit\nallSettled:F:5|R:bad|F:7\nallSettledPlain:F:8|F:9\nempty:0:0\nanyEmpty:Error:All promises were rejected\nwithResolvers:11\nwithResolversReject:rejected\nchain:6:then;finally;\ncatch:caught:recover:then;finally;catchFinally;\nfinallyReject:cleanup\n",
    );
}

#[test]
fn parity_std_async_1_15_7_abort_signal() {
    assert_parity(
        "std-async-abort-1-15-7",
        r#"import { Console } from "std/process"
import { AbortController, AbortSignal, Promise, Timer } from "std/async"
import { Error } from "std"
import type { Array } from "std/collections"
import type { Optional } from "std/types"

function reasonText(reason: Optional<Error>): String {
  if (reason === undefined) return "none"
  return reason.message
}

async function main(): Promise<void> {
  let controller = new AbortController()
  let order: Array<String> = []
  let first = controller.signal.onAbort((reason) => {
    order.push("first:" + reasonText(reason))
  })
  let second = controller.signal.onAbort(() => {
    order.push("second")
  })
  let third = controller.signal.onAbort(() => {
    order.push("third")
  })
  first.dispose()
  first.dispose()
  controller.abort(new Error("stop"))
  controller.abort(new Error("again"))
  controller.dispose()
  second.dispose()
  third.dispose()
  Console.info("order:" + order.join(","))
  Console.info("state:" + controller.signal.aborted.toString() + ":" + reasonText(controller.signal.reason))

  let late = ""
  controller.signal.onAbort((reason) => {
    late = "late:" + reasonText(reason)
  })
  Console.info("late:" + late)

  let waited = await controller.signal.waitAborted()
  Console.info("wait:" + reasonText(waited))

  let staticWith = AbortSignal.abort(new Error("already"))
  let staticWithout = AbortSignal.abort()
  let immediate = ""
  staticWith.onAbort((reason) => {
    immediate = reasonText(reason)
  })
  Console.info("static:" + staticWith.aborted.toString() + ":" + immediate + ":" +
      staticWithout.aborted.toString() + ":" + reasonText(staticWithout.reason))
  Console.info("staticWait:" + reasonText(await staticWithout.waitAborted()))

  let live = new AbortController()
  let livePromise = live.signal.waitAborted()
  let notified = ""
  live.signal.onAbort((reason) => {
    notified = reasonText(reason)
  })
  live.abort(new Error("later"))
  Console.info("live:" + reasonText(await livePromise) + ":" + notified)

  let timed = AbortSignal.timeout(2)
  Console.info("timeoutInitial:" + timed.aborted.toString())
  let timedReason = await timed.waitAborted()
  Console.info("timeout:" + timed.aborted.toString() + ":" + reasonText(timedReason))

  let firstCtrl = new AbortController()
  let secondCtrl = new AbortController()
  let combined = AbortSignal.any([firstCtrl.signal, secondCtrl.signal])
  let combinedSeen = ""
  combined.onAbort((reason) => {
    combinedSeen = reasonText(reason)
  })
  secondCtrl.abort(new Error("second"))
  firstCtrl.abort(new Error("first"))
  Console.info("any:" + combined.aborted.toString() + ":" + reasonText(combined.reason) + ":" + combinedSeen)

  let preCombined = AbortSignal.any([AbortSignal.abort(new Error("pre")), firstCtrl.signal])
  Console.info("anyPre:" + preCombined.aborted.toString() + ":" + reasonText(preCombined.reason))

  let empty: Array<AbortSignal> = []
  let none = AbortSignal.any(empty)
  let winner = await Promise.race([
    none.waitAborted().then(() => "aborted"),
    Timer.sleep(2).then(() => "pending"),
  ])
  Console.info("anyEmpty:" + none.aborted.toString() + ":" + winner)

  let scopedSignal: AbortSignal = AbortSignal.abort()
  {
    using scopedController = new AbortController()
    scopedSignal = scopedController.signal
    Console.info("usingInitial:" + scopedController.signal.aborted.toString())
  }
  Console.info("usingDisposed:" + scopedSignal.aborted.toString() + ":" + reasonText(scopedSignal.reason))
}

await main()
"#,
        "order:second,third\nstate:true:stop\nlate:late:stop\nwait:stop\nstatic:true:already:true:none\nstaticWait:none\nlive:later:later\ntimeoutInitial:false\ntimeout:true:The operation was aborted due to timeout\nany:true:second:second\nanyPre:true:pre\nanyEmpty:false:pending\nusingInitial:false\nusingDisposed:true:none\n",
    );
}

#[test]
fn parity_std_async_1_15_7_timer() {
    assert_parity(
        "std-async-timer-1-15-7",
        r#"import { Console } from "std/process"
import { Promise, AbortController, AbortSignal, Timer } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  await Timer.sleep(1)
  Console.info("sleep")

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
  let fallbackWait = Timer.sleep(50, withoutReason.signal)
  withoutReason.abort()
  let fallback = ""
  try {
    await fallbackWait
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

  let fired = 0
  let timer = Timer.timeout(2, () => { fired += 1 })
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

  let value = await Timer.timeout(1000, Promise.resolve(7))
  Console.info("taskValue:" + value.toString())

  let taskError = ""
  try {
    await Timer.timeout(1000, Promise.reject(new Error("task")))
  } catch (error: Error) {
    taskError = error.message
  }
  Console.info("taskError:" + taskError)

  let pending = Promise.withResolvers<Int>()
  let timeoutMessage = ""
  try {
    await Timer.timeout(2, pending.promise)
  } catch (error: Error) {
    timeoutMessage = error.message
  }
  Console.info("taskTimeout:" + timeoutMessage)

  let ticks = ""
  for await (const tick of Timer.interval(1)) {
    ticks += tick.toString()
    if (tick === 2) break
  }
  Console.info("interval:" + ticks)
  Console.info("intervalDone")

  let intervalController = new AbortController()
  let intervalTicks = ""
  let intervalMessage = ""
  try {
    for await (const tick of Timer.interval(1, intervalController.signal)) {
      intervalTicks += tick.toString()
      if (tick === 1) intervalController.abort(new Error("stopped"))
    }
  } catch (error: Error) {
    intervalMessage = error.message
  }
  Console.info("intervalSignal:" + intervalTicks + ":" + intervalMessage)

  let intervalPre = ""
  try {
    for await (const tick of Timer.interval(1, AbortSignal.abort())) {
      intervalPre = "yielded"
    }
  } catch (error: Error) {
    intervalPre = error.message
  }
  Console.info("intervalPre:" + intervalPre)

  let intervalWithoutReason = new AbortController()
  let intervalFallback = ""
  try {
    for await (const tick of Timer.interval(1, intervalWithoutReason.signal)) {
      intervalWithoutReason.abort()
    }
  } catch (error: Error) {
    intervalFallback = error.message
  }
  Console.info("intervalFallback:" + intervalFallback)
}

await main()
"#,
        "sleep\ncancel:cancel sleep\nfallback:Aborted\npre:pre\nactive:true\nfired:1:false\nresetActive:true\nresetFired:2:false\nreuseDelay:true\ndisposed:false\nreactivated:true\nreactivatedFired:3:false\nscopedActive:true\nscopedFired:false\ntaskValue:7\ntaskError:task\ntaskTimeout:Operation timed out\ninterval:012\nintervalDone\nintervalSignal:01:stopped\nintervalPre:Aborted\nintervalFallback:Aborted\n",
    );
}

#[test]
fn parity_try_catch_finally_with_typed_clauses_and_guards() {
    assert_parity(
        "try-catch",
        r#"import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

class NetError extends Error {
  constructor(message: String, public code: Int) {
    super(message)
  }
}

class AuthError extends Error {
  constructor(message: String) {
    super(message)
  }
}

async function fetchUrl(kind: Int): Promise<String, Error> {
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

async function runCase(kind: Int): Promise<String> {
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
fn parity_rtti_instanceof_union_intersection_and_checked_cast() {
    assert_parity(
        "rtti",
        r#"import { Console } from "std/process"

class Box<T> {
  constructor(public value: T) {}
}

interface Runner {
  run(): String
}

class Animal {
  kind(): String {
    return "animal"
  }
}

class Dog extends Animal implements Runner {
  constructor(public name: String) {
    super()
  }
  run(): String {
    return this.name + " runs"
  }
}

class Rock {}

let d: unknown = new Dog("Rex")
let r: unknown = new Rock()
Console.info((d instanceof Runner).toString() + " " +
  (d instanceof Animal).toString() + " " +
  (d instanceof Dog).toString() + " " +
  (r instanceof Runner).toString())

let bn = new Box<Int>(1)
let bs = new Box<String>("hi")
Console.info((bn instanceof Box<Int>).toString() + " " + (bn instanceof Box<String>).toString())
Console.info((bs instanceof Box<String>).toString() + " " + (bs instanceof Box<Int>).toString())

Console.info((d instanceof (Animal & Runner)).toString() + " " +
  (d instanceof (Animal | Rock)).toString())
Console.info((r instanceof (Animal | Runner)).toString() + " " +
  (r instanceof (Animal & Runner)).toString())

let checked = d as (Animal & Runner)
Console.info((checked instanceof Animal).toString() + " " +
  (checked instanceof Runner).toString())
"#,
        "true true true false\ntrue false\ntrue false\ntrue true\nfalse false\ntrue true\n",
    );
}

#[test]
fn parity_operator_overloading_protocols() {
    assert_parity(
        "operators",
        r#"import { Console } from "std/process"
import { Ordering } from "std/operator"
import type { Addition, Equatable, Comparable, Negation } from "std/operator"

class Vec implements Addition<Vec, Vec>, Equatable<Vec>, Comparable<Vec>, Negation<Vec> {
  constructor(public x: Int, public y: Int) {}
  add(other: Vec): Vec {
    return new Vec(this.x + other.x, this.y + other.y)
  }
  equals(other: Vec): Boolean {
    return this.x == other.x && this.y == other.y
  }
  compareTo(other: Vec): Ordering {
    if (this.x < other.x) {
      return Ordering.Less
    }
    if (this.x > other.x) {
      return Ordering.Greater
    }
    return Ordering.Equal
  }
  negate(): Vec {
    return new Vec(-this.x, -this.y)
  }
}

let a = new Vec(1, 2)
let b = new Vec(3, 4)
let sum = a + b
let neg = -a
Console.info(sum.x.toString() + " " + sum.y.toString())
Console.info(neg.x.toString() + " " + neg.y.toString())
if (a != b) { Console.info("neq") }
if (new Vec(1, 2) == new Vec(1, 2)) { Console.info("eq") }
if (new Vec(1, 0) < new Vec(2, 0)) { Console.info("lt") }
if (new Vec(3, 0) > new Vec(2, 0)) { Console.info("gt") }
if (new Vec(1, 0) <= new Vec(1, 0)) { Console.info("le") }
Console.info(Ordering.Less.toString() + " " +
  Ordering.Equal.toString() + " " +
  Ordering.Greater.toString())
"#,
        "4 6\n-1 -2\nneq\neq\nlt\ngt\nle\n0 1 2\n",
    );
}

#[test]
fn parity_trap_failed_checked_as_cast() {
    assert_trap_parity(
        "trap-as-cast",
        r#"import { Console } from "std/process"

class A {
  a(): Int {
    return 1
  }
}

class B {
  b(): Int {
    return 2
  }
}

function toB(x: A): B {
  return x as B
}

Console.info(toB(new A()).b())
Console.info("unreachable")
"#,
    );
}

#[test]
fn parity_trap_failed_intersection_as_cast() {
    assert_trap_parity(
        "trap-intersection-cast",
        r#"import { Console } from "std/process"

interface Runner {
  run(): String
}

class Rock {}

let r: unknown = new Rock()
let checked = r as (Runner & Rock)
Console.info("unreachable")
"#,
    );
}

#[test]
fn parity_trap_out_of_bounds_array_index() {
    assert_trap_parity(
        "trap-index",
        r#"import { Console } from "std/process"

let arr = [1, 2, 3]
let i = 5
Console.info(arr[i])
Console.info("unreachable")
"#,
    );
}

#[test]
fn parity_multi_file_project_imports_reexports_inheritance_and_enums() {
    assert_project_parity(
        "multi-file-main",
        &[
            (
                "math.tsp",
                r#"export let counter = 10

export function add(a: Int, b: Int): Int {
  return a + b
}

export function bump(delta: Int): Int {
  counter += delta
  return counter
}

export function current(): Int {
  return counter
}

export default function triple(n: Int): Int {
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
  Some(value: Int),
  None(),
}

export class Point {
  constructor(public x: Int, public y: Int) {}

  sum(): Int {
    return this.x + this.y
  }
}

export default 42
"#,
            ),
            (
                "barrel.tsp",
                r#"export { add as plus, bump, current } from "./math"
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
import { plus, bump, current, Point, Color, Opt, MathNS } from "./barrel"

class Point3D extends Point {
  constructor(x: Int, y: Int, public z: Int) {
    super(x, y)
  }

  override sum(): Int {
    return super.sum() + this.z
  }
}

Console.info(plus(3, 4).toString() + " " + triple(5).toString() + " " + answer.toString())
Console.info(current().toString() + " " + bump(7).toString() + " " + current().toString())
Console.info(MathNS.add(10, 20).toString() + " " + Barrel.Color.Blue.toString())

let p = new Point3D(1, 2, 3)
Console.info(p.sum().toString() + " " +
  (p instanceof Point).toString() + " " +
  (p instanceof Point3D).toString())

let o = Opt.Some(99)
let v = match (o) {
  Opt.Some(n) => n + 1,
  Opt.None() => 0,
}
Console.info(v.toString() + " " + Color.Green.toString())
"#,
            ),
        ],
        "main.tsp",
        "7 15 42\n10 17 17\n30 3\n6 true true\n100 2\n",
    );
}

#[test]
fn parity_multi_file_project_nested_directories_and_namespaces() {
    assert_project_parity(
        "multi-file-nested",
        &[
            (
                "shared/value.tsp",
                r#"export const base = 7

export function twice(n: Int): Int {
  return n * 2
}
"#,
            ),
            (
                "shared/lib.tsp",
                r#"export { base as renamed } from "./value"
export * from "./value"
export const offset = 3
"#,
            ),
            (
                "features/shapes/index.tsp",
                r#"export enum Shape {
  Circle = 1,
  Square = 2,
}

export class Box {
  constructor(public value: Int) {}

  doubled(): Int {
    return this.value * 2
  }
}
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import { renamed, base, twice, offset } from "./shared/lib"
import { Shape, Box } from "./features/shapes"

let box = new Box(renamed + offset)
Console.info(box.doubled().toString() + " " + twice(base).toString())
Console.info(match (Shape.Square) {
  Shape.Circle => "circle",
  Shape.Square => "square",
})
Console.info(box instanceof Box)
"#,
            ),
        ],
        "main.tsp",
        "20 14\nsquare\ntrue\n",
    );
}

#[test]
fn parity_cli_build_and_run_both_backends() {
    let root = unique_stem("cli");
    fs::create_dir_all(&root).expect("create CLI project");
    let source = r#"import { Console } from "std/process"

Console.info("hello from tsp")
Console.info((20 + 22).toString())
Console.info((3 < 4).toString())
"#;
    fs::write(root.join("main.tsp"), source).expect("write CLI entry");
    let expected = "hello from tsp\n42\ntrue\n";
    let mut js_stdout = None;
    let mut native_stdout = None;

    let build_js = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(&root)
        .args(["build", "main.tsp", "--emit", "js", "-o", "main.mjs"])
        .output()
        .expect("run tsp build --emit js");
    assert!(
        build_js.status.success(),
        "tsp build --emit js failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_js.stdout),
        String::from_utf8_lossy(&build_js.stderr)
    );
    if let Some(output) = run_node_script(&root.join("main.mjs")) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "CLI JS output exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        assert_eq!(stdout, expected, "CLI JS stdout mismatch");
        js_stdout = Some(stdout);
    }

    let compiler = native_compiler();
    let compiler_ready = match Command::new(&compiler)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) => status.success(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NATIVE_CLANG").is_some() {
                panic!("TSP_REQUIRE_NATIVE_CLANG is set but clang was not found: {error}");
            }
            eprintln!("skipping native CLI assertion: clang was not found");
            false
        }
        Err(error) => panic!("failed to probe clang: {error}"),
    };
    if compiler_ready {
        let build_native = Command::new(env!("CARGO_BIN_EXE_tsp"))
            .current_dir(&root)
            .args(["build", "main.tsp", "--emit", "native", "-o", "main-bin"])
            .output()
            .expect("run tsp build --emit native");
        assert!(
            build_native.status.success(),
            "tsp build --emit native failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&build_native.stdout),
            String::from_utf8_lossy(&build_native.stderr)
        );
        let child = Command::new(root.join("main-bin"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run CLI native binary");
        let output = wait_with_timeout(child, "CLI native binary");
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "CLI native output exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        assert_eq!(stdout, expected, "CLI native stdout mismatch");
        native_stdout = Some(stdout);
    }

    let _ = fs::remove_dir_all(&root);

    if let (Some(js), Some(native)) = (js_stdout, native_stdout) {
        assert_eq!(js, native, "CLI JavaScript and native stdout diverged");
    }
}

#[test]
fn parity_stdlib_string_methods_and_conversion() {
    assert_parity(
        "stdlib-string",
        r#"import { Console } from "std/process"

let s = "  Hello World  "
Console.info(s.trim())
Console.info(String("[" + "  hi  ".trimStart() + "]") + " " + String("[" + "  hi  ".trimEnd() + "]"))
Console.info(String("hello".length) + " " + String("hello".charAt(1)) + " " + String("hello".charCodeAt(0)) + " " + String("hello".at(-1)))
Console.info(String("hello".indexOf("l")) + " " + String("hello".lastIndexOf("l")))
Console.info(String("hello".includes("ell")) + " " + String("hello".startsWith("he")) + " " + String("hello".endsWith("lo")))
Console.info(String("hello".slice(1, 4)) + " " + String("hello".slice(-2)) + " " + String("hello".substring(1, 3)))
Console.info(String("AbC".toLowerCase()) + " " + String("AbC".toUpperCase()))
Console.info("ab".repeat(3))
Console.info(String("42".padStart(5, "0")) + " " + String("ab".padEnd(4, "*")))
let parts = "a,b,c".split(",")
Console.info(String(parts.length) + " " + String(parts.join("|")))
Console.info("hello world".replace("o", "0"))
Console.info("hello world".replaceAll("o", "0"))
Console.info("ab".concat("!", "?"))
Console.info(String((42).toString()) + " " + String((3.5).toString()) + " " + String(true.toString()) + " " + String("null") + " " + String("undefined"))
Console.info(String("abc".length) + " " + String("abc".toString()))
"#,
        "Hello World\n[hi  ] [  hi]\n5 e 104 o\n2 3\ntrue true true\nell lo el\nabc ABC\nababab\n00042 ab**\n3 a|b|c\nhell0 world\nhell0 w0rld\nab!?\n42 3.5 true null undefined\n3 abc\n",
    );
}

#[test]
fn parity_stdlib_values_symbol_object_and_error() {
    assert_parity(
        "stdlib-values",
        r#"import { Console } from "std/process"
import { Error } from "std"

Console.info(String(Float.getNaN().isNaN()) + " " + String((0.0).isNaN()) + " " + String((1.5).isFinite()) + " " + String(Float.getPositiveInfinity().isFinite()))
Console.info(String((2.0).isInteger()) + " " + String((2.5).isInteger()))
let parsedInt = await Int.parse("ff", 16)
let parsedFloat = await Float.parse("3.25")
Console.info(String(parsedInt) + " " + String(parsedFloat))
let n: Int = 255
Console.info(String(n.toString(16)) + " " + String(n.toString(2)))
let f: Float = 3.14159
Console.info(f.toFixed(2))
let s1 = Symbol("tag")
let s2 = Symbol("tag")
Console.info(String(s1 == s2) + " " + String(s1 == s1) + " " + String(s1.description))
Console.info(Symbol.iterator == Symbol.iterator)
let e = new Error("boom")
Console.info(String(e.message) + " " + String(e.toString()))
try {
  await Int.parse("not an integer")
  Console.info("unexpected")
} catch (error: Error) {
  Console.info("caught parse error")
}
try {
  await Float.parse("not a float")
  Console.info("unexpected")
} catch (error: Error) {
  Console.info("caught parse error")
}
Console.info(String(Object.is(0.0, -0.0)) + " " + String(Object.is(0.0, 0.0)) + " " + String(Object.is(Float.getNaN(), Float.getNaN())))
"#,
        "true false true false\ntrue false\n255 3.25\nff 11111111\n3.14\nfalse true tag\ntrue\nboom Error: boom\ncaught parse error\ncaught parse error\nfalse true true\n",
    );
}

#[test]
fn parity_stdlib_array_methods_and_static_helpers() {
    assert_parity(
        "stdlib-array",
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.info(String(a.length) + " " + String(a.at(-1)))
Console.info(String(a.firstIndexOf(3)) + " " + String(a.lastIndexOf(2)) + " " + String(a.includes(4)) + " " + String(a.includes(9)))
let b = a.slice(1, 3)
Console.info(b.join("-"))
let c = a.concat([5, 6])
Console.info(String(c.length) + " " + String(c.join(",")))
let r = [1, 2, 3].reverse()
Console.info(r.join(","))
let q = [1, 2]
q.push(3)
Console.info(q.join(","))
Console.info(String(q.pop()) + " " + String(q.join(",")))
q.unshift(0)
Console.info(q.join(","))
Console.info(String(q.shift()) + " " + String(q.join(",")))
let nums = [1, 2, 3, 4, 5]
let doubled = nums.map((x: Int) => x * 2)
Console.info(doubled.join(","))
let evens = nums.filter((x: Int) => x % 2 == 0)
Console.info(evens.join(","))
Console.info(nums.reduce((acc: Int, x: Int) => acc + x, 0))
nums.forEach((x: Int) => Console.info("v" + x.toString()))
Console.info(String(nums.findFirst((x: Int) => x > 3)) + " " + String(nums.findFirstIndex((x: Int) => x > 3)))
Console.info(String(nums.some((x: Int) => x == 5)) + " " + String(nums.every((x: Int) => x > 0)))
let nested = [[1, 2], [3, [4]]]
Console.info(nested.flat(2).join(","))
let fm = [1, 2].flatMap((x: Int) => [x, x * 10])
Console.info(fm.join(","))
let sorted = [3, 1, 2].sort((x: Int, y: Int) => x.compareTo(y))
Console.info(sorted.join(","))
Console.info(Array.from([7, 8]).join(","))
"#,
        "4 4\n2 1 true false\n2-3\n6 1,2,3,4,5,6\n3,2,1\n1,2,3\n3 1,2\n0,1,2\n0 1,2\n2,4,6,8,10\n2,4\n15\nv1\nv2\nv3\nv4\nv5\n4 3\ntrue true\n1,2,3,4\n1,10,2,20\n1,2,3\n7,8\n",
    );
}

#[test]
fn parity_stdlib_array_edge_methods_and_negative_from_index() {
    assert_parity(
        "stdlib-array-edges",
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.info(a.copyWithin(1, 2).join(","))
Console.info([1, 2, 3, 4].copyWithin(-2, 0, 2).join(","))
Console.info(String([1, 2, 3, 4].findLast((x: Int) => x < 3)) + " " + String([1, 2, 3, 4].findLastIndex((x: Int) => x < 3)))
Console.info([1, 2, 3].with(-1, 9).join(","))
let orig = [1, 2, 3, 4]
let ts = orig.toSpliced(1, 2, 8, 9)
Console.info(String(orig.join(",")) + " " + String(ts.join(",")))
Console.info([1, 2].concat(3, [4, 5]).join(","))
let d = [1, 2, 3]
Console.info(d.get(1))
d.set(1, 8)
Console.info(d.join(","))
Console.info(String([1, 2, 1].firstIndexOf(1, -1)) + " " + String([1, 2, 1].lastIndexOf(1, -2)) + " " + String([1, 2, 1].includes(2, -1)))
Console.info([1, 2].toString())
Console.info(Array.from([1, 2], (x: Int) => x * 10).join(","))
"#,
        "1,3,4,4\n1,2,1,2\n2 1\n1,2,9\n1,2,3,4 1,8,9,4\n1,2,3,4,5\n2\n1,8,3\n2 0 false\n1,2\n10,20\n",
    );
}

#[test]
fn parity_stdlib_string_well_formed_and_error_fields() {
    assert_parity(
        "stdlib-string-wellformed-error",
        r#"import { Console } from "std/process"

Console.info(String("abc".isWellFormed()) + " " + String("a💡".isWellFormed()) + " " + String("".isWellFormed()))
Console.info("a💡".toWellFormed())
let root = new Error("root")
let e = new Error("outer", root)
Console.info(String(e.message) + " " + String(e.name) + " " + String(e.toString()))
Console.info(String(e.cause == root) + " " + String(e.cause?.message))
e.name = "Custom"
e.message = "changed"
e.cause = undefined
Console.info(String(e.name) + " " + String(e.message) + " " + String(e.toString()) + " " + String(e.cause == undefined))
e.name = ""
Console.info("[" + e.toString() + "]")
e.message = ""
Console.info("[" + e.toString() + "]")
e.name = "Custom"
Console.info(String(e.toString()) + " " + String(new Error().toString()))
"#,
        "true true true\na💡\nouter Error Error: outer\ntrue root\nCustom changed Custom: changed true\n[changed]\n[]\nCustom Error\n",
    );
}

#[test]
fn parity_stdlib_map_and_set() {
    assert_parity(
        "stdlib-map-set",
        r#"import { Console } from "std/process"
import { Map, Set } from "std/collections"

let m = new Map()
m.set("a", 1)
m.set("b", 2)
Console.info(String(m.size) + " " + String(m.has("a")) + " " + String(m.has("c")) + " " + String(m.get("a")))
m.set("a", 9)
Console.info(String(m.get("a")) + " " + String(m.size))
let acc = ""
m.forEach((v: Int, k: String) => {
  acc += k + "=" + v.toString() + ";"
})
Console.info(acc)
Console.info(String(m.delete("a")) + " " + String(m.has("a")) + " " + String(m.size))
m.clear()
Console.info(m.size)
let s = new Set()
s.add(1)
s.add(2)
s.add(2)
Console.info(String(s.size) + " " + String(s.has(1)) + " " + String(s.has(3)))
let sum = 0
s.forEach((v: Int) => {
  sum += v
})
Console.info(sum)
Console.info(String(s.delete(1)) + " " + String(s.size))
s.clear()
Console.info(s.size)
"#,
        "2 true false 1\n9 2\na=9;b=2;\ntrue false 1\n0\n2 true false\n3\ntrue 1\n0\n",
    );
}

#[test]
fn parity_project_parent_relative_imports_and_live_reexports() {
    assert_project_parity(
        "parent-live-reexports",
        &[
            (
                "shared/a.tsp",
                r#"export let counter = 10
export const base = 7
export function bump(delta: Int): Int {
  counter += delta
  return counter
}
export function twice(n: Int): Int {
  return n * 2
}
"#,
            ),
            (
                "barrel.tsp",
                r#"export { counter, bump, base, twice } from "./shared/a"
"#,
            ),
            (
                "star.tsp",
                r#"export * from "./shared/a"
"#,
            ),
            (
                "app/main.tsp",
                r#"import { Console } from "std/process"
import { counter, bump, base, twice } from "../barrel"
import { counter as wildcardCounter, bump as wildcardBump } from "../star"

Console.info(String(counter) + " " + String(base) + " " + String(twice(base)))
bump(7)
Console.info(counter)
Console.info(wildcardCounter)
wildcardBump(3)
Console.info(wildcardCounter)
"#,
            ),
        ],
        "app/main.tsp",
        "10 7 14\n17\n17\n20\n",
    );
}

#[test]
fn parity_merged_namespaces_referencing_earlier_members() {
    assert_parity(
        "merged-namespaces",
        r#"import { Console } from "std/process"

namespace Counter {
  export let value = 0
}
namespace Counter {
  export function reset() {
    value = 0
  }
  export function bump(step: Int): Int {
    value += step
    return value
  }
}
Counter.value = 10
Console.info(Counter.bump(7))
Counter.reset()
Console.info(Counter.value)
"#,
        "17\n0\n",
    );
}

#[test]
fn parity_match_type_patterns_and_interface_dispatch() {
    assert_parity(
        "match-type-patterns",
        r#"import { Console } from "std/process"

interface Named {
  name(): String
}

class Dog implements Named {
  constructor(public label: String) {}
  name(): String { return this.label }
}

class Cat implements Named {
  constructor(public label: String) {}
  greet(): String { return "hi" }
  name(): String { return this.label }
}

let n = 7
let s = "hi"
Console.info(match (n) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  (x: Int) => "number",
  _ => "other",
})
Console.info(match (s) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  "hi" => "string",
  _ => "other",
})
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
        "number\nstring\nRex\nMia\n",
    );
}

#[test]
fn parity_overloaded_equality_locals_and_generator_completion() {
    assert_parity(
        "equality-generator-done",
        r#"import { Console } from "std/process"
import type { Equatable } from "std/operator"
import { IteratorResult } from "std/collections"

class Box implements Equatable<Box> {
  constructor(public value: Int) {}
  equals(other: Box): Boolean { return this.value == other.value }
}

let a = new Box(1)
let b = new Box(2)
let c = new Box(1)
let same = a == c
let diff = a != b
let neq = a != c
Console.info(String(same) + " " + String(same.toString()) + " " + String(diff) + " " + String(diff.toString()) + " " + String(neq) + " " + String(neq.toString()))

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
        "true true true true false false\ny1\nd3\ndundefined\ndundefined\n",
    );
}

#[test]
fn parity_macro_returning_export_on_exported_declaration() {
    assert_project_parity(
        "macro-export-replace",
        &[
            (
                "helper.tsp",
                r#"import type { FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

macro Replace(_node: FunctionDeclaration) {
  return quote {
    export function greet(text: String) {
      Console.info("replaced:" + text)
    }
  }
}

@Replace
export function greet(text: String) {
  Console.info("original:" + text)
}
"#,
            ),
            (
                "main.tsp",
                r#"import { greet } from "./helper"

greet("ok")
"#,
            ),
        ],
        "main.tsp",
        "replaced:ok\n",
    );
}

/// A single file that mixes the compile-time standard library (`std/ast`,
/// `std/types`) with runtime code: the macro context, diagnostics, AST
/// factories, `quote`, in-place mutation, declaration removal and an async
/// macro must behave identically on the JavaScript and the native backend.
#[test]
fn parity_single_file_macros_and_std_ast() {
    let source = r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import type { Optional } from "std/types"
import { Console } from "std/process"

export macro Trace(target: FunctionDeclaration): void {
  const context = useMacroContext()
  const identifier = Identifier.create("v", true)
  for (let i: Int = 0; i < 3; i++) {
    if (i >= 0) {
      context.report(Diagnostic.create("macro info", DiagnosticSeverity.Info))
    }
  }
  target.getBody().statements.push(quote { Console.info("injected"); })
}

export macro Remove(target: FunctionDeclaration): FunctionDeclaration[] {
  return []
}

export async macro TraceAsync(target: FunctionDeclaration): Promise<void> {
  const context = useMacroContext()
  const resolved = await Promise.resolve("async")
  context.report(Diagnostic.create("macro info " + resolved, DiagnosticSeverity.Info))
}

export function optional(value: Optional<Int>): String {
  return "optional"
}

@Trace
export function traced(): void {
  Console.info("traced body")
}

@Remove
export function removed(): void {
  Console.info("removed body")
}

@TraceAsync
export function tracedAsync(): void {
  Console.info("traced async body")
}

traced()
tracedAsync()
"#;
    let javascript = emit_javascript("macro-std-ast-single-file", source);
    let llvm_ir = emit_llvm("macro-std-ast-single-file", source);

    for erased in [
        "std/ast",
        "std/types",
        "useMacroContext",
        "DiagnosticSeverity",
        "Identifier",
        "Optional",
    ] {
        assert!(
            !javascript.contains(erased),
            "{erased} should have been erased from the JavaScript module:\n{javascript}"
        );
    }
    for erased in [
        "std/ast",
        "std/types",
        "useMacroContext",
        "DiagnosticSeverity",
    ] {
        assert!(
            !llvm_ir.contains(erased),
            "{erased} should have been erased from the native module:\n{llvm_ir}"
        );
    }

    assert_outputs(
        "macro-std-ast-single-file",
        &javascript,
        &llvm_ir,
        "traced body\ninjected\ntraced async body\n",
    );
}

/// A macro that only lives in another module must expand on both backends and
/// must not turn its module into a runtime initialisation.
#[test]
fn parity_cross_module_macros_and_std_ast() {
    let (javascript, llvm_ir) = emit_project_outputs(
        "macro-std-ast-cross-module",
        &[
            (
                "macros.tsp",
                r#"import { useMacroContext, Identifier, Diagnostic, DiagnosticSeverity, type FunctionDeclaration } from "std/ast"
import type { Optional } from "std/types"

export macro InjectLog(target: FunctionDeclaration): void {
  const context = useMacroContext()
  const identifier = Identifier.create("v", true)
  for (let i: Int = 0; i < 3; i++) {
    if (i >= 0) {
      context.report(Diagnostic.create("macro info", DiagnosticSeverity.Info))
    }
  }
  target.getBody().statements.push(quote { Console.info("injected"); })
}
"#,
            ),
            (
                "main.tsp",
                r#"import { InjectLog } from "./macros"
import { Console } from "std/process"

@InjectLog
export function run(): void {
  Console.info("cross module body")
}

run()
"#,
            ),
        ],
        "main.tsp",
    );

    for erased in [
        "macros",
        "InjectLog",
        "std/ast",
        "std/types",
        "useMacroContext",
    ] {
        assert!(
            !javascript.contains(erased),
            "{erased} should have been erased from the JavaScript module:\n{javascript}"
        );
    }
    for erased in [
        "macros",
        "InjectLog",
        "std/ast",
        "std/types",
        "useMacroContext",
        "$m0",
    ] {
        assert!(
            !llvm_ir.contains(erased),
            "{erased} should have been erased from the native module:\n{llvm_ir}"
        );
    }

    // The macro module only holds compile-time declarations, so it must never
    // become a runtime module that the program initialises.
    let module_ids = runtime_module_ids(&javascript);
    assert_eq!(
        module_ids.len(),
        1,
        "the compile-time only macro module must not be initialised at runtime:\n{javascript}"
    );
    assert!(
        !llvm_ir.contains("$m0"),
        "the compile-time only macro module must not be initialised at runtime:\n{llvm_ir}"
    );

    assert_outputs(
        "macro-std-ast-cross-module",
        &javascript,
        &llvm_ir,
        "cross module body\ninjected\n",
    );
}

/// Tree shaking must behave identically on the JavaScript and the native
/// backend. A single file mixes dead code that has to disappear (an unused
/// function, a dead class, a pure constant, an unmatched overload and a dead
/// private method on a live class) with code that has to survive (a live
/// function, the matched overload, `Console.info` and a trap-prone read whose
/// result is unused but whose bounds check must still run).
#[test]
fn parity_single_file_tree_shaking_prunes_dead_code_and_keeps_side_effects_and_traps() {
    let source = r#"import { Console } from "std/process"

function deadShakenFunction(): Int { return 1 }

class DeadShakenClass {
  deadShakenMember(): void {}
}

const deadShakenConstant: Int = 7

function pickOverload(value: Int): Int { return value }
function pickOverload(value: String): String { return "unused-overload-marker" }

class LiveShakenClass {
  private deadShakenPrivate(): void {}
  liveShakenMethod(): Int { return 3 }
}

const items: Int[] = [10, 20, 30]

function trapProneRead(values: Int[]): Int {
  return values[0]
}

trapProneRead(items)

function liveShakenFunction(): Int {
  let live = new LiveShakenClass()
  return pickOverload(1) + live.liveShakenMethod()
}

Console.info(items[0].toString())
Console.info(liveShakenFunction().toString())
"#;

    let javascript = emit_javascript("tree-shake-single-file", source);
    let llvm_ir = emit_llvm("tree-shake-single-file", source);

    let dead_names = [
        // dead function
        "deadShakenFunction",
        // dead class and its member
        "DeadShakenClass",
        "deadShakenMember",
        // pure dead constant
        "deadShakenConstant",
        // unmatched `String` overload (its literal only exists in that overload)
        "unused-overload-marker",
        // dead private method on a class that is otherwise live
        "deadShakenPrivate",
    ];
    for dead in dead_names {
        assert!(
            !javascript.contains(dead),
            "{dead} should have been tree-shaken out of the JavaScript module:\n{javascript}"
        );
        assert!(
            !llvm_ir.contains(dead),
            "{dead} should have been tree-shaken out of the native module:\n{llvm_ir}"
        );
    }

    // Positive control: the live declarations, the matched overload and the
    // trap-prone read must not be pruned on either backend.
    let kept_names = [
        "liveShakenFunction",
        "pickOverload",
        "LiveShakenClass",
        "liveShakenMethod",
        "trapProneRead",
    ];
    for kept in kept_names {
        assert!(
            javascript.contains(kept),
            "{kept} should have been kept in the JavaScript module:\n{javascript}"
        );
        assert!(
            llvm_ir.contains(kept),
            "{kept} should have been kept in the native module:\n{llvm_ir}"
        );
    }

    // `items[0]` is read with a valid index, so the retained trap-prone read
    // succeeds and both backends print the same values.
    assert_outputs("tree-shake-single-file", &javascript, &llvm_ir, "10\n4\n");
}

/// A multi-file project whose entry imports a pure dead module, a partially
/// used module and a side-effect-only module. Both backends must drop the pure
/// dead module and every unused export while keeping the side-effect import's
/// initialisation before the entry's own output.
#[test]
fn parity_multi_file_tree_shaking_drops_pure_dead_modules_and_keeps_side_effect_imports() {
    let (javascript, llvm_ir) = emit_project_outputs(
        "tree-shake-multi-file",
        &[
            (
                "dead.tsp",
                r#"export function deadModuleFunction(): Int { return 1 }
export class DeadModuleClass {}
"#,
            ),
            (
                "math.tsp",
                r#"export function usedAdd(a: Int, b: Int): Int { return a + b }
export function unusedSub(a: Int, b: Int): Int { return a - b }
"#,
            ),
            (
                "init.tsp",
                r#"import { Console } from "std/process"

Console.info("init ran")

export function unusedInitHelper(): Int { return 1 }
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import "./dead"
import { usedAdd } from "./math"
import "./init"

Console.info(usedAdd(20, 22).toString())
"#,
            ),
        ],
        "main.tsp",
    );

    let dropped_names = [
        // the pure dead module itself and its declarations
        "dead.tsp",
        "deadModuleFunction",
        "DeadModuleClass",
        // the unused export of the partially imported module
        "unusedSub",
        // the unused export of the side-effect module
        "unusedInitHelper",
    ];
    for dropped in dropped_names {
        assert!(
            !javascript.contains(dropped),
            "{dropped} should have been tree-shaken out of the JavaScript project:\n{javascript}"
        );
        assert!(
            !llvm_ir.contains(dropped),
            "{dropped} should have been tree-shaken out of the native project:\n{llvm_ir}"
        );
    }

    for kept in ["usedAdd", "init ran"] {
        assert!(
            javascript.contains(kept),
            "{kept} should have been kept in the JavaScript project:\n{javascript}"
        );
        assert!(
            llvm_ir.contains(kept),
            "{kept} should have been kept in the native project:\n{llvm_ir}"
        );
    }

    // The side-effect module must run before the entry prints its result.
    assert_outputs(
        "tree-shake-multi-file",
        &javascript,
        &llvm_ir,
        "init ran\n42\n",
    );
}

#[test]
fn parity_std_collections_1_15_6_array_map_set() {
    assert_parity(
        "collections-1-15-6-array-map-set",
        r#"import { Console } from "std/process"
import { Map, Set } from "std/collections"
import type { Comparable, Equatable, Ordering } from "std/operator"
import { Promise } from "std/async"
import { Error } from "std"

class Token implements Equatable<Token> {
  constructor(public id: Int) {}
  equals(other: Token): Boolean { return this.id == other.id }
}

class Ranked implements Comparable<Ranked> {
  constructor(public rank: Int) {}
  compareTo(other: Ranked): Ordering { return this.rank.compareTo(other.rank) }
}

function rankOf(item: Ranked): Int {
  return item.rank
}

async function main(): Promise<void, Error> {
  let search = [1, 2, 3, 2]
  Console.info(String(search.firstIndexOf(2)) + " " + String(search.firstIndexOf(2, 2)) + " " + String(search.lastIndexOf(2)) + " " + String(search.lastIndexOf(2, 2)) + " " + String(search.includes(3)) + " " + String(search.includes(9)))

  let nan: Float = Float.getNaN()
  Console.info(String([nan, 1.0].includes(nan)) + " " + String([nan, 1.0].firstIndexOf(nan)) + " " + String([1.0, 2.0].includes(nan)))

  let tokens: Array<Token> = [new Token(1), new Token(2), new Token(1)]
  Console.info(String(tokens.firstIndexOf(new Token(1))) + " " + String(tokens.lastIndexOf(new Token(1))) + " " + String(tokens.includes(new Token(2))))

  let data = [1, 2, 3, 4]
  Console.info(String(data.findFirst((v: Int, i: Int) => v + i > 4)) + " " + String(data.findFirstIndex((v: Int, i: Int) => v + i > 4)) + " " + String(data.findLast((v: Int, i: Int) => v + i > 4)) + " " + String(data.findLastIndex((v: Int, i: Int) => v + i > 4)))

  let nested = [[1, [2, 3]], [4]]
  Console.info(String(nested.flat().join(",")) + " " + String(nested.flat(0).length) + " " + String(nested.flat(1).length) + " " + String(nested.flat(2).join(",")))

  let numbers = [10, 2, 1]
  Console.info(numbers.sort().join(","))
  let ranked: Array<Ranked> = [new Ranked(3), new Ranked(1), new Ranked(2)]
  ranked.sort()
  Console.info(ranked.map((r: Ranked) => rankOf(r)).join(","))
  let asc = [3, 1, 2].toSorted((l: Int, r: Int) => l.compareTo(r))
  let desc = [1, 3, 2].toSorted((l: Int, r: Int) => r.compareTo(l))
  Console.info(String(asc.join(",")) + " " + String(desc.join(",")))
  let inPlace = [3, 1, 2]
  inPlace.sort((l: Int, r: Int) => l.compareTo(r))
  Console.info(inPlace.join(","))

  let original = [1, 2]
  let cloned = original.clone()
  cloned.push(3)
  Console.info(String(original.join(",")) + " " + String(cloned.join(",")))

  let chain = [1, 2, 3, 4]
  let ret = chain.fill(0, 1, 3).copyWithin(0, 2).reverse()
  ret.push(9)
  Console.info(String(chain.join(",")) + " " + String(ret === chain))

  let m = new Map<String, Int>()
  m.set("a", 1).set("b", 2)
  let mc = m.clone()
  mc.set("c", 3)
  mc.delete("a")
  Console.info(String(m.size) + " " + String(m.has("a")) + " " + String(m.has("c")) + " " + String(mc.size) + " " + String(mc.get("b")) + " " + String(mc.has("a")) + " " + String(mc.has("c")))
  Console.info(String(m.getOrInsert("a", 9)) + " " + String(m.getOrInsert("d", 4)) + " " + String(m.size))
  let calls = 0
  let computed = m.getOrInsertComputed("a", (k: String) => {
    calls += 1
    return 99
  })
  let computedNew = m.getOrInsertComputed("e", (k: String) => {
    calls += 1
    return 5
  })
  Console.info(String(computed) + " " + String(computedNew) + " " + String(calls) + " " + String(m.size))
  let grouped = Map.groupBy([1, 2, 3, 4], (v: Int, i: Int) => v % 2)
  let odds: Array<Int> = grouped.get(1) ?? []
  let evens: Array<Int> = grouped.get(0) ?? []
  Console.info(String(grouped.size) + " " + String(odds.join(",")) + " " + String(evens.join(",")))
  let mapLog = ""
  m.forEach((v: Int, k: String, source: Map<String, Int>) => {
    mapLog += k + "=" + v.toString() + ":" + (source === m).toString() + ";"
  })
  Console.info(mapLog)
  Console.info(m.keys().map((k: String, i: Int) => k + i.toString()).toArray().join(","))
  Console.info(m.values().filter((v: Int) => v > 1).toArray().join(","))
  let mEntries = m.entries().toArray()
  Console.info(String(mEntries[0][0]) + " " + String(mEntries[0][1]) + " " + String(mEntries.length))

  let s = new Set<Int>([1, 2, 3])
  let sc = s.clone()
  sc.add(4)
  sc.delete(1)
  Console.info(String(s.size) + " " + String(s.has(1)) + " " + String(s.has(4)) + " " + String(sc.size) + " " + String(sc.has(1)) + " " + String(sc.has(4)))
  let other = new Set<Int>([2, 3, 4])
  Console.info(s.union(other).values().toArray().join(","))
  Console.info(s.intersection(other).values().toArray().join(","))
  Console.info(s.difference(other).values().toArray().join(","))
  Console.info(s.symmetricDifference(other).values().toArray().join(","))
  Console.info(String(s.isSubsetOf(other)) + " " + String(s.isSupersetOf(other)) + " " + String(s.isDisjointFrom(other)))
  let small = new Set<Int>([1, 2])
  let big = new Set<Int>([1, 2, 3])
  Console.info(String(small.isSubsetOf(big)) + " " + String(big.isSupersetOf(small)) + " " + String(small.isDisjointFrom(new Set<Int>([3, 4]))))
  let setLog = ""
  s.forEach((v: Int, k: Int, source: Set<Int>) => {
    setLog += v.toString() + "/" + k.toString() + "/" + (source === s).toString() + ","
  })
  Console.info(setLog)
  Console.info(s.keys().map((v: Int) => v * 2).toArray().join(","))
  Console.info(s.values().filter((v: Int) => v % 2 == 0).toArray().join(","))
  let sEntries = s.entries().toArray()
  Console.info(String(sEntries[0][0]) + " " + String(sEntries[0][1]) + " " + String(sEntries.length))

  const p1: Promise<Int, Error> = Promise.resolve(1)
  const p2: Promise<Int, Error> = Promise.resolve(2)
  const promised: Array<Promise<Int, Error>> = Array.from([p1, p2])
  const r1: Int = await promised[0]
  const r2: Int = await promised[1]
  Console.info(String(promised.length) + " " + String(r1) + " " + String(r2))
  Console.info(Array.from([1, 2, 3], (v: Int, i: Int) => v * 10 + i).join(","))
  let asyncMapped = await Array.from([1, 2, 3], async (v: Int, i: Int) => v * 10 + i)
  Console.info(asyncMapped.join(","))
}

await main()
"#,
        "1 3 3 1 true false\ntrue -1 false\n0 2 true\n3 2 4 3\n1,2,3,4 2 3 1,2,3,4\n1,2,10\n1,2,3\n1,2,3 3,2,1\n1,2,3\n1,2 1,2,3\n4,0,4,0,9 true\n2 true false 2 2 false true\n1 4 3\n1 5 1 4\n2 1,3 2,4\na=1:true;b=2:true;d=4:true;e=5:true;\na0,b1,d2,e3\n2,4,5\na 1 4\n3 true false 3 false true\n1,2,3,4\n2,3\n1\n1,4\nfalse false false\ntrue true true\n1/1/true,2/2/true,3/3/true,\n2,4,6\n2\n1 1 3\n2 1 2\n10,21,32\n10,21,32\n",
    );
}

#[test]
fn parity_std_collections_1_15_6_iterator_helpers() {
    assert_parity(
        "collections-1-15-6-iterator",
        r#"import { Console } from "std/process"
import { Iterator } from "std/collections"

let lazyCalls = 0
const lazy = Iterator.from([1, 2, 3, 4]).map((value: Int, index: Int) => {
  lazyCalls += 1
  return value * 10 + index
})
const beforeConsumption = lazyCalls
const mapped = lazy.toArray()
const afterConsumption = lazyCalls
Console.info(String(beforeConsumption) + " " + String(afterConsumption) + " " + String(mapped.join(",")))

const chained = Iterator.from([1, 2, 3, 4, 5])
  .filter((value: Int, index: Int) => index % 2 == 0)
  .flatMap((value: Int, index: Int) => [value, -value])
  .drop(1)
  .take(3)
  .toArray()
Console.info(chained.join(","))

function* numbers() {
  yield 5
  yield 6
}
const concatenated = Iterator.concat([1, 2], numbers()).toArray()
Console.info(concatenated.join(","))

let forEachSum = 0
Iterator.from([2, 4, 6]).forEach((value: Int, index: Int) => {
  forEachSum += value + index
})
const reduced = Iterator.from([2, 4, 6]).reduce((acc: Int, value: Int, index: Int) => acc + value + index)
const seeded = Iterator.from([2, 4, 6]).reduce((acc: String, value: Int, index: Int) => acc + value.toString() + index.toString(), "s")
const allPositive = Iterator.from([2, 4, 6]).every((value: Int, index: Int) => value > index)
const anySix = Iterator.from([2, 4, 6]).some((value: Int, index: Int) => value == 6)
const found = Iterator.from([2, 4, 6]).find((value: Int, index: Int) => index == 1)
const missing = Iterator.from([2, 4, 6]).find((value: Int) => value == 5)
Console.info(String(forEachSum) + " " + String(reduced) + " " + String(seeded) + " " + String(allPositive) + " " + String(anySix) + " " + String(found ?? -1) + " " + String(missing ?? -1))

let seen = ""
Iterator.from([1, 2, 3]).forEach((value: Int, index: Int) => {
  seen += value.toString() + "@" + index.toString() + ";"
})
Console.info(seen)
"#,
        "0 4 10,21,32,43\n-1,3,-3\n1,2,5,6\n15 15 s204162 true true 4 -1\n1@0;2@1;3@2;\n",
    );
}

#[test]
fn parity_std_math_1_15_8() {
    assert_parity(
        "math-1-15-8",
        r#"import { Console } from "std/process"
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
  random,
} from "std/math"
import { Set } from "std/collections"
import type { Array } from "std/collections"

const out: Array<String> = []
const sep = "|"

out.push(
  (getEulerNumber() == 2.718281828459045).toString() + sep +
  (getPi() == 3.141592653589793).toString() + sep +
  (getNaturalLogarithmOf2() == 0.6931471805599453).toString() + sep +
  (getNaturalLogarithmOf10() == 2.302585092994046).toString() + sep +
  (getLogarithm2OfE() == 1.4426950408889634).toString() + sep +
  (getLogarithm10OfE() == 0.4342944819032518).toString() + sep +
  (getSquareRootOf2() == 1.4142135623730951).toString() + sep +
  (getSquareRootOfHalf() == 0.7071067811865476).toString()
)
out.push(
  absolute(-5).toString() + sep + absolute(0).toString() + sep + absolute(5).toString()
)
out.push(
  sign(-7).toString() + sep + sign(0).toString() + sep + sign(9).toString()
)
out.push(
  minimum(3, 1, 2).toString() + sep + minimum(-5).toString() + sep +
  maximum(3, 9, 2).toString() + sep + maximum(-5).toString()
)
out.push(
  clamp(5, 1, 10).toString() + sep + clamp(-5, 1, 10).toString() + sep +
  clamp(15, 1, 10).toString()
)
out.push(
  (absolute(-1.5) == 1.5).toString() + sep +
  (absolute(0.0) == 0.0).toString() + sep +
  (1.0 / absolute(-0.0) == Float.getNegativeInfinity()).toString() + sep +
  (sign(-2.5) == -1.0).toString() + sep +
  (sign(0.0) == 0.0).toString() + sep +
  (sign(2.5) == 1.0).toString() + sep +
  (1.0 / sign(-0.0) == Float.getNegativeInfinity()).toString() + sep +
  sign(Float.getNaN()).isNaN().toString()
)
out.push(
  (minimum(3.5, 1.5, 2.5) == 1.5).toString() + sep +
  (minimum(3.5) == 3.5).toString() + sep +
  (maximum(3.5, 1.5, 2.5) == 3.5).toString() + sep +
  (maximum(3.5) == 3.5).toString() + sep +
  (minimum() == Float.getPositiveInfinity()).toString() + sep +
  (maximum() == Float.getNegativeInfinity()).toString() + sep +
  (1.0 / minimum(0.0, -0.0) == Float.getNegativeInfinity()).toString() + sep +
  (1.0 / maximum(-0.0, 0.0) == Float.getPositiveInfinity()).toString() + sep +
  minimum(1.0, Float.getNaN()).isNaN().toString() + sep +
  maximum(1.0, Float.getNaN()).isNaN().toString()
)
out.push(
  (clamp(5.5, 1.0, 10.0) == 5.5).toString() + sep +
  (clamp(0.5, 1.0, 10.0) == 1.0).toString() + sep +
  (clamp(10.5, 1.0, 10.0) == 10.0).toString()
)

out.push(
  (ceiling(1.2) == 2.0).toString() + sep +
  (ceiling(-1.2) == -1.0).toString() + sep +
  (1.0 / ceiling(-0.5) == Float.getNegativeInfinity()).toString() + sep +
  (floor(1.8) == 1.0).toString() + sep +
  (floor(-1.2) == -2.0).toString() + sep +
  (round(1.5) == 2.0).toString() + sep +
  (round(-1.5) == -1.0).toString() + sep +
  (round(2.5) == 3.0).toString() + sep +
  (1.0 / round(-0.5) == Float.getNegativeInfinity()).toString() + sep +
  (truncate(1.9) == 1.0).toString() + sep +
  (truncate(-1.9) == -1.0).toString() + sep +
  (1.0 / truncate(-0.5) == Float.getNegativeInfinity()).toString()
)
out.push(
  (power(2.0, -3.0) == 0.125).toString() + sep +
  (power(2.0, 10.0) == 1024.0).toString() + sep +
  (squareRoot(9.0) == 3.0).toString() + sep +
  squareRoot(-1.0).isNaN().toString() + sep +
  (1.0 / squareRoot(-0.0) == Float.getNegativeInfinity()).toString() + sep +
  (cubeRoot(-8.0) == -2.0).toString() + sep +
  (cubeRoot(27.0) == 3.0).toString() + sep +
  (hypotenuse(3.0, 4.0) == 5.0).toString() + sep +
  (hypotenuse() == 0.0).toString() + sep +
  (hypotenuse(1.0, 2.0, 2.0) > 2.999999999999998 &&
    hypotenuse(1.0, 2.0, 2.0) < 3.000000000000002).toString()
)
const empty: Array<Float> = []
const onlyNegativeZero: Array<Float> = [-0.0, -0.0]
const mixedZero: Array<Float> = [-0.0, 0.0]
out.push(
  (sumPrecise([1e20, 1.0, -1e20]) == 1.0).toString() + sep +
  (sumPrecise([1.0, 2.0, 3.0]) == 6.0).toString() + sep +
  (sumPrecise(new Set<Float>([1.5, 2.5])) == 4.0).toString() + sep +
  (1.0 / sumPrecise(empty) == Float.getNegativeInfinity()).toString() + sep +
  (1.0 / sumPrecise(onlyNegativeZero) == Float.getNegativeInfinity()).toString() + sep +
  (1.0 / sumPrecise(mixedZero) == Float.getPositiveInfinity()).toString() + sep +
  sumPrecise([1.0, Float.getNaN()]).isNaN().toString() + sep +
  (sumPrecise([Float.getPositiveInfinity(), 1.0]) == Float.getPositiveInfinity()).toString() + sep +
  (sumPrecise([Float.getNegativeInfinity(), 1.0]) == Float.getNegativeInfinity()).toString() + sep +
  sumPrecise([Float.getPositiveInfinity(), Float.getNegativeInfinity()]).isNaN().toString()
)
out.push(
  (exponential(0.0) == 1.0).toString() + sep +
  (exponential(Float.getNegativeInfinity()) == 0.0).toString() + sep +
  (exponential(1.0) > 2.718281828459044 && exponential(1.0) < 2.718281828459046).toString() + sep +
  (exponentialMinusOne(0.0) == 0.0).toString() + sep +
  (1.0 / exponentialMinusOne(-0.0) == Float.getNegativeInfinity()).toString() + sep +
  (exponentialMinusOne(1e-16) > 0.0 && exponentialMinusOne(1e-16) < 1e-15).toString() + sep +
  (naturalLogarithm(1.0) == 0.0).toString() + sep +
  (naturalLogarithm(0.0) == Float.getNegativeInfinity()).toString() + sep +
  naturalLogarithm(-1.0).isNaN().toString() + sep +
  (naturalLogarithmOnePlus(0.0) == 0.0).toString() + sep +
  (naturalLogarithmOnePlus(1e-16) > 0.0 && naturalLogarithmOnePlus(1e-16) < 1e-15).toString() + sep +
  (naturalLogarithmOnePlus(-1.0) == Float.getNegativeInfinity()).toString() + sep +
  (logarithm2(8.0) == 3.0).toString() + sep +
  (logarithm2(0.0) == Float.getNegativeInfinity()).toString() + sep +
  (logarithm10(1000.0) == 3.0).toString() + sep +
  logarithm10(-1.0).isNaN().toString()
)
out.push(
  (sine(0.0) == 0.0).toString() + sep +
  (sine(getPi() / 2.0) > 0.999999).toString() + sep +
  (cosine(0.0) == 1.0).toString() + sep +
  (cosine(getPi()) < -0.999999 && cosine(getPi()) > -1.000001).toString() + sep +
  (tangent(0.0) == 0.0).toString() + sep +
  (arcSine(1.0) > 1.5707).toString() + sep +
  (arcCosine(1.0) == 0.0).toString() + sep +
  (arcCosine(0.0) > 1.5707 && arcCosine(0.0) < 1.5708).toString() + sep +
  (arcTangent(1.0) > 0.7853 && arcTangent(1.0) < 0.7855).toString() + sep +
  (arcTangent2(1.0, 0.0) > 1.5707 && arcTangent2(1.0, 0.0) < 1.5708).toString() + sep +
  (arcTangent2(0.0, -1.0) > 3.1415 && arcTangent2(0.0, -1.0) < 3.1416).toString()
)
out.push(
  (hyperbolicSine(0.0) == 0.0).toString() + sep +
  (hyperbolicCosine(0.0) == 1.0).toString() + sep +
  (hyperbolicTangent(0.0) == 0.0).toString() + sep +
  (inverseHyperbolicSine(0.0) == 0.0).toString() + sep +
  (inverseHyperbolicCosine(1.0) == 0.0).toString() + sep +
  inverseHyperbolicCosine(0.5).isNaN().toString() + sep +
  (inverseHyperbolicTangent(0.0) == 0.0).toString() + sep +
  inverseHyperbolicTangent(2.0).isNaN().toString() + sep +
  (hyperbolicSine(1.0) > 1.175 && hyperbolicSine(1.0) < 1.176).toString() + sep +
  (hyperbolicCosine(1.0) > 1.543 && hyperbolicCosine(1.0) < 1.544).toString() + sep +
  (hyperbolicTangent(1.0) > 0.7615 && hyperbolicTangent(1.0) < 0.7616).toString()
)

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
        r#"true|true|true|true|true|true|true|true
5|0|5
-1|0|1
1|-5|9|-5
5|1|10
true|true|false|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true
true|true|true
true|true|true|true|true|true|true|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true|true|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true|true
true|true|true|true|true|true|true|true|true|true|true
true
4
-7
true:true:true
true
true
"#,
    );
}

#[test]
fn parity_std_time_1_15_9() {
    assert_parity(
        "time-1-15-9",
        r#"import { Console } from "std/process"
import { Date, Month, Weekday } from "std/time"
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

async function rejection(promise: Promise<Date, Error>): Promise<String> {
  try {
    await promise
    return "accepted"
  } catch (error: Error) {
    return "rejected"
  }
}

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
  out.push(
    epochUtc.toString() + "|" +
    (epochUtc.toString() == epochUtc.toIsoString()).toString()
  )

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
  out.push(Date.utc().getTimezoneOffsetMinutes().toString())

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
    base.hashCode().equals(base.getTimestamp()).toString() + "|" +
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
        r#"1|2|12|1|4|7
0|0
1970|1|1|4|0|0|0|0|0
1970-01-01T00:00:00.000Z
1970-01-01T00:00:00.000Z|true
1969-12-31T23:59:59.999Z|3|31
true
2024-02-29T04:34:56.789Z
2024|2|29|4|12|34|56|789|-480
2024-02-29T04:34:56.789Z|4|0
true|true
2024-02-29T04:34:56.789Z
2024-02-29T20:34:56.789Z|480|12
2024|2|29|0|0|0|0
0
2024-02-29T04:00:00.000Z|-480|12
2024-02-29T20:00:00.000Z|480|12
2024|2|29|12|0
2024|2|29|0
2024-02-29T12:00:00.500Z
2024-02-29T12:00:00.123Z
+010000-01-01T00:00:00.000Z
true
invalid ISO 8601 date-time
invalid ISO 8601 date-time
invalid ISO 8601 date-time
month must be between 1 and 12
day is outside the selected month
day is outside the selected month
hour must be between 0 and 23
minute must be between 0 and 59
second must be between 0 and 59
time zone offset is outside the legal range
invalid ISO 8601 date-time
day is outside the selected month
day is outside the selected month
day is outside the selected month
day is outside the selected month
hour must be between 0 and 23
minute must be between 0 and 59
second must be between 0 and 59
millisecond must be between 0 and 999
offsetMinutes is outside the legal range
offsetMinutes is outside the legal range
2000|2|29
1000|-1|57|788|56|789
2028|2|29|12|-480|2024
rejected
rejected
3|29|12|2024-03-29T04:34:56.789Z
rejected
28|2|12
rejected
rejected
3|31
2024-02-28T22:34:56.789Z|6|-480
rejected
rejected
0|56
rejected
0|789
rejected
0|56
rejected
rejected
true|false|true|true|1|0|2|true
false|true|false|true|true|false|true|true|true
"#,
    );
}

#[test]
fn parity_std_encoding_1_15_10() {
    assert_parity(
        "encoding-1-15-10-json-values",
        r#"import { Console } from "std/process"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import { Map, Set } from "std/collections"
import { Error } from "std"
import type { Array } from "std/collections"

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

function bytesText(bytes: Array<Int.UInt8>): String {
  const parts: Array<String> = []
  for (const byte of bytes) {
    parts.push(byte.toString())
  }
  return parts.join(",")
}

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

    assert_parity(
        "encoding-1-15-10-json-rejects",
        r#"import { Console } from "std/process"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import { Map, Set } from "std/collections"
import { Error } from "std"
import type { Array } from "std/collections"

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

function bytesText(bytes: Array<Int.UInt8>): String {
  const parts: Array<String> = []
  for (const byte of bytes) {
    parts.push(byte.toString())
  }
  return parts.join(",")
}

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

    assert_parity(
        "encoding-1-15-10-base64-text",
        r#"import { Console } from "std/process"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import { Map, Set } from "std/collections"
import { Error } from "std"
import type { Array } from "std/collections"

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

function bytesText(bytes: Array<Int.UInt8>): String {
  const parts: Array<String> = []
  for (const byte of bytes) {
    parts.push(byte.toString())
  }
  return parts.join(",")
}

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

    assert_parity(
        "encoding-1-15-10-base64-text-rejects",
        r#"import { Console } from "std/process"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import { Map, Set } from "std/collections"
import { Error } from "std"
import type { Array } from "std/collections"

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

function bytesText(bytes: Array<Int.UInt8>): String {
  const parts: Array<String> = []
  for (const byte of bytes) {
    parts.push(byte.toString())
  }
  return parts.join(",")
}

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

    assert_parity(
        "encoding-1-15-10-json-escapes",
        r#"import { Console } from "std/process"
import { Json, JsonValue, Base64, TextEncoding } from "std/encoding"
import { Map, Set } from "std/collections"
import { Error } from "std"
import type { Array } from "std/collections"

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
fn parity_std_process_1_15_11() {
    let expected_cwd = std::env::current_dir()
        .expect("the test process should have a working directory")
        .display()
        .to_string();
    let expected_stdout = format!(
        "info-line\nsingleton:true\nenv-present:true\nenv-value:hello\nempty:false:[]\nmissing:true\ncwd:{expected_cwd}\n"
    );
    let source = r#"import { Console, Process } from "std/process"

const process = Process.getCurrentProcess()
Console.info("info-line")
Console.warn("warn-line")
Console.error("error-line")
Console.info("singleton:" + (process === Process.getCurrentProcess()).toString())
const environment = process.getEnvironmentVariable("TSP_PARITY_ENV_7E2A")
Console.info("env-present:" + (environment != undefined).toString())
Console.info("env-value:" + environment)
const emptyEnvironment = process.getEnvironmentVariable("TSP_PARITY_EMPTY_7E2A")
Console.info("empty:" + (emptyEnvironment == undefined).toString() + ":[" + emptyEnvironment + "]")
const missing = process.getEnvironmentVariable("TSP_PARITY_MISSING_7E2A")
Console.info("missing:" + (missing == undefined).toString())
Console.info("cwd:" + process.getCurrentWorkingDirectory())
"#;
    assert_parity_streams(
        "process-1-15-11",
        source,
        &[
            ("TSP_PARITY_ENV_7E2A", "hello"),
            ("TSP_PARITY_EMPTY_7E2A", ""),
        ],
        &["TSP_PARITY_MISSING_7E2A"],
        &expected_stdout,
        "warn-line\nerror-line\n",
    );
}

/// End-to-end parity for compile-time macros that exercise the whole standard
/// library (sync and async) and emit runtime code that calls it too. The same
/// source is also built through `tsp build` to prove that each macro runs once
/// per build: `Console.info((1.233).toFixed(2))` must print `1.23` exactly
/// once on stderr instead of once for the check phase and once for emission.
#[test]
fn parity_full_stdlib_and_async_macros() {
    const SOURCE: &str = r##"import { FunctionDeclaration, StringLiteral, type Statement } from "std/ast"
import { Error } from "std"
import { Console, Process } from "std/process"
import { Array, Iterator, Map, Set } from "std/collections"
import { absolute, floor, getPi, squareRoot } from "std/math"
import { Date, Month } from "std/time"
import { Base64, Json, JsonValue, TextEncoding } from "std/encoding"
import { Promise, Timer } from "std/async"

function helper(value: Int): Int {
  return value * 3 + 1
}

class Formatter {
  constructor(public prefix: String) {}

  format(value: Int): String {
    return this.prefix + value.toString()
  }
}

function makeClosure(tag: String): (Int) => String {
  return (value: Int): String => tag + value.toString()
}

macro SyncExpand(target: FunctionDeclaration): void {
  Console.info((1.233).toFixed(2))
  const numbers: Array<Int> = [3, 1, 2]
  numbers.sort()
  const table: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]])
  const unique: Set<Int> = new Set<Int>([1, 2, 2, 3])
  const iterated: Array<Int> = Iterator.from(numbers.iterator()).toArray()
  const closure = makeClosure("closure:")
  const formatter = new Formatter("class:")
  const processOk = Process.getCurrentProcess().getCurrentWorkingDirectory().length > 0
  const summary: String =
    getPi().toFixed(2) + "|" + squareRoot(16.0).toFixed(1) + "|" + floor(2.9).toFixed(1) + "|" + absolute(-4).toString()
    + "|" + iterated.join(",") + "|" + (table.get("b") ?? 0).toString() + "|" + unique.size.toString()
    + "|" + formatter.format(helper(4)) + "|" + closure(7) + "|" + processOk.toString()
  const injected: Statement = quote {
    {
      Console.info(${StringLiteral.create(summary)})
      const runtimeNumbers: Array<Int> = [3, 1, 2]
      runtimeNumbers.sort()
      const runtimeTable: Map<String, Int> = new Map<String, Int>([["k", 9]])
      const runtimeUnique: Set<Int> = new Set<Int>([4, 4, 5])
      const runtimeFormatter = new Formatter("rt:")
      Console.info("runtime-sync:" + runtimeNumbers.join(",") + ":" + (runtimeTable.get("k") ?? 0).toString() + ":" + runtimeUnique.size.toString())
      Console.info("runtime-math:" + getPi().toFixed(2) + ":" + squareRoot(9.0).toFixed(1) + ":" + absolute(-2).toString())
      Console.info("runtime-helper:" + helper(5).toString() + ":" + runtimeFormatter.format(7) + ":" + makeClosure("cl:")(8))
    }
  }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}

async macro AsyncExpand(target: FunctionDeclaration): Promise<void, Error> {
  const created = await Date.create(2024, Month.February, 29, 12, 34, 56, 789, 0)
  const parsed = await Json.parse("[\"tsp\",2]")
  const parsedSummary: String = match (parsed) {
    JsonValue.Array(items) => match (items[0]) {
      JsonValue.String(text) => text,
      _ => "?",
    },
    _ => "?",
  }
  let invalidMessage = ""
  try {
    await Json.parse("{")
  } catch (error) {
    invalidMessage = error.message
  }
  const encoded = Base64.encode(TextEncoding.encode("hello"))
  const decoded = await TextEncoding.decode(await Base64.decode(encoded))
  const all = await Promise.all([Promise.resolve(1), Promise.resolve(2)])
  await Timer.sleep(0)
  const summary = created.toIsoString() + "|" + parsedSummary + "|" + decoded + "|" + all.join(",") + "|" + invalidMessage
  const injected: Statement = quote {
    {
      const resolved = await Promise.all([Promise.resolve(10), Promise.resolve(20)])
      await Timer.sleep(0)
      Console.info(${StringLiteral.create(summary)})
      Console.info("runtime-async:" + resolved.join(",") + ":" + Base64.encode(TextEncoding.encode("ok")))
      const parsedRuntime = await Json.parse("[\"rt\",1]")
      const runtimeName: String = match (parsedRuntime) {
        JsonValue.Array(items) => match (items[0]) {
          JsonValue.String(text) => text,
          _ => "?",
        },
        _ => "?",
      }
      Console.info("runtime-json:" + runtimeName + ":" + (await Date.create(2024, Month.January, 2, 3, 4, 5, 6, 0)).toIsoString())
    }
  }
  const body = target.getBody()
  if (body !== undefined) {
    body.statements.push(injected)
  }
}

@SyncExpand
function syncTarget(): void {
}

@AsyncExpand
async function asyncTarget(): Promise<void, Error> {
}

syncTarget()
await asyncTarget()
"##;
    const EXPECTED: &str = "\
3.14|4.0|2.0|4|1,2,3|2|3|class:13|closure:7|true\n\
runtime-sync:1,2,3:9:2\n\
runtime-math:3.14:3.0:2\n\
runtime-helper:16:rt:7:cl:8\n\
2024-02-29T12:34:56.789Z|tsp|hello|1,2|invalid JSON\n\
runtime-async:10,20:b2s=\n\
runtime-json:rt:2024-01-02T03:04:05.006Z\n";

    assert_parity("full-stdlib-async-macros", SOURCE, EXPECTED);

    let root = unique_stem("full-stdlib-macros-cli");
    fs::create_dir_all(&root).expect("create temporary project");
    fs::write(root.join("main.tsp"), SOURCE).expect("write macro source");

    let build_js = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(&root)
        .args(["build", "main.tsp", "--emit", "js", "-o", "main.mjs"])
        .output()
        .expect("run tsp build --emit js");
    let js_stderr = normalize(&build_js.stderr);
    assert!(
        build_js.status.success(),
        "tsp build --emit js failed\nstdout:\n{}\nstderr:\n{js_stderr}",
        normalize(&build_js.stdout)
    );
    assert_eq!(
        js_stderr.lines().filter(|line| *line == "1.23").count(),
        1,
        "tsp build --emit js must execute the macro once, not once per phase\nstderr:\n{js_stderr}"
    );

    let mut js_stdout = None;
    if let Some(output) = run_node_script(&root.join("main.mjs")) {
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "CLI JS output exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        assert_eq!(stdout, EXPECTED, "CLI JS stdout mismatch");
        js_stdout = Some(stdout);
    }

    let compiler = native_compiler();
    let compiler_ready = match Command::new(&compiler)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) => status.success(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NATIVE_CLANG").is_some() {
                panic!("TSP_REQUIRE_NATIVE_CLANG is set but clang was not found: {error}");
            }
            eprintln!("skipping native CLI assertion: clang was not found");
            false
        }
        Err(error) => panic!("failed to probe clang: {error}"),
    };
    let mut native_stdout = None;
    if compiler_ready {
        let build_native = Command::new(env!("CARGO_BIN_EXE_tsp"))
            .current_dir(&root)
            .args(["build", "main.tsp", "--emit", "native", "-o", "main-bin"])
            .output()
            .expect("run tsp build --emit native");
        let native_stderr = normalize(&build_native.stderr);
        assert!(
            build_native.status.success(),
            "tsp build --emit native failed\nstdout:\n{}\nstderr:\n{native_stderr}",
            normalize(&build_native.stdout)
        );
        assert_eq!(
            native_stderr
                .lines()
                .filter(|line| *line == "1.23")
                .count(),
            1,
            "tsp build --emit native must execute the macro once, not once per phase\nstderr:\n{native_stderr}"
        );
        let child = Command::new(root.join("main-bin"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run CLI native binary");
        let output = wait_with_timeout(child, "CLI native binary");
        let stdout = normalize(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "CLI native output exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        assert_eq!(stdout, EXPECTED, "CLI native stdout mismatch");
        native_stdout = Some(stdout);
    }

    let _ = fs::remove_dir_all(&root);

    if let (Some(js), Some(native)) = (js_stdout, native_stdout) {
        assert_eq!(js, native, "CLI JavaScript and native stdout diverged");
    }
}
