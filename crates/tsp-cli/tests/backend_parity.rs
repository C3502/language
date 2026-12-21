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

fn run_node_script(path: &Path) -> Option<Output> {
    let spawned = Command::new("node")
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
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

fn run_javascript(javascript: &str) -> Option<Output> {
    let file = unique_stem("js").with_extension("mjs");
    fs::write(&file, javascript).expect("write generated module");
    let output = run_node_script(&file);
    let _ = fs::remove_file(&file);
    output
}

fn native_compiler() -> OsString {
    std::env::var_os("TSP_CLANG").unwrap_or_else(|| OsString::from("clang"))
}

fn run_llvm_ir(llvm_ir: &str) -> Option<Output> {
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

    let child = Command::new(&binary_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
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
  Console.log((2 + 3 * 4).toString())
  Console.log(((2 + 3) * 4).toString())
  Console.log((10 - 3 - 2).toString())
  Console.log((-8 / 2).toString())
  Console.log((-7 % 2).toString())
  Console.log((2 ** 10).toString())
  Console.log((~5).toString())
  Console.log((+(-5)).toString())
  Console.log((-(-5)).toString())
  Console.log((!true).toString())
  Console.log((!false).toString())
  Console.log(1 < 2 ? "lt" : "ge")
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
Console.log(String.raw(template, 7, true))
Console.log(String.raw(template, "x"))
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
  Console.log((3.5 + 1.5).toString())
  Console.log((-2.25 + 1e2).toString())
  Console.log((10.0 + 0.5).toString())
  Console.log((7.0 / 2.0).toString())
  Console.log((2.5 * 4.0).toString())
  Console.log((5.5 % 2.0).toString())
  Console.log((2.0 ** 3.0).toString())
  Console.log((0.5 - 3.5).toString())
  Console.log((1.5 < 2.0).toString())
  Console.log((2.5 > 2.5).toString())
  Console.log((2.5 >= 2.5).toString())
  Console.log((1.5 == 1.5).toString())
  Console.log((1.5 != 2.0).toString())
  let f = 1.5
  f += 2.5
  Console.log(f.toString())
  f *= 2.0
  Console.log(f.toString())
  f /= 4.0
  Console.log(f.toString())
  Console.log(half(7.0).toString())
  Console.log(half(3.5).toString())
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
fn parity_int_float_integer_semantics_and_conversions() {
    assert_parity(
        "int-float-semantics",
        r#"import { Console } from "std/process"

let intValue: Int = 42
let floatValue: Float = 3.75
let wide = 1 << 62
let max = Int.getMaxValue()

Console.log(
  (7 / 2).toString(),
  (-7 / 2).toString(),
  (7 % 2).toString(),
  (-7 % 2).toString()
)
Console.log(
  (wide & max).toString(),
  (wide | 3).toString(),
  (wide ^ 3).toString(),
  (wide >> 60).toString(),
  ((-1) >>> 1).toString()
)
Console.log(intValue.toFloat().toString(), (127).toInt8().toString())
Console.log(floatValue.toInt().toString(), (1.5).toFloat32().toString())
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
Console.log(parsedInt.toString(), parsedFloat.toString())
Console.log("regexp parse succeeded")

try {
  await Int.parse("not an integer")
  Console.log("unexpected int success")
} catch (error: Error) {
  Console.log("caught Int.parse error")
}

try {
  await Float.parse("not a float")
  Console.log("unexpected float success")
} catch (error: Error) {
  Console.log("caught Float.parse error")
}

try {
  await RegExp.parse("[")
  Console.log("unexpected regexp success")
} catch (error: Error) {
  Console.log("caught RegExp.parse error")
}

if (parsedRegExp === undefined) {
  Console.log("unexpected regexp value")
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
Console.log(text.charCodeAt(0), text.codePointAt(0))
Console.log(
  (text.charCodeAt(99) === undefined).toString(),
  (text.codePointAt(99) === undefined).toString()
)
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
Console.log(text.length.toString())
Console.log(text[0] + "|" + text[1] + "|" + text[2] + "|" + text[3])
Console.log(text.charAt(0) + "|" + text.charAt(1) + "|" + (text.at(-1) ?? ""))
Console.log(
  (text.charCodeAt(0) ?? -1).toString() + "|" +
  (text.charCodeAt(1) ?? -1).toString() + "|" +
  (text.codePointAt(1) ?? -1).toString()
)

let out = ""
for (const ch of text) {
  out = out + "[" + ch + "]"
}
Console.log(out)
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
fn parity_compound_assignments() {
    assert_parity(
        "compound",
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
fn parity_short_circuit_and_conditional_logic() {
    assert_parity(
        "short-circuit",
        r#"import { Console } from "std/process"

function side(): Boolean {
  Console.log("SIDE")
  return true
}

function main(): void {
  let a = false && side()
  let b = true || side()
  let c = true && side()
  let d = false || side()
  Console.log(
    a.toString() + "," + b.toString() + "," + c.toString() + "," + d.toString()
  )
  Console.log((null ?? 42).toString())
  Console.log(undefined ?? "hi")
  Console.log(3 > 2 ? "yes" : "no")
  Console.log(2 > 3 ? "yes" : "no")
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
Console.log(local)
Console.log(--local)
local--
Console.log(local)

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
  Console.log(out)

  let w = 0
  while (w < 3) {
    w += 1
  }
  Console.log(w)
  w = 1
  while (w < 2) {
    w += 1
  }
  Console.log(w)

  let d = 0
  do {
    d += 5
  } while (d < 12)
  Console.log(d)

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
  Console.log(nested)

  let sum = 0
  for (let v of [10, 20, 30]) {
    sum += v
  }
  Console.log(sum)

  for (let k in ["x", "y"]) {
    Console.log(k)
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
  Console.log(cond)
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
Console.log(collect(1))
Console.log(collect(1, 2, 3, 4))
Console.log(destructured([1, 2, 3, 4]))
Console.log(destructured([1]))
Console.log(addPair([12, 30]))
Console.log(scale(3).toString())
Console.log(scale(3, 10).toString())
Console.log(divide(10).toString())
Console.log(divide(10, 5).toString())
Console.log(combined.length.toString())
Console.log(sumAll(100, ...combined).toString())
Console.log(sumAll(50).toString())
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
Console.log(c().toString() + " " + c().toString() + " " + c().toString())
Console.log(makeAdder(7)(8).toString())
Console.log(apply(21, double).toString())
let base = 5
Console.log(runThunk { base * base }.toString())
let cube = (n: Int) => {
  n * n * n
}
Console.log(cube(3).toString())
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
Console.log(greet(a))
Console.log(d.breed)
Console.log(d.energy)
d.energy = 42
Console.log(d.energy)
Console.log(Animal.total())
Console.log(
  (d instanceof Dog).toString() + " " +
  (d instanceof Animal).toString() + " " +
  (a instanceof Dog).toString()
)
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

Console.log(new DefaultGreeter().greet())
Console.log(new DefaultGreeter().base())
Console.log(new OverrideGreeter().greet())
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
Console.log(p.sum().toString() + " " + q.sum().toString())
let p3 = Point3D(1, 2, 3)
Console.log(p3.total())
let args = [7, 8]
let made = Pair.Make(...args)
Console.log(match (made) {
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

Console.log(
  Color.Red.toString() + " " +
  Color.Green.toString() + " " +
  Color.Blue.toString()
)
Console.log(match (Color.Blue) {
  Color.Red => "r",
  Color.Blue => "b",
  _ => "other",
})
Console.log(unwrapOr(Option.Some(4), 99))
Console.log(unwrapOr(Option.Some(-2), 99))
Console.log(unwrapOr(Option.None(), 99))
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
      Console.log("big")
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

Console.log(match ("z") {
  "a" => "A",
  _ => "other",
})
Console.log(classify(2))
Console.log(classify(15))
Console.log(classify(5))
Console.log(classify(0))
Console.log(describe([]))
Console.log(describe([7]))
Console.log(describe([10, 20]))
Console.log(describe([10, 20, 30, 40]))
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

Console.log(tag(new Dog("Rex")))
Console.log(tag(new Cat("Mia")))
Console.log(tag(new Animal()))
Console.log(tag(new Rock()))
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

Console.log(Counter.value)
Console.log(Counter.inc(5))
Console.log(Counter.Inner.triple(Counter.value))
Console.log(Counter.bumpExtra(4))
Console.log(Counter.extra)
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
let sum = 0
for (let v of nums()) {
  sum += v
}
Console.log(sum)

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
Console.log(total)
let it = new Range(3).iterator()
Console.log(match (it.next()) {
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
    Console.log("open:" + label)
  }
  dispose(): void {
    Console.log("close:" + this.label)
  }
}

function work(): Int {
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
fn parity_await_using_and_for_await_of() {
    assert_parity(
        "await-using",
        r#"import { Console } from "std/process"
import { Promise } from "std/async"

class AsyncRes {
  constructor(public name: String) {
    Console.log("open:" + name)
  }
  async dispose(): Promise<void> {
    Console.log("close:" + this.name)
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
Console.log(total.toString())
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
  Console.log(order)

  let chained = Promise.resolve(10)
    .then((v: Int) => v + 5)
    .then((v: Int) => v * 2)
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
fn parity_promise_combinators() {
    assert_parity(
        "promise-combinators",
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
  Console.log(all.length.toString() + " " + total.toString())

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

  let pending = Promise.withResolvers<Int>()
  pending.resolve(11)
  Console.log((await pending.promise).toString())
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
import { Promise, PromiseSettledResult } from "std/async"

async function main(): Promise<void> {
  let all = await Promise.all("a😀")
  Console.log(all.length.toString() + ":" + all[0] + "|" + all[1])

  let settled = await Promise.allSettled("ab")
  let settled_out = ""
  for (let item of settled) {
    settled_out = settled_out + match (item) {
      PromiseSettledResult.Fulfilled(value) => value,
      PromiseSettledResult.Rejected(_) => "error",
    }
  }
  Console.log(settled_out)

  Console.log(await Promise.any("xyz"))
  Console.log(await Promise.race("xyz"))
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
  Console.log(all.length.toString() + ":" + all[0] + "|" + all[1])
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
import { Promise, AbortController, AbortSignal, setTimeout, clearTimeout } from "std/async"
import { Error } from "std"

async function main(): Promise<void> {
  let order = ""
  let late = setTimeout(() => {
    order = order + "late"
  }, 500)
  let cancelled = setTimeout(() => {
    order = order + "cancel"
  }, 5)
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
  clearTimeout(late)

  let ctrl = new AbortController()
  Console.log(ctrl.signal.aborted.toString())
  ctrl.abort(new Error("stop"))
  Console.log(ctrl.signal.aborted.toString())
  let reason = ctrl.signal.reason
  Console.log((reason != null).toString())
  let sig2 = AbortSignal.abort()
  Console.log(sig2.aborted.toString())
}

await main()
"#,
        "early\nearly,zero\nfalse\ntrue\ntrue\ntrue\n",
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
Console.log(
  (d instanceof Runner).toString() + " " +
  (d instanceof Animal).toString() + " " +
  (d instanceof Dog).toString() + " " +
  (r instanceof Runner).toString()
)

let bn = new Box<Int>(1)
let bs = new Box<String>("hi")
Console.log((bn instanceof Box<Int>).toString() + " " + (bn instanceof Box<String>).toString())
Console.log((bs instanceof Box<String>).toString() + " " + (bs instanceof Box<Int>).toString())

Console.log(
  (d instanceof (Animal & Runner)).toString() + " " +
  (d instanceof (Animal | Rock)).toString()
)
Console.log(
  (r instanceof (Animal | Runner)).toString() + " " +
  (r instanceof (Animal & Runner)).toString()
)

let checked = d as (Animal & Runner)
Console.log(
  (checked instanceof Animal).toString() + " " +
  (checked instanceof Runner).toString()
)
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
Console.log(sum.x.toString() + " " + sum.y.toString())
Console.log(neg.x.toString() + " " + neg.y.toString())
if (a != b) { Console.log("neq") }
if (new Vec(1, 2) == new Vec(1, 2)) { Console.log("eq") }
if (new Vec(1, 0) < new Vec(2, 0)) { Console.log("lt") }
if (new Vec(3, 0) > new Vec(2, 0)) { Console.log("gt") }
if (new Vec(1, 0) <= new Vec(1, 0)) { Console.log("le") }
Console.log(
  Ordering.Less.toString() + " " +
  Ordering.Equal.toString() + " " +
  Ordering.Greater.toString()
)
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

Console.log(toB(new A()).b())
Console.log("unreachable")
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
Console.log("unreachable")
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
Console.log(arr[i])
Console.log("unreachable")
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

Console.log(plus(3, 4).toString() + " " + triple(5).toString() + " " + answer.toString())
Console.log(current().toString() + " " + bump(7).toString() + " " + current().toString())
Console.log(MathNS.add(10, 20).toString() + " " + Barrel.Color.Blue.toString())

let p = new Point3D(1, 2, 3)
Console.log(
  p.sum().toString() + " " +
  (p instanceof Point).toString() + " " +
  (p instanceof Point3D).toString()
)

let o = Opt.Some(99)
let v = match (o) {
  Opt.Some(n) => n + 1,
  Opt.None() => 0,
}
Console.log(v.toString() + " " + Color.Green.toString())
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
Console.log(box.doubled().toString() + " " + twice(base).toString())
Console.log(match (Shape.Square) {
  Shape.Circle => "circle",
  Shape.Square => "square",
})
Console.log(box instanceof Box)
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

Console.log("hello from tsp")
Console.log((20 + 22).toString())
Console.log((3 < 4).toString())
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
Console.log(s.trim())
Console.log("[" + "  hi  ".trimStart() + "]", "[" + "  hi  ".trimEnd() + "]")
Console.log("hello".length, "hello".charAt(1), "hello".charCodeAt(0), "hello".at(-1))
Console.log("hello".indexOf("l"), "hello".lastIndexOf("l"))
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
Console.log((42).toString(), (3.5).toString(), true.toString(), "null", "undefined")
Console.log("abc".length, "abc".toString())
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

Console.log(
  Float.getNaN().isNaN(),
  (0.0).isNaN(),
  (1.5).isFinite(),
  Float.getPositiveInfinity().isFinite()
)
Console.log((2.0).isInteger(), (2.5).isInteger())
let parsedInt = await Int.parse("ff", 16)
let parsedFloat = await Float.parse("3.25")
Console.log(parsedInt, parsedFloat)
let n: Int = 255
Console.log(n.toString(16), n.toString(2))
let f: Float = 3.14159
Console.log(f.toFixed(2))
let s1 = Symbol("tag")
let s2 = Symbol("tag")
Console.log(s1 == s2, s1 == s1, s1.description)
Console.log(Symbol.iterator == Symbol.iterator)
let e = new Error("boom")
Console.log(e.message, e.toString())
try {
  await Int.parse("not an integer")
  Console.log("unexpected")
} catch (error: Error) {
  Console.log("caught parse error")
}
try {
  await Float.parse("not a float")
  Console.log("unexpected")
} catch (error: Error) {
  Console.log("caught parse error")
}
Console.log(Object.is(0.0, -0.0), Object.is(0.0, 0.0), Object.is(Float.getNaN(), Float.getNaN()))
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
Console.log(a.length, a.at(-1))
Console.log(a.indexOf(3), a.lastIndexOf(2), a.includes(4), a.includes(9))
let b = a.slice(1, 3)
Console.log(b.join("-"))
let c = a.concat([5, 6])
Console.log(c.length, c.join(","))
let r = [1, 2, 3].reverse()
Console.log(r.join(","))
let q = [1, 2]
q.push(3)
Console.log(q.join(","))
Console.log(q.pop(), q.join(","))
q.unshift(0)
Console.log(q.join(","))
Console.log(q.shift(), q.join(","))
let nums = [1, 2, 3, 4, 5]
let doubled = nums.map((x: Int) => x * 2)
Console.log(doubled.join(","))
let evens = nums.filter((x: Int) => x % 2 == 0)
Console.log(evens.join(","))
Console.log(nums.reduce((acc: Int, x: Int) => acc + x, 0))
nums.forEach((x: Int) => Console.log("v" + x.toString()))
Console.log(nums.find((x: Int) => x > 3), nums.findIndex((x: Int) => x > 3))
Console.log(nums.some((x: Int) => x == 5), nums.every((x: Int) => x > 0))
let nested = [[1, 2], [3, [4]]]
Console.log(nested.flat(2).join(","))
let fm = [1, 2].flatMap((x: Int) => [x, x * 10])
Console.log(fm.join(","))
let sorted = [3, 1, 2].sort((x: Int, y: Int) => x - y)
Console.log(sorted.join(","))
Console.log(Array.isArray([1]), Array.isArray("x"), Array.isArray(3))
Console.log(Array.of(7, 8).join(","))
"#,
        "4 4\n2 1 true false\n2-3\n6 1,2,3,4,5,6\n3,2,1\n1,2,3\n3 1,2\n0,1,2\n0 1,2\n2,4,6,8,10\n2,4\n15\nv1\nv2\nv3\nv4\nv5\n4 3\ntrue true\n1,2,3,4\n1,10,2,20\n1,2,3\ntrue false false\n7,8\n",
    );
}

#[test]
fn parity_stdlib_array_edge_methods_and_negative_from_index() {
    assert_parity(
        "stdlib-array-edges",
        r#"import { Console } from "std/process"

let a = [1, 2, 3, 4]
Console.log(a.copyWithin(1, 2).join(","))
Console.log([1, 2, 3, 4].copyWithin(-2, 0, 2).join(","))
Console.log([1, 2, 3, 4].findLast((x: Int) => x < 3), [1, 2, 3, 4].findLastIndex((x: Int) => x < 3))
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
Console.log(Array.from([1, 2], (x: Int) => x * 10).join(","))
"#,
        "1,3,4,4\n1,2,1,2\n2 1\n1,2,9\n1,2,3,4 1,8,9,4\n1,2,3,4,5\n2\n1,8,3\n2 0 false\n1,2\n10,20\n",
    );
}

#[test]
fn parity_stdlib_string_well_formed_and_error_fields() {
    assert_parity(
        "stdlib-string-wellformed-error",
        r#"import { Console } from "std/process"

Console.log("abc".isWellFormed(), "a💡".isWellFormed(), "".isWellFormed())
Console.log("a💡".toWellFormed())
let root = new Error("root")
let e = new Error("outer", root)
Console.log(e.message, e.name, e.toString())
Console.log(e.cause == root, e.cause?.message)
e.name = "Custom"
e.message = "changed"
e.cause = undefined
Console.log(e.name, e.message, e.toString(), e.cause == undefined)
e.name = ""
Console.log("[" + e.toString() + "]")
e.message = ""
Console.log("[" + e.toString() + "]")
e.name = "Custom"
Console.log(e.toString(), new Error().toString())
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
Console.log(m.size, m.has("a"), m.has("c"), m.get("a"))
m.set("a", 9)
Console.log(m.get("a"), m.size)
let acc = ""
m.forEach((v: Int, k: String) => {
  acc += k + "=" + v.toString() + ";"
})
Console.log(acc)
Console.log(m.delete("a"), m.has("a"), m.size)
m.clear()
Console.log(m.size)
let s = new Set()
s.add(1)
s.add(2)
s.add(2)
Console.log(s.size, s.has(1), s.has(3))
let sum = 0
s.forEach((v: Int) => {
  sum += v
})
Console.log(sum)
Console.log(s.delete(1), s.size)
s.clear()
Console.log(s.size)
"#,
        "2 true false 1\n9 2\na=9;b=2;\ntrue false 1\n0\n2 true false\n3\ntrue 1\n0\n",
    );
}

#[test]
fn parity_stdlib_math_and_json() {
    assert_parity(
        "stdlib-math-json",
        r#"import { Console } from "std/process"
import { Math, JSON } from "std/utils"

Console.log(
  Math.abs(-4.5),
  Math.floor(3.9),
  Math.ceil(3.1),
  Math.round(2.5),
  Math.trunc(-3.9)
)
Console.log(Math.min(3.0, 7.0, 2.0), Math.max(3.0, 7.0, 2.0))
Console.log(Math.pow(2.0, 8.0), Math.sqrt(81.0), Math.sign(-7.0), Math.imul(3, 4), Math.clz32(1))
Console.log(JSON.stringify("hi"))
Console.log(JSON.stringify([1, "a", true]))
Console.log(JSON.parse("42"), JSON.parse("\"ok\""))
"#,
        "4.5 3 4 3 -3\n2 7\n256 9 -1 12 31\n\"hi\"\n[1,\"a\",true]\n42 ok\n",
    );
}

#[test]
fn parity_math_imul_uses_signed_int32_wraparound() {
    assert_parity(
        "math-imul-int32-wraparound",
        r#"import { Console } from "std/process"
import { Math } from "std/utils"

Console.log(Math.imul(0xffffffff, 5))
Console.log(Math.imul(0x100000001, 2))
Console.log(Math.imul(0x7fffffff, 2))
Console.log(Math.imul(0x80000000, -1))
"#,
        "-5\n2\n-2\n-2147483648\n",
    );
}

#[test]
fn parity_stdlib_binary_typed_arrays_and_dataview() {
    assert_parity(
        "stdlib-binary",
        r#"import { Console } from "std/process"
import { ArrayBuffer, DataView, Uint8Array, Int32Array, Float64Array } from "std/binary"

let buf = new ArrayBuffer(16)
Console.log(buf.byteLength)
let dv = new DataView(buf)
dv.setInt16(0, 258, true)
Console.log(dv.getInt16(0, true), dv.getInt16(0, false))
dv.setInt32(4, -123456, true)
Console.log(dv.getInt32(4, true))
dv.setInt32(4, -123456, false)
Console.log(dv.getInt32(4, false))
dv.setFloat64(8, 1.5, true)
Console.log(dv.getFloat64(8, true))
dv.setFloat64(8, 1.5, false)
Console.log(dv.getFloat64(8, false))
let u8 = new Uint8Array([1, 2, 3, 4])
Console.log(u8[0], u8[1], u8.length, u8.byteLength, u8.byteOffset)
let i32 = new Int32Array([1, -2, 123456])
Console.log(i32[0], i32[1], i32[2], i32.length)
let f64 = new Float64Array([1.5, 2.5])
Console.log(f64[0], f64[1], f64.length)
"#,
        "16\n258 513\n-123456\n-123456\n1.5\n1.5\n1 2 4 4 0\n1 -2 123456 3\n1.5 2.5 2\n",
    );
}

#[test]
fn parity_console_log_zero_and_multiple_arguments() {
    assert_parity(
        "console-args",
        r#"import { Console } from "std/process"

Console.log()
Console.log("a")
Console.log("a", 1, true)
Console.log("x", undefined, null)
"#,
        "\na\na 1 true\nx undefined null\n",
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

Console.log(counter, base, twice(base))
bump(7)
Console.log(counter)
Console.log(wildcardCounter)
wildcardBump(3)
Console.log(wildcardCounter)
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
Console.log(Counter.bump(7))
Counter.reset()
Console.log(Counter.value)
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
Console.log(match (n) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  (x: Int) => "number",
  _ => "other",
})
Console.log(match (s) {
  (dog: Dog) => "dog",
  (named: Named) => "named",
  "hi" => "string",
  _ => "other",
})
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
Console.log(same, same.toString(), diff, diff.toString(), neq, neq.toString())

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
      Console.log("replaced:" + text)
    }
  }
}

@Replace
export function greet(text: String) {
  Console.log("original:" + text)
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
  target.getBody().statements.push(quote { Console.log("injected"); })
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
  Console.log("traced body")
}

@Remove
export function removed(): void {
  Console.log("removed body")
}

@TraceAsync
export function tracedAsync(): void {
  Console.log("traced async body")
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
  target.getBody().statements.push(quote { Console.log("injected"); })
}
"#,
            ),
            (
                "main.tsp",
                r#"import { InjectLog } from "./macros"
import { Console } from "std/process"

@InjectLog
export function run(): void {
  Console.log("cross module body")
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
/// function, the matched overload, `Console.log` and a trap-prone read whose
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

Console.log(items[0].toString())
Console.log(liveShakenFunction().toString())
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

Console.log("init ran")

export function unusedInitHelper(): Int { return 1 }
"#,
            ),
            (
                "main.tsp",
                r#"import { Console } from "std/process"
import "./dead"
import { usedAdd } from "./math"
import "./init"

Console.log(usedAdd(20, 22).toString())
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
