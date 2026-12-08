use std::path::Path;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::process::{Command, Stdio};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tsp_backend_native::emit_module;

fn run_native(assembly: &str) -> Option<std::process::Output> {
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = assembly;
        return None;
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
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
        let assembly_path = stem.with_extension("s");
        let binary_path = stem.with_extension("bin");

        std::fs::write(&assembly_path, assembly).expect("should write the generated assembly");
        let link = Command::new("cc")
            .arg(&assembly_path)
            .arg("-o")
            .arg(&binary_path)
            .output();
        let _ = std::fs::remove_file(&assembly_path);

        let link = match link {
            Ok(link) => link,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipping native integration assertion: `cc` was not found");
                let _ = std::fs::remove_file(&binary_path);
                return None;
            }
            Err(error) => panic!("failed to run cc: {error}"),
        };
        if !link.status.success() {
            let _ = std::fs::remove_file(&binary_path);
            panic!(
                "cc failed with {}\nstderr:\n{}",
                link.status,
                String::from_utf8_lossy(&link.stderr)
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
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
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
fn runs_bigint_literals_and_ops() {
    assert_native_stdout(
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
fn runs_call_with_more_arguments_than_parameters_is_rejected() {
    let source = r#"import { Console } from "std/process"

function one(a): void {
  Console.log(a)
}

function main(): void {
  one(1, 2)
}

main()
"#;
    let result = tsp_backend_native::emit_module(source, Path::new("in-memory-test.tsp"));
    assert!(result.is_err(), "expected a diagnostic, got assembly");
    let diagnostics = result.unwrap_err();
    assert!(
        diagnostics
            .iter()
            .any(|d| d.to_string().contains("实参多于形参")),
        "unexpected diagnostics: {diagnostics:?}"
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
fn match_with_block_arm_body_is_rejected() {
    let source = r#"import { Console } from "std/process"

function main(): void {
  let r = match (3) {
    3 => {
      Console.log("hit")
    }
  }
  Console.log(r)
}

main()
"#;
    let result = tsp_backend_native::emit_module(source, Path::new("in-memory-test.tsp"));
    assert!(result.is_err(), "expected a diagnostic, got assembly");
    let diagnostics = result.unwrap_err();
    assert!(
        diagnostics.iter().any(|d| d.to_string().contains("块体")),
        "unexpected diagnostics: {diagnostics:?}"
    );
}
