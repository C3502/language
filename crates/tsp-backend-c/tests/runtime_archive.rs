//! Exercise native direct calls and startup hooks through the modular archive.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsp_backend_c::{compile_model_to_c, compile_source_to_binary, NativeOptions};
use tsp_sema::SemanticModel;

struct Binary(PathBuf);

impl Binary {
    fn build(source: &str) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "tsp-archive-test-{}-{id}{}",
            std::process::id(),
            std::env::consts::EXE_SUFFIX,
        ));
        let binary = Self(path);
        compile_source_to_binary(
            source,
            binary.path(),
            &NativeOptions {
                opt_level: 3,
                sanitize: false,
                use_boehm_gc: Some(false),
                interrupt: None,
            },
        )
        .expect("native compilation through the archived runtime");
        binary
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn stdout(&self) -> String {
        let output = Command::new(self.path()).output().expect("execute binary");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("UTF-8 output")
    }
}

impl Drop for Binary {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
    }
}

fn assert_no_optional_builtins(binary: &Binary) {
    let bytes = fs::read(binary.path()).expect("read executable");
    for marker in [
        b"Date.parse".as_slice(),
        b"Json.stringify",
        b"Base64.decode",
        b"Math.clamp",
        b"RegExp.parse",
        b"Timer.setTimeout",
        b"Process.getCurrentProcess",
        b"Promise.withResolvers",
    ] {
        assert!(
            !bytes.windows(marker.len()).any(|window| window == marker),
            "unused builtin survived linking: {}",
            String::from_utf8_lossy(marker),
        );
    }
}

#[test]
fn console_calls_directly_and_dead_strips_unrelated_features() {
    let source = "import { Console } from \"std/process\"\nConsole.info(\"hello\")\n";
    let c = compile_model_to_c(&SemanticModel::analyze_file("hello.tsp", source));
    assert!(!c.diagnostics.has_errors());
    assert!(c.code.contains("= tsp_console_info(1u,"));
    assert!(!c.code.contains("tsp_call_builtin_name"));

    let binary = Binary::build(source);
    assert_eq!(binary.stdout(), "hello\n");
    assert_no_optional_builtins(&binary);
}

#[test]
fn ordering_comparisons_do_not_pull_optional_runtime_modules() {
    let source = r#"
import { Console } from "std/process"
import { Ordering } from "std/operator"
const one: Int = 1
const two: Int = 2
const left: String = "a"
const right: String = "b"
Console.info((one.compareTo(two) == Ordering.Less).toString())
Console.info((left.compareTo(right) == Ordering.Less).toString())
"#;
    let binary = Binary::build(source);
    assert_eq!(binary.stdout(), "true\ntrue\n");
    assert_no_optional_builtins(&binary);
}

#[test]
fn first_class_console_and_timer_work_without_eager_promise_initialization() {
    let binary = Binary::build(
        r#"
import { Console } from "std/process"
import { Timer } from "std/async"
const log = Console.info
log("before")
function fire(): void { log("timer") }
Timer.setTimeout(1, fire)
"#,
    );
    assert_eq!(binary.stdout(), "before\ntimer\n");
}

#[test]
fn interval_iteration_and_string_methods_do_not_pull_regexp() {
    let binary = Binary::build(
        r#"
import { Console } from "std/process"
import { Timer } from "std/async"
const text: String = "tick"
for await (const tick of Timer.interval(0)) {
  Console.info(text.toUpperCase() + ":" + tick.toString())
  break
}
"#,
    );
    assert_eq!(binary.stdout(), "TICK:0\n");
    let bytes = fs::read(binary.path()).expect("read executable");
    let marker = b"RegExp.parse";
    assert!(
        !bytes.windows(marker.len()).any(|window| window == marker),
        "Timer/iterator/String code pulled in RegExp.parse",
    );
}
