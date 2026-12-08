use std::path::Path;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::process::Command;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::time::{SystemTime, UNIX_EPOCH};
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

        let output = Command::new(&binary_path).output();
        let _ = std::fs::remove_file(&binary_path);

        Some(output.expect("the linked binary should be executable"))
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
