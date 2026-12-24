use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tsp_backend_native::emit_module;

fn run_native(llvm_ir: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let stem = std::env::temp_dir().join(format!(
        "tsp-backend-native-int-float-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    let ir_path = stem.with_extension("ll");
    let binary_path = if cfg!(windows) {
        stem.with_extension("exe")
    } else {
        stem.with_extension("bin")
    };

    std::fs::write(&ir_path, llvm_ir).expect("should write generated LLVM IR");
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
    let assembly = emit_module(source, Path::new("native-int-float.tsp")).unwrap();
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

fn assert_native_trap(source: &str) {
    let assembly = emit_module(source, Path::new("native-int-float-trap.tsp")).unwrap();
    let Some(output) = run_native(&assembly) else {
        return;
    };
    let stdout = normalize_stdout(&output.stdout);
    assert!(
        !output.status.success(),
        "expected a Trap exit, but the binary succeeded\nstdout:\n{stdout}"
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout.contains("Trap"),
        "expected a Trap diagnostic on stdout, got:\n{stdout}"
    );
}

#[test]
fn runs_native_int_float_and_stdlib_1_15_5_semantics() {
    assert_native_stdout(
        r#"import { Console } from "std/process"
import { Error } from "std"

Console.info(7 / 2, -7 / 2)
Console.info(5 & 3, 5 | 2, 5 ^ 1, ~5, 1 << 3, -8 >> 1, 1 >>> 63)
Console.info((42).toFloat(), (7.9).toInt(), (16777217.0).toFloat32())
Console.info(
  Float.getNaN().isNaN(),
  Float.getPositiveInfinity().isFinite(),
  Float.getNegativeInfinity().isNaN(),
  (3.0).isInteger(),
  (3.5).isInteger()
)
Console.info((await Int.parse("101xyz", 2)).toString())
Console.info((await Float.parse(" -1.25e2ms")).toString())
let expression = await RegExp.parse("a")
Console.info(expression != null, RegExp.escape("a+b[c]"))
Console.info("abc".charCodeAt(0), "abc".codePointAt(1))
Console.info("abc".charCodeAt(3), "abc".codePointAt(-1))

async function rejects_int(): Promise<Boolean, Error> {
  try {
    await Int.parse("oops")
    return false
  } catch (error) {
    return true
  }
}

async function rejects_int_overflow(): Promise<Boolean, Error> {
  try {
    await Int.parse("9223372036854775808")
    return false
  } catch (error) {
    return true
  }
}

async function rejects_float(): Promise<Boolean, Error> {
  try {
    await Float.parse("oops")
    return false
  } catch (error) {
    return true
  }
}

async function rejects_regexp(): Promise<Boolean, Error> {
  try {
    await RegExp.parse("[")
    return false
  } catch (error) {
    return true
  }
}

async function rejects_regexp_flags(): Promise<Boolean, Error> {
  try {
    await RegExp.parse("a", "gg")
    return false
  } catch (error) {
    return true
  }
}

Console.info(
  await rejects_int(),
  await rejects_int_overflow(),
  await rejects_float(),
  await rejects_regexp(),
  await rejects_regexp_flags()
)
"#,
        "3 -3\n1 7 4 -6 8 -4 0\n42 7 16777216\ntrue false false true false\n5\n-125\ntrue a\\+b\\[c\\]\n97 98\nundefined undefined\ntrue true true true true\n",
    );
}

#[test]
fn traps_on_int_division_by_zero() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(1 / 0)
"#,
    );
}

#[test]
fn traps_on_int_min_divided_by_negative_one() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Int.getMinValue() / -1)
"#,
    );
}

#[test]
fn traps_on_int_min_remainder_negative_one() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Int.getMinValue() % -1)
"#,
    );
}

#[test]
fn traps_on_int_addition_overflow() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Int.getMaxValue() + 1)
"#,
    );
}

#[test]
fn traps_on_int_multiplication_overflow() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Int.getMaxValue() * 2)
"#,
    );
}

#[test]
fn traps_on_int8_conversion_overflow() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info((128).toInt8())
"#,
    );
}

#[test]
fn traps_on_float_to_int_invalid_values() {
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Float.getNaN().toInt())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info(Float.getPositiveInfinity().toInt())
"#,
    );
    assert_native_trap(
        r#"import { Console } from "std/process"

Console.info((1e20).toInt())
"#,
    );
}

#[test]
fn runs_fixed_width_and_float32_conversions() {
    assert_native_stdout(
        r#"import { Console } from "std/process"

let i8: Int.Int8 = await Int.Int8.parse("7f", 16)
let u16: Int.UInt16 = await Int.UInt16.parse("65535")
let f32: Float.Float32 = await Float.Float32.parse("1.5")
Console.info(
  Int.Int8.getMinValue(),
  Int.Int8.getMaxValue(),
  i8.toInt(),
  i8.toFloat(),
  u16.toString(16),
  f32.toFloat(),
  f32.toInt()
)
"#,
        "-128 127 127 127 ffff 1.5 1\n",
    );
}
