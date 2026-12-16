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
fn parity_floating_point_arithmetic() {
    assert_parity(
        "floats",
        r#"import { Console } from "std/process"

function half(n: Number): Number {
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
fn parity_bigint_arithmetic() {
    assert_parity(
        "bigint",
        r#"import { Console } from "std/process"

function main(): void {
  let a = 0n
  let b = 42n
  let c = -100n
  let d = 1_000_000n
  let h = 0xffn
  Console.log(a.toString())
  Console.log(b.toString())
  Console.log(c.toString())
  Console.log(d.toString())
  Console.log(h.toString())
  Console.log((b + 8n).toString())
  Console.log((d - 1n).toString())
  Console.log((6n * 7n).toString())
  Console.log((100n / 3n).toString())
  Console.log((100n % 3n).toString())
  Console.log((2n ** 10n).toString())
  Console.log((h & 0x0fn).toString())
  Console.log((1n << 8n).toString())
  Console.log((b == 42n).toString())
  Console.log((b < 100n).toString())
  Console.log((b != 42n).toString())
}

main()
"#,
        "0\n42\n-100\n1000000\n255\n50\n999999\n42\n33\n1\n1024\n15\n256\ntrue\ntrue\nfalse\n",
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
  constructor(public n: Number) {}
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
  first: Number,
  second: Number = 5,
  ...rest: Number[]
): String {
  return first.toString() + ":" + second.toString() + ":" + rest.length.toString()
}

function destructured([a, , b = 9, ...rest]: Number[]): String {
  return a.toString() + ":" + b.toString() + ":" + rest.length.toString()
}

function addPair([a, b]: Number[]): Number {
  return a + b
}

function scale(base: Number, factor?: Number): Number {
  let chosen = factor ? factor : 1
  return base * chosen
}

function divide(value: Number, factor: Number = 2): Number {
  return value / factor
}

function sumAll(base: Number, ...nums: Number[]): Number {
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

function double(x: Number): Number {
  return x * 2
}

function apply(x: Number, fn: (n: Number) => Number): Number {
  return fn(x)
}

function makeCounter(start: Number): () => Number {
  let count = start
  return () => {
    count += 1
    return count
  }
}

function makeAdder(a: Number): (b: Number) => Number {
  return (b: Number) => a + b
}

function runThunk(fn: () => Number): Number {
  return fn()
}

let c = makeCounter(10)
Console.log(c().toString() + " " + c().toString() + " " + c().toString())
Console.log(makeAdder(7)(8).toString())
Console.log(apply(21, double).toString())
let base = 5
Console.log(runThunk { base * base }.toString())
let cube = (n: Number) => {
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
  static count: Number = 10

  constructor(public name: String) {
    Animal.count += 1
  }

  speak(): String {
    return "..."
  }

  static total(): Number {
    return Animal.count
  }
}

class Dog extends Animal {
  private _energy: Number = 5

  constructor(name: String, public breed: String) {
    super(name)
  }

  override speak(): String {
    return this.name + ":" + super.speak() + ":woof"
  }

  get energy(): Number {
    return this._energy
  }

  set energy(v: Number) {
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
  Make(left: Number, right: Number),
}

class Point {
  constructor(public x: Number, public y: Number) {}
  sum(): Number {
    return this.x + this.y
  }
}

class Point3D extends Point {
  constructor(x: Number, y: Number, public z: Number) {
    super(...[x, y])
  }
  total(): Number {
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
  Some(value: Number),
  None(),
}

function unwrapOr(opt: Option, fallback: Number): Number {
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

function classify(n: Number): String {
  return match (n) {
    (1 || 2) => "small",
    x if (x > 10) => {
      Console.log("big")
      yield "big:" + x.toString()
    }
    x => "num:" + x.toString(),
  }
}

function describe(xs: Number[]): Number {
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
  export function inc(step: Number): Number {
    value += step
    return value
  }
  export namespace Inner {
    export const factor = 3
    export function triple(n: Number): Number {
      return n * factor
    }
  }
}

namespace Counter {
  export let extra = 1
  export function bumpExtra(step: Number): Number {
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
  constructor(public limit: Number) {}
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

function work(): Number {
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

async function run(): Promise<Number> {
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
  Promise.resolve(1).then((v: Number) => {
    order = order + "a"
  })
  order = order + "sync"
  await Promise.resolve()
  Console.log(order)

  let chained = Promise.resolve(10)
    .then((v: Number) => v + 5)
    .then((v: Number) => v * 2)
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

  let pending = Promise.withResolvers<Number>()
  pending.resolve(11)
  Console.log((await pending.promise).toString())
}

await main()
"#,
        "3 6\n9\nF5R\n4\n11\n",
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
  setTimeout(() => {
    order = order + "late"
  }, 20)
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
  constructor(message: String, public code: Number) {
    super(message)
  }
}

class AuthError extends Error {
  constructor(message: String) {
    super(message)
  }
}

async function fetchUrl(kind: Number): Promise<String, Error> {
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

async function runCase(kind: Number): Promise<String> {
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

let bn = new Box<Number>(1)
let bs = new Box<String>("hi")
Console.log((bn instanceof Box<Number>).toString() + " " + (bn instanceof Box<String>).toString())
Console.log((bs instanceof Box<String>).toString() + " " + (bs instanceof Box<Number>).toString())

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
  constructor(public x: Number, public y: Number) {}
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
  a(): Number {
    return 1
  }
}

class B {
  b(): Number {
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

export function add(a: Number, b: Number): Number {
  return a + b
}

export function bump(delta: Number): Number {
  counter += delta
  return counter
}

export function current(): Number {
  return counter
}

export default function triple(n: Number): Number {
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
  Some(value: Number),
  None(),
}

export class Point {
  constructor(public x: Number, public y: Number) {}

  sum(): Number {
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
  constructor(x: Number, y: Number, public z: Number) {
    super(x, y)
  }

  override sum(): Number {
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

export function twice(n: Number): Number {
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
  constructor(public value: Number) {}

  doubled(): Number {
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
Console.log(String(42), String(3.5), String(true), String(null), String(undefined))
Console.log(String(BigInt(255)))
Console.log("abc".length, "abc".toString())
"#,
        "Hello World\n[hi  ] [  hi]\n5 e 104 o\n2 3\ntrue true true\nell lo el\nabc ABC\nababab\n00042 ab**\n3 a|b|c\nhell0 world\nhell0 w0rld\nab!?\n42 3.5 true null undefined\n255\n3 abc\n",
    );
}

#[test]
fn parity_stdlib_number_bigint_symbol_object_error_weakref() {
    assert_parity(
        "stdlib-values",
        r#"import { Console } from "std/process"
import { Error, WeakRef } from "std"

Console.log(
  Number.isNaN(Number.NaN),
  Number.isNaN(0),
  Number.isFinite(1.5),
  Number.isFinite(Number.POSITIVE_INFINITY)
)
Console.log(Number.isInteger(2.0), Number.isInteger(2.5))
Console.log(Number.parseInt("ff", 16), Number.parseFloat("3.25"))
let n: number = 255
Console.log(n.toString(16), n.toString(2))
let f: number = 3.14159
Console.log(f.toFixed(2))
let b = BigInt(255)
Console.log(b.toString(16), b.toString(10))
let s1 = Symbol("tag")
let s2 = Symbol("tag")
Console.log(s1 == s2, s1 == s1, s1.description)
Console.log(Symbol.iterator == Symbol.iterator)
let e = new Error("boom")
Console.log(e.message, e.name, e.toString())
let w = new WeakRef("kept")
Console.log(w.deref())
Console.log(Object.is(0.0, -0.0), Object.is(0.0, 0.0), Object.is(Number.NaN, Number.NaN))
"#,
        "true false true false\ntrue false\n255 3.25\nff 11111111\n3.14\nff 255\nfalse true tag\ntrue\nboom Error Error: boom\nkept\nfalse true true\n",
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
let doubled = nums.map((x: number) => x * 2)
Console.log(doubled.join(","))
let evens = nums.filter((x: number) => x % 2 == 0)
Console.log(evens.join(","))
Console.log(nums.reduce((acc: number, x: number) => acc + x, 0))
nums.forEach((x: number) => Console.log("v" + x.toString()))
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
"#,
        "4 4\n2 1 true false\n2-3\n6 1,2,3,4,5,6\n3,2,1\n1,2,3\n3 1,2\n0,1,2\n0 1,2\n2,4,6,8,10\n2,4\n15\nv1\nv2\nv3\nv4\nv5\n4 3\ntrue true\n1,2,3,4\n1,10,2,20\n1,2,3\ntrue false false\n7,8\n",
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
m.forEach((v: number, k: string) => {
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
s.forEach((v: number) => {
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
Console.log(Math.min(3, 7, 2), Math.max(3, 7, 2))
Console.log(Math.pow(2, 8), Math.sqrt(81), Math.sign(-7), Math.imul(3, 4), Math.clz32(1))
Console.log(JSON.stringify("hi"))
Console.log(JSON.stringify([1, "a", true]))
Console.log(JSON.parse("42"), JSON.parse("\"ok\""))
"#,
        "4.5 3 4 3 -3\n2 7\n256 9 -1 12 31\n\"hi\"\n[1,\"a\",true]\n42 ok\n",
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
export function bump(delta: Number): Number {
  counter += delta
  return counter
}
export function twice(n: Number): Number {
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
  export function bump(step: Number): Number {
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
  constructor(public value: number) {}
  equals(other: Box): boolean { return this.value == other.value }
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
