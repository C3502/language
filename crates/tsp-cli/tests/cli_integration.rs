//! End-to-end integration tests for the `tsp` command-line interface.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(unix)]
use std::time::Instant;
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "tsp-cli-test-{label}-{}-{timestamp}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, contents).expect("write test source file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn tsp(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(args)
        .output()
        .expect("execute tsp CLI")
}

fn tsp_in(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(directory)
        .args(args)
        .output()
        .expect("execute tsp CLI in directory")
}

fn write_project_file(root: &Path, relative: &str, contents: &str) -> PathBuf {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create project subdirectory");
    }
    fs::write(&path, contents).expect("write project file");
    path
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn assert_success(output: &Output, label: &str) {
    assert!(
        output.status.success(),
        "{label} failed with {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    );
}

fn assert_failure(output: &Output, label: &str) {
    assert!(
        !output.status.success(),
        "{label} unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

fn as_str(path: &Path) -> &str {
    path.to_str().expect("temporary test path is UTF-8")
}

fn assert_same_path(actual: &serde_json::Value, expected: &Path) {
    assert_eq!(
        actual
            .as_str()
            .expect("expected path string in JSON output")
            .replace('\\', "/"),
        as_str(expected).replace('\\', "/")
    );
}

#[cfg(unix)]
#[test]
fn native_compile_sigint_interrupts_external_compiler_promptly() {
    let dir = TempDir::new("sigint-compile");
    let temp_path = dir.path().to_path_buf();
    let source = dir.write("slow.tsp", HELLO_SOURCE);
    let marker = dir.path().join("cc-started");
    let pid_file = dir.path().join("cc-pid");
    let cc = dir.path().join("fake-cc.sh");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo fake-cc; exit 0; fi\necho $$ > \"{}\"\necho started > \"{}\"\nexec sleep 30\n",
            pid_file.display(),
            marker.display()
        ),
    )
    .expect("write fake compiler");
    let mut permissions = fs::metadata(&cc).expect("stat fake compiler").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&cc, permissions).expect("chmod fake compiler");

    let child = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(["run", as_str(&source), "--target", "native"])
        .env("CC", as_str(&cc))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn tsp");
    for _ in 0..100 {
        if marker.is_file() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(marker.is_file(), "fake compiler never started");
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let started = Instant::now();
    let sent = unsafe { kill(child.id() as i32, 2) };
    assert_eq!(sent, 0, "failed to send SIGINT");
    let output = child.wait_with_output().expect("wait for tsp");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "compile interruption took {:?}\nstderr:\n{}",
        started.elapsed(),
        text(&output.stderr)
    );
    assert_eq!(
        output.status.code(),
        Some(130),
        "stderr:\n{}",
        text(&output.stderr)
    );
    let compiler_pid = fs::read_to_string(&pid_file)
        .expect("fake compiler pid marker")
        .trim()
        .parse::<i32>()
        .expect("fake compiler pid");
    let still_running = unsafe {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        kill(compiler_pid, 0) == 0
    };
    assert!(!still_running, "fake compiler survived interruption");
    drop(dir);
    assert!(
        !temp_path.exists(),
        "temporary compile directory was not removed"
    );
}

#[cfg(unix)]
#[test]
fn native_build_sigint_interrupts_external_compiler_promptly() {
    let dir = TempDir::new("sigint-build");
    let source = dir.write("slow.tsp", HELLO_SOURCE);
    let marker = dir.path().join("cc-started");
    let pid_file = dir.path().join("cc-pid");
    let cc = dir.path().join("fake-cc.sh");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo fake-cc; exit 0; fi\n\
             echo $$ > \"{}\"\necho started > \"{}\"\nexec sleep 30\n",
            pid_file.display(),
            marker.display()
        ),
    )
    .expect("write fake compiler");
    let mut permissions = fs::metadata(&cc).expect("stat fake compiler").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&cc, permissions).expect("chmod fake compiler");

    let child = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(["build", as_str(&source), "--target", "native", "--force"])
        .env("CC", as_str(&cc))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn tsp");
    for _ in 0..100 {
        if marker.is_file() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(marker.is_file(), "fake compiler never started");
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    assert_eq!(unsafe { kill(child.id() as i32, 2) }, 0);
    let output = child.wait_with_output().expect("wait for tsp");
    assert_eq!(
        output.status.code(),
        Some(130),
        "stderr:\n{}",
        text(&output.stderr)
    );
    let compiler_pid = fs::read_to_string(&pid_file)
        .expect("fake compiler pid marker")
        .trim()
        .parse::<i32>()
        .expect("fake compiler pid");
    assert_ne!(
        unsafe { kill(compiler_pid, 0) },
        0,
        "fake compiler survived interruption"
    );
}

const HELLO_SOURCE: &str = r#"
import { Console } from "std/process"

function main(): void {
  Console.info("hello from tsp")
}

main()
"#;

const SEMANTIC_ERROR_SOURCE: &str = r#"
const value: Int = "not an integer"
"#;

const CONDITIONAL_TARGET_SOURCE: &str = r#"
import { Console } from "std/process"
import { Platform, PlatformTarget, Architecture, ArchitectureTarget } from "std"

@Platform(PlatformTarget.Linux)
@Architecture(ArchitectureTarget.X64)
function targetName(): String {
  return "linux-x64"
}

@Platform(PlatformTarget.MacOS)
@Architecture(ArchitectureTarget.ARM64)
function targetName(): String {
  return "macos-arm64"
}

function main(): void {
  Console.info(targetName())
}

main()
"#;

#[test]
fn lex_and_parse_cover_success_diagnostics_and_missing_files() {
    let dir = TempDir::new("lex-parse");
    let source = dir.write("ok.tsp", HELLO_SOURCE);

    let lex = tsp(&["lex", as_str(&source)]);
    assert_success(&lex, "lex");
    let lex_stdout = text(&lex.stdout);
    assert!(lex_stdout.contains("Keyword(import)"), "{lex_stdout}");
    assert!(lex_stdout.contains("Ident"), "{lex_stdout}");
    assert!(lex_stdout.contains("Eof"), "{lex_stdout}");

    let parse = tsp(&["parse", as_str(&source)]);
    assert_success(&parse, "parse");
    let parse_stdout = text(&parse.stdout);
    assert!(
        parse_stdout.contains("3 top-level item(s)"),
        "{parse_stdout}"
    );
    assert!(
        parse_stdout.contains("import declaration"),
        "{parse_stdout}"
    );
    assert!(
        parse_stdout.contains("function declaration"),
        "{parse_stdout}"
    );
    assert!(
        parse_stdout.contains("expression statement"),
        "{parse_stdout}"
    );

    let debug_ast = tsp(&["parse", as_str(&source), "--debug-ast"]);
    assert_success(&debug_ast, "parse --debug-ast");
    assert!(text(&debug_ast.stdout).contains("items: ["));

    let bad_lex_source = dir.write("bad-lex.tsp", "const value = \"unterminated\n");
    let bad_lex = tsp(&["lex", as_str(&bad_lex_source)]);
    assert_failure(&bad_lex, "lex with unterminated string");
    assert!(
        text(&bad_lex.stderr).contains("string literal cannot contain a line break"),
        "{}",
        text(&bad_lex.stderr)
    );

    let bad_parse_source = dir.write("bad-parse.tsp", "function main(: void {}\n");
    let bad_parse = tsp(&["parse", as_str(&bad_parse_source)]);
    assert_failure(&bad_parse, "parse with syntax error");
    assert!(
        text(&bad_parse.stderr).contains("expected a binding pattern"),
        "{}",
        text(&bad_parse.stderr)
    );

    let missing = dir.path().join("missing.tsp");
    let missing_lex = tsp(&["lex", as_str(&missing)]);
    assert_failure(&missing_lex, "lex missing file");
    assert_eq!(missing_lex.status.code(), Some(1));
    assert!(
        text(&missing_lex.stderr).contains("failed to read"),
        "{}",
        text(&missing_lex.stderr)
    );
}

#[test]
fn check_reports_semantic_and_lowering_errors_and_supports_json() {
    let dir = TempDir::new("check");
    let valid = dir.write("valid.tsp", HELLO_SOURCE);
    let semantic = dir.write("semantic.tsp", SEMANTIC_ERROR_SOURCE);
    let lowering = dir.write("lowering.tsp", "const loaded = import(\"./lib\")\n");
    dir.write("lib.tsp", "export const value: Int = 7\n");

    let ok = tsp(&["check", as_str(&valid)]);
    assert_success(&ok, "check valid source");
    let ok_stdout = text(&ok.stdout);
    assert!(ok_stdout.contains("0 errors"), "{ok_stdout}");
    assert!(text(&ok.stderr).is_empty(), "{}", text(&ok.stderr));

    let ok_json = tsp(&["check", "--json", as_str(&valid)]);
    assert_success(&ok_json, "check --json valid source");
    let ok_payload: serde_json::Value =
        serde_json::from_slice(&ok_json.stdout).expect("check --json emits valid JSON");
    assert_eq!(ok_payload["success"], true);
    assert_eq!(ok_payload["errorCount"], 0);
    assert_eq!(ok_payload["warningCount"], 0);
    assert_eq!(ok_payload["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_same_path(&ok_payload["file"], &valid);

    let semantic_out = tsp(&["check", as_str(&semantic)]);
    assert_failure(&semantic_out, "check semantic error");
    assert_eq!(semantic_out.status.code(), Some(1));
    assert!(
        text(&semantic_out.stderr).contains("error[E3055]"),
        "{}",
        text(&semantic_out.stderr)
    );
    assert!(!text(&semantic_out.stdout).contains("0 errors"));

    let lowering_out = tsp(&["check", as_str(&lowering)]);
    assert_failure(&lowering_out, "check lowering error");
    assert_eq!(lowering_out.status.code(), Some(1));
    assert!(
        text(&lowering_out.stderr).contains("error[E5004]"),
        "{}",
        text(&lowering_out.stderr)
    );
    assert!(!text(&lowering_out.stdout).contains("0 errors"));

    let lowering_json = tsp(&["check", "--json", as_str(&lowering)]);
    assert_failure(&lowering_json, "check --json lowering error");
    assert_eq!(lowering_json.status.code(), Some(1));
    let payload: serde_json::Value =
        serde_json::from_slice(&lowering_json.stdout).expect("check --json emits valid JSON");
    assert_eq!(payload["success"], false);
    assert_eq!(payload["errorCount"], 1);
    assert_eq!(payload["warningCount"], 0);
    assert_same_path(&payload["file"], &lowering);
    let diagnostic = &payload["diagnostics"][0];
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(diagnostic["code"], "E5004");
    assert!(
        diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains("dynamic `import(\"./lib\")`")),
        "{diagnostic}"
    );
    assert_eq!(diagnostic["labels"][0]["primary"], true);
    assert_same_path(&diagnostic["labels"][0]["file"], &lowering);
    assert_eq!(diagnostic["labels"][0]["line"], 1);
    assert_eq!(diagnostic["labels"][0]["column"], 16);

    let semantic_json = tsp(&["check", "--json", as_str(&semantic)]);
    assert_failure(&semantic_json, "check --json semantic error");
    let payload: serde_json::Value =
        serde_json::from_slice(&semantic_json.stdout).expect("check --json emits valid JSON");
    assert_eq!(payload["success"], false);
    assert_eq!(payload["errorCount"], 1);
    assert_eq!(payload["diagnostics"][0]["code"], "E3055");

    let missing = dir.path().join("missing.tsp");
    let missing_json = tsp(&["check", "--json", as_str(&missing)]);
    assert_failure(&missing_json, "check --json missing file");
    assert_eq!(missing_json.status.code(), Some(1));
    let payload: serde_json::Value =
        serde_json::from_slice(&missing_json.stdout).expect("missing-file JSON is valid");
    assert_eq!(payload["success"], false);
    assert_eq!(payload["errorCount"], 0);
    assert!(
        payload["error"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "{payload}"
    );
}

#[test]
fn check_reports_the_same_node_contract_error_in_functions_and_macros() {
    let dir = TempDir::new("node-contract");
    let mut messages = Vec::new();
    for keyword in ["function", "macro"] {
        let invocation = if keyword == "macro" {
            "@invalid\nfunction target(): void {}\n"
        } else {
            ""
        };
        let path = dir.write(
            &format!("{keyword}.tsp"),
            &format!("import type {{ Node }} from \"std/ast\"\n{keyword} invalid(fn: Node): void {{\n  fn.name\n}}\n{invocation}"),
        );
        let output = tsp(&["check", "--json", as_str(&path)]);
        assert_failure(&output, keyword);
        assert_eq!(output.status.code(), Some(1));
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["errorCount"], 1, "{result}");
        let diagnostic = &result["diagnostics"][0];
        assert_eq!(diagnostic["code"], "E3043", "{result}");
        let label = &diagnostic["labels"][0];
        assert_same_path(&label["file"], &path);
        assert_eq!(label["primary"], true);
        assert_eq!(label["line"], 3);
        assert_eq!(label["column"], 6);
        assert_eq!(label["endColumn"], 10);
        messages.push(diagnostic["message"].clone());
    }
    assert_eq!(messages[0], messages[1]);
}

#[test]
fn ir_dumps_valid_programs_and_fails_on_frontend_or_lowering_errors() {
    let dir = TempDir::new("ir");
    let valid = dir.write("valid.tsp", HELLO_SOURCE);
    let lowering = dir.write("lowering.tsp", "const loaded = import(\"./lib\")\n");
    dir.write("lib.tsp", "export const value: Int = 7\n");
    let semantic = dir.write("semantic.tsp", SEMANTIC_ERROR_SOURCE);

    let ok = tsp(&["ir", as_str(&valid)]);
    assert_success(&ok, "ir valid source");
    let stdout = text(&ok.stdout);
    assert!(stdout.contains("CoreProgram"), "{stdout}");
    assert!(stdout.contains("function fn#0 main"), "{stdout}");

    let lowering_out = tsp(&["ir", as_str(&lowering)]);
    assert_failure(&lowering_out, "ir lowering error");
    assert_eq!(lowering_out.status.code(), Some(1));
    assert!(
        text(&lowering_out.stderr).contains("error[E5004]"),
        "{}",
        text(&lowering_out.stderr)
    );
    assert!(text(&lowering_out.stdout).is_empty());

    let semantic_out = tsp(&["ir", as_str(&semantic)]);
    assert_failure(&semantic_out, "ir semantic error");
    assert_eq!(semantic_out.status.code(), Some(1));
    assert!(
        text(&semantic_out.stderr).contains("error[E3055]"),
        "{}",
        text(&semantic_out.stderr)
    );
}

#[test]
fn build_js_writes_files_or_stdout_and_rejects_incompatible_flags() {
    let dir = TempDir::new("build-js");
    let source = dir.write("hello.tsp", HELLO_SOURCE);

    let stdout_build = tsp(&["build", as_str(&source)]);
    assert_success(&stdout_build, "build JS to stdout");
    let js = text(&stdout_build.stdout);
    assert!(js.contains("// ===== TSP runtime ====="), "{js}");
    assert!(js.contains("hello from tsp"), "{js}");

    let output_path = dir.path().join("hello.mjs");
    fs::write(&output_path, "old output that must be replaced").expect("seed output file");
    let file_build = tsp(&["build", as_str(&source), "-o", as_str(&output_path)]);
    assert_success(&file_build, "build JS to file");
    assert!(text(&file_build.stdout).is_empty());
    let written = fs::read_to_string(&output_path).expect("read emitted JS");
    assert!(written.contains("// ===== TSP runtime ====="));
    assert!(written.contains("hello from tsp"));
    assert!(!written.contains("old output"));
    assert_eq!(
        fs::read_dir(dir.path())
            .expect("read build directory")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".hello.mjs.tsp-tmp-")
            })
            .count(),
        0
    );

    let emit_c_with_js = tsp(&["build", as_str(&source), "--target", "js", "--emit-c"]);
    assert_failure(&emit_c_with_js, "build JS with --emit-c");
    assert_eq!(emit_c_with_js.status.code(), Some(1));
    assert!(
        text(&emit_c_with_js.stderr).contains("--emit-c is only supported"),
        "{}",
        text(&emit_c_with_js.stderr)
    );

    let sanitize_rejected = tsp(&["build", as_str(&source), "--target", "js", "--sanitize"]);
    assert_failure(&sanitize_rejected, "build JS with native flag");
    assert_eq!(sanitize_rejected.status.code(), Some(1));
    assert!(
        text(&sanitize_rejected.stderr).contains("only supported with --target native"),
        "{}",
        text(&sanitize_rejected.stderr)
    );

    let opt_rejected = tsp(&["build", as_str(&source), "--target", "js", "--opt", "1"]);
    assert_failure(&opt_rejected, "build JS with --opt 1");
    assert_eq!(opt_rejected.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn rebuilding_existing_output_preserves_permissions() {
    let dir = TempDir::new("preserve-output-permissions");
    let source = dir.write("hello.tsp", HELLO_SOURCE);
    let output_path = dir.path().join("hello.mjs");
    fs::write(&output_path, "old output").expect("seed output file");

    let mut permissions = fs::metadata(&output_path)
        .expect("stat output file")
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&output_path, permissions).expect("make output executable");

    let result = tsp(&["build", as_str(&source), "-o", as_str(&output_path)]);
    assert_success(&result, "rebuild JS output");

    let mode = fs::metadata(&output_path)
        .expect("stat rebuilt output")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o755);
}

#[test]
fn build_native_emits_c_binaries_with_overwrite_protection_and_flags() {
    let dir = TempDir::new("build-native");
    let source = dir.write("hello.tsp", HELLO_SOURCE);

    let emit_stdout = tsp(&["build", as_str(&source), "--target", "native", "--emit-c"]);
    assert_success(&emit_stdout, "native --emit-c stdout");
    let emitted = text(&emit_stdout.stdout);
    assert!(
        emitted.contains("int main(int argc, char **argv)"),
        "{emitted}"
    );
    assert!(emitted.contains("tsp_console_info"), "{emitted}");

    let c_path = dir.path().join("hello.c");
    let emit_file = tsp(&[
        "build",
        as_str(&source),
        "--target",
        "native",
        "--emit-c",
        "-o",
        as_str(&c_path),
    ]);
    assert_success(&emit_file, "native --emit-c file");
    let c_source = fs::read_to_string(&c_path).expect("read emitted C");
    assert!(c_source.contains("int main(int argc, char **argv)"));
    assert!(c_source.contains("tsp_console_info"));

    let binary = dir
        .path()
        .join(format!("hello-bin{}", std::env::consts::EXE_SUFFIX));
    let build_binary = tsp(&[
        "build",
        as_str(&source),
        "--target",
        "native",
        "--opt",
        "1",
        "--sanitize",
        "-o",
        as_str(&binary),
    ]);
    assert_success(&build_binary, "native build with flags");
    assert!(binary.exists());
    let run_binary = Command::new(&binary)
        .output()
        .expect("execute native binary");
    assert_success(&run_binary, "execute native binary");
    assert_eq!(text(&run_binary.stdout), "hello from tsp\n");

    let cache_dir = std::env::temp_dir().join("tsp-runtime-cache");
    let contains_runtime_archive = fs::read_dir(&cache_dir)
        .expect("runtime cache directory exists")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            (name.starts_with("libtsp_runtime-") || name.starts_with("tsp_runtime-"))
                && (name.ends_with(".a") || name.ends_with(".lib"))
        })
        .any(|entry| {
            let bytes = fs::read(entry.path()).expect("read runtime archive");
            bytes.starts_with(b"!<arch>\n")
                && bytes
                    .windows(b"tsp_runtime".len())
                    .any(|window| window == b"tsp_runtime")
        });
    assert!(
        contains_runtime_archive,
        "expected a Rust runtime archive in {}",
        cache_dir.display()
    );

    // Default native output path in the current working directory.
    let default_dir = TempDir::new("default-output");
    let default_source = default_dir.write("default.tsp", HELLO_SOURCE);
    let default_binary = default_dir
        .path()
        .join(format!("default{}", std::env::consts::EXE_SUFFIX));
    let first = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(default_dir.path())
        .args(["build", as_str(&default_source), "--target", "native"])
        .output()
        .expect("build default native output");
    assert_success(&first, "first default native build");
    assert!(default_binary.exists());

    let second = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(default_dir.path())
        .args(["build", as_str(&default_source), "--target", "native"])
        .output()
        .expect("rebuild default native output");
    assert_failure(&second, "second default native build without --force");
    assert_eq!(second.status.code(), Some(1));
    assert!(
        text(&second.stderr).contains("already exists; pass --force"),
        "{}",
        text(&second.stderr)
    );

    let forced = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(default_dir.path())
        .args([
            "build",
            as_str(&default_source),
            "--target",
            "native",
            "--force",
        ])
        .output()
        .expect("forced default native build");
    assert_success(&forced, "forced default native build");
    let executed = Command::new(&default_binary)
        .output()
        .expect("execute default native binary");
    assert_success(&executed, "execute default native binary");
    assert_eq!(text(&executed.stdout), "hello from tsp\n");

    let unknown_target = tsp(&["build", as_str(&source), "--target", "wasm"]);
    assert_failure(&unknown_target, "build unknown target");
    assert_eq!(unknown_target.status.code(), Some(1));
    assert!(
        text(&unknown_target.stderr).contains("unsupported build target \"wasm\""),
        "{}",
        text(&unknown_target.stderr)
    );
}

#[test]
fn run_js_and_native_executes_and_forwards_exit_status() {
    let dir = TempDir::new("run");
    let source = dir.write("hello.tsp", HELLO_SOURCE);

    let js_run = tsp(&["run", as_str(&source)]);
    assert_success(&js_run, "run JS");
    assert_eq!(text(&js_run.stdout), "hello from tsp\n");

    let native_run = tsp(&["run", as_str(&source), "--target", "native", "--opt", "1"]);
    assert_success(&native_run, "run native");
    assert_eq!(text(&native_run.stdout), "hello from tsp\n");

    let exit_source = dir.write(
        "exit.tsp",
        r#"
import { Process } from "std/process"

function main(): void {
  Process.getCurrentProcess().exit(7)
}

main()
"#,
    );
    let exit_js = tsp(&["run", as_str(&exit_source)]);
    assert_eq!(exit_js.status.code(), Some(7));
    let exit_native = tsp(&["run", as_str(&exit_source), "--target", "native"]);
    assert_eq!(exit_native.status.code(), Some(7));

    let reject_native_flag = tsp(&["run", as_str(&source), "--sanitize"]);
    assert_failure(&reject_native_flag, "run JS with native flag");
    assert_eq!(reject_native_flag.status.code(), Some(1));
    assert!(
        text(&reject_native_flag.stderr).contains("only supported with --target native"),
        "{}",
        text(&reject_native_flag.stderr)
    );

    let unknown_target = tsp(&["run", as_str(&source), "--target", "wasm"]);
    assert_failure(&unknown_target, "run unknown target");
    assert_eq!(unknown_target.status.code(), Some(1));
    assert!(
        text(&unknown_target.stderr).contains("unsupported run target \"wasm\""),
        "{}",
        text(&unknown_target.stderr)
    );

    let missing = dir.path().join("missing.tsp");
    let missing_run = tsp(&["run", as_str(&missing)]);
    assert_failure(&missing_run, "run missing file");
    assert_eq!(missing_run.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn sigint_kills_child_and_removes_temp_run_directory() {
    use std::thread;
    use std::time::{Duration, Instant};

    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    const SIGINT: i32 = 2;

    let dir = TempDir::new("sigint-source");
    let source = dir.write(
        "forever.tsp",
        r#"
function main(): void {
  let running: Boolean = true
  while (running) {}
}

main()
"#,
    );
    let run_tmp = TempDir::new("sigint-tmp");
    let mut child = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(["run", as_str(&source), "--target", "js"])
        .env("TMPDIR", run_tmp.path())
        .spawn()
        .expect("spawn tsp run");

    let wait_deadline = Instant::now() + Duration::from_secs(10);
    let run_dir = loop {
        let found = fs::read_dir(run_tmp.path())
            .expect("read isolated temp directory")
            .flatten()
            .find(|entry| entry.file_name().to_string_lossy().starts_with("tsp-run-"))
            .map(|entry| entry.path());
        if let Some(path) = found {
            break path;
        }
        if let Some(status) = child.try_wait().expect("poll tsp run") {
            panic!("tsp run exited before SIGINT: {status}");
        }
        assert!(
            Instant::now() < wait_deadline,
            "tsp run did not create a temporary directory"
        );
        thread::sleep(Duration::from_millis(10));
    };
    thread::sleep(Duration::from_millis(100));
    assert!(
        run_dir.is_dir(),
        "temporary run directory disappeared early"
    );

    let sent = unsafe { kill(child.id() as i32, SIGINT) };
    assert_eq!(sent, 0, "failed to send SIGINT to tsp run");

    let exit_deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll tsp run after SIGINT") {
            break status;
        }
        if Instant::now() >= exit_deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("tsp run did not exit after SIGINT");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        status.code(),
        Some(130),
        "tsp run should exit with 128 + SIGINT"
    );
    assert!(
        !run_dir.exists(),
        "temporary run directory leaked after SIGINT: {}",
        run_dir.display()
    );
    assert_eq!(
        fs::read_dir(run_tmp.path())
            .expect("read isolated temp directory")
            .count(),
        0,
        "isolated temp directory should be empty after SIGINT"
    );
}

#[test]
fn platform_and_arch_flags_select_conditional_compilation() {
    let dir = TempDir::new("target-flags");
    let source = dir.write("conditional.tsp", CONDITIONAL_TARGET_SOURCE);

    let linux = tsp(&[
        "run",
        as_str(&source),
        "--platform",
        "linux",
        "--arch",
        "x64",
    ]);
    assert_success(&linux, "run linux x64");
    assert_eq!(text(&linux.stdout), "linux-x64\n");

    let macos = tsp(&[
        "run",
        as_str(&source),
        "--platform",
        "macos",
        "--arch",
        "aarch64",
    ]);
    assert_success(&macos, "run macos arm64");
    assert_eq!(text(&macos.stdout), "macos-arm64\n");

    let check = tsp(&[
        "check",
        as_str(&source),
        "--platform",
        "linux",
        "--arch",
        "x64",
    ]);
    assert_success(&check, "check linux x64");

    let ir = tsp(&[
        "ir",
        as_str(&source),
        "--platform",
        "macos",
        "--arch",
        "arm64",
    ]);
    assert_success(&ir, "ir macos arm64");
    assert!(text(&ir.stdout).contains("linux-x64") || text(&ir.stdout).contains("macos-arm64"));

    let bad_platform = tsp(&["check", as_str(&source), "--platform", "plan9"]);
    assert_failure(&bad_platform, "unknown platform");
    assert_eq!(bad_platform.status.code(), Some(1));
    assert!(
        text(&bad_platform.stderr).contains("unknown platform target `plan9`"),
        "{}",
        text(&bad_platform.stderr)
    );

    let bad_arch = tsp(&["check", as_str(&source), "--arch", "vax"]);
    assert_failure(&bad_arch, "unknown architecture");
    assert_eq!(bad_arch.status.code(), Some(1));
    assert!(
        text(&bad_arch.stderr).contains("unknown architecture target `vax`"),
        "{}",
        text(&bad_arch.stderr)
    );
}

#[cfg(unix)]
#[test]
fn node_environment_fallback_uses_unique_temp_dirs_and_maps_signals() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("node-env");
    let source = dir.write("hello.tsp", HELLO_SOURCE);
    let capture = dir.path().join("captured-path.txt");
    let wrapper = dir.path().join("node-wrapper.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf '%s' \"$1\" > \"{}\"\nexec node \"$1\"\n",
            as_str(&capture)
        ),
    )
    .expect("write node wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))
        .expect("make wrapper executable");

    let run = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(["run", as_str(&source)])
        .env("TSP_NODE_BIN", &wrapper)
        .env_remove("NODE")
        .output()
        .expect("run JS through TSP_NODE_BIN wrapper");
    assert_success(&run, "run through TSP_NODE_BIN");
    assert_eq!(text(&run.stdout), "hello from tsp\n");

    let captured = fs::read_to_string(&capture).expect("read captured temp script path");
    let captured_path = PathBuf::from(&captured);
    assert!(
        captured_path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".mjs")),
        "unexpected temporary script path: {captured}"
    );
    assert!(
        captured_path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("tsp-run-")),
        "temporary script was not placed in a tsp-run-* directory: {captured}"
    );
    assert!(
        !captured_path.exists(),
        "temporary script should be removed after execution: {captured}"
    );
    assert!(
        !captured_path.parent().is_some_and(|parent| parent.exists()),
        "temporary run directory should be removed after execution: {captured}"
    );

    let signal_script = dir.path().join("kill-self.sh");
    fs::write(&signal_script, "#!/bin/sh\nkill -TERM $$\n").expect("write signal script");
    fs::set_permissions(&signal_script, fs::Permissions::from_mode(0o755))
        .expect("make signal script executable");

    let signalled = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .args(["run", as_str(&source)])
        .env_remove("TSP_NODE_BIN")
        .env("NODE", &signal_script)
        .output()
        .expect("run JS through NODE fallback");
    assert_failure(&signalled, "run through signalled NODE fallback");
    assert_eq!(signalled.status.code(), Some(143));
}

#[cfg(unix)]
#[test]
fn js_and_c_build_sigint_do_not_publish_artifacts() {
    let dir = TempDir::new("sigint-generated-output");
    let mut slow_source = String::from("function main(): void {\n");
    for index in 0..100_000 {
        slow_source.push_str(&format!("  let value{index}: Int = {index}\n"));
    }
    slow_source.push_str("}\nmain()\n");
    let source = dir.write("cancel.tsp", &slow_source);
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    for (target_args, name) in [
        (vec!["--target", "js"], "cancel.mjs"),
        (vec!["--target", "native", "--emit-c"], "cancel.c"),
    ] {
        let output = dir.path().join(name);
        let mut args = vec!["build", as_str(&source)];
        args.extend_from_slice(&target_args);
        args.extend_from_slice(&["-o", as_str(&output)]);
        let child = Command::new(env!("CARGO_BIN_EXE_tsp"))
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn cancellable build");
        std::thread::sleep(std::time::Duration::from_millis(25));
        assert_eq!(unsafe { kill(child.id() as i32, 2) }, 0);
        let result = child.wait_with_output().expect("wait for cancelled build");
        assert!(
            result.status.code() == Some(130) || result.status.signal() == Some(2),
            "status: {:?}, stderr: {}",
            result.status,
            text(&result.stderr)
        );
        assert!(
            !output.exists(),
            "cancelled build published {}",
            output.display()
        );
    }
}

#[test]
fn package_init_check_build_and_run() {
    let dir = TempDir::new("package-init");

    let init = tsp_in(dir.path(), &["init", "--name", "@acme/demo"]);
    assert_success(&init, "tsp init");
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("tsp.json")).expect("read generated manifest"),
    )
    .expect("parse generated manifest as JSON");
    assert_eq!(manifest["name"], "@acme/demo");
    assert_eq!(manifest["version"], "0.1.0");
    assert_eq!(manifest["exports"]["."]["source"], "./src/index.tsp");
    assert_eq!(manifest["build"]["dtsp"], true);
    assert_eq!(manifest["build"]["outDir"], "dist");
    assert_eq!(manifest["build"]["target"], serde_json::json!(["js"]));
    assert!(dir.path().join("src/index.tsp").is_file());

    assert_success(&tsp_in(dir.path(), &["check"]), "package check");
    assert_success(&tsp_in(dir.path(), &["build"]), "package build");

    let javascript =
        fs::read_to_string(dir.path().join("dist/index.mjs")).expect("read generated JavaScript");
    assert!(javascript.contains("hello from @acme/demo"));
    let declaration = fs::read_to_string(dir.path().join("dist/index.d.tsp"))
        .expect("read generated declaration");
    assert!(declaration.contains("@Implementation(\"../src/index.tsp\")"));

    let run = tsp_in(dir.path(), &["run"]);
    assert_success(&run, "package run");
    assert!(text(&run.stdout).contains("hello from @acme/demo"));

    let original = fs::read_to_string(dir.path().join("tsp.json")).expect("read manifest");
    let duplicate = tsp_in(dir.path(), &["init", "--name", "@acme/other"]);
    assert_failure(&duplicate, "repeated tsp init");
    assert_eq!(
        fs::read_to_string(dir.path().join("tsp.json")).expect("read unchanged manifest"),
        original
    );
    assert_success(
        &tsp_in(dir.path(), &["init", "--name", "@acme/other", "--force"]),
        "forced tsp init",
    );

    let invalid_dir = TempDir::new("package-invalid-name");
    assert_failure(
        &tsp_in(invalid_dir.path(), &["init", "--name", "acme/demo"]),
        "tsp init with an invalid package name",
    );
    assert!(!invalid_dir.path().join("tsp.json").exists());
}

#[test]
fn package_add_remove_and_install_update_lockfile() {
    let dir = TempDir::new("package-dependencies");
    let app = dir.path().join("app");
    let local = dir.path().join("local");
    fs::create_dir_all(&app).expect("create app directory");
    fs::create_dir_all(&local).expect("create local package directory");

    assert_success(
        &tsp_in(&local, &["init", "--name", "@acme/local"]),
        "initialize local package",
    );
    assert_success(
        &tsp_in(&app, &["init", "--name", "@acme/app"]),
        "initialize app package",
    );

    let added = tsp_in(&app, &["add", "@acme/local", "--path", "../local"]);
    assert_success(&added, "tsp add --path");
    let manifest_text =
        fs::read_to_string(app.join("tsp.json")).expect("read app manifest after path add");
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_text).expect("parse app manifest after path add");
    assert_eq!(manifest["dependencies"]["@acme/local"]["path"], "../local");

    let lock_text = fs::read_to_string(app.join("tsp.lock")).expect("read path dependency lock");
    let lock: serde_json::Value =
        serde_json::from_str(&lock_text).expect("parse path dependency lock");
    let locked = &lock["packages"]["@acme/local@0.1.0"];
    assert_eq!(locked["source"]["path"], "../local");
    let integrity = locked["integrity"]
        .as_str()
        .expect("path dependency integrity is a string");
    assert!(integrity.starts_with("sha256-"));
    assert_eq!(integrity.len(), "sha256-".len() + 64);

    assert_success(
        &tsp_in(&app, &["remove", "@acme/local"]),
        "tsp remove path dependency",
    );
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(app.join("tsp.json")).expect("read app manifest after remove"),
    )
    .expect("parse app manifest after remove");
    assert!(manifest
        .get("dependencies")
        .and_then(|value| value.as_object())
        .is_none_or(|dependencies| dependencies.is_empty()));
    let lock: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(app.join("tsp.lock")).expect("read lock after remove"),
    )
    .expect("parse lock after remove");
    assert!(lock["packages"]
        .as_object()
        .is_some_and(|packages| packages.is_empty()));
    assert_failure(
        &tsp_in(&app, &["remove", "@acme/local"]),
        "removing an absent dependency",
    );

    assert_success(
        &tsp_in(
            &app,
            &["add", "@acme/local", "--path", as_str(&local), "--dev"],
        ),
        "tsp add --dev --path with an absolute directory",
    );
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(app.join("tsp.json")).expect("read app manifest after dev add"),
    )
    .expect("parse app manifest after dev add");
    assert_eq!(
        manifest["devDependencies"]["@acme/local"]["path"],
        "../local"
    );
    assert!(app.join("tsp.lock").is_file());

    assert_success(
        &tsp_in(&app, &["add", "@acme/registry"]),
        "tsp add with the default registry range",
    );
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(app.join("tsp.json")).expect("read app manifest after registry add"),
    )
    .expect("parse app manifest after registry add");
    assert_eq!(manifest["dependencies"]["@acme/registry"], "^0.1.0");

    let install = tsp_in(&app, &["install"]);
    assert_success(&install, "tsp install");
    assert!(text(&install.stdout).contains("resolved"));
    assert!(app.join("tsp.lock").is_file());
    assert_failure(
        &tsp_in(&app, &["add", "acme/invalid"]),
        "tsp add with an invalid package name",
    );
}

#[test]
fn install_resolves_registry_dependencies_from_the_global_cache() {
    let dir = TempDir::new("package-global-cache");
    let app = dir.path().join("app");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&app).expect("create cached app directory");
    assert_success(
        &tsp_in(&app, &["init", "--name", "@acme/cache-consumer"]),
        "initialize cache consumer",
    );
    assert_success(
        &tsp_in(&app, &["add", "@acme/cache-fixture@^1.2.0"]),
        "add registry dependency before it is cached",
    );

    let cached_package = write_project_file(
        &cache,
        "fixture/tsp.json",
        r#"{
  "name": "@acme/cache-fixture",
  "version": "1.2.5",
  "exports": {
    ".": "./src/index.tsp"
  }
}
"#,
    );
    write_project_file(
        cached_package.parent().expect("cached package root"),
        "src/index.tsp",
        HELLO_SOURCE,
    );

    let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(&app)
        .env("TSP_CACHE_DIR", &cache)
        .args(["install"])
        .output()
        .expect("run tsp install with a global cache");
    assert_success(&output, "install from global cache");

    let lock: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(app.join("tsp.lock")).expect("read cached dependency lock"),
    )
    .expect("parse cached dependency lock");
    let locked = &lock["packages"]["@acme/cache-fixture@1.2.5"];
    assert_eq!(locked["source"], "registry");
    assert!(locked["integrity"]
        .as_str()
        .is_some_and(|integrity| integrity.starts_with("sha256-")));
}

#[test]
fn workspace_check_build_and_shared_lockfile() {
    let dir = TempDir::new("workspace-packages");
    let app = dir.path().join("packages/app");
    let shared = dir.path().join("packages/shared");
    fs::create_dir_all(&app).expect("create app workspace member");
    fs::create_dir_all(&shared).expect("create shared workspace member");

    assert_success(
        &tsp_in(dir.path(), &["init", "--workspace"]),
        "initialize workspace",
    );
    let workspace_manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("tsp.json")).expect("read workspace manifest"),
    )
    .expect("parse workspace manifest");
    assert_eq!(workspace_manifest["private"], true);
    assert_eq!(workspace_manifest["workspace"]["members"][0], "packages/*");

    assert_success(
        &tsp_in(&shared, &["init", "--name", "@acme/shared"]),
        "initialize shared workspace member",
    );
    assert_success(
        &tsp_in(&app, &["init", "--name", "@acme/app"]),
        "initialize app workspace member",
    );

    assert_success(
        &tsp_in(&app, &["add", "@acme/shared", "--workspace"]),
        "tsp add --workspace",
    );
    let app_manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(app.join("tsp.json")).expect("read app manifest"))
            .expect("parse app manifest");
    assert_eq!(
        app_manifest["dependencies"]["@acme/shared"]["workspace"],
        true
    );
    assert!(dir.path().join("tsp.lock").is_file());
    assert!(!app.join("tsp.lock").exists());
    assert!(!shared.join("tsp.lock").exists());

    let lock: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("tsp.lock")).expect("read workspace lock"),
    )
    .expect("parse workspace lock");
    let locked = &lock["packages"]["@acme/shared@0.1.0"];
    assert_eq!(locked["source"]["workspace"], true);
    assert_eq!(locked["source"]["path"], "packages/shared");

    assert_success(&tsp_in(dir.path(), &["check"]), "workspace package check");
    assert_success(&tsp_in(dir.path(), &["build"]), "workspace package build");
    assert!(app.join("dist/index.mjs").is_file());
    assert!(app.join("dist/index.d.tsp").is_file());
    assert!(shared.join("dist/index.mjs").is_file());
    assert!(shared.join("dist/index.d.tsp").is_file());

    assert_success(
        &tsp_in(&app, &["install"]),
        "install from a workspace member",
    );
    assert!(dir.path().join("tsp.lock").is_file());
    assert!(!app.join("tsp.lock").exists());
}

#[test]
fn zero_configuration_single_file_mode_still_works_without_manifest() {
    let dir = TempDir::new("single-file-zero-config");
    let source = dir.write("a.tsp", HELLO_SOURCE);

    assert_success(
        &tsp_in(dir.path(), &["check", as_str(&source)]),
        "single-file check without tsp.json",
    );
    let run = tsp_in(dir.path(), &["run", as_str(&source)]);
    assert_success(&run, "single-file run without tsp.json");
    assert!(text(&run.stdout).contains("hello from tsp"));
}

#[test]
fn package_build_expands_named_and_multiple_entries_and_run_selects_bins() {
    let dir = TempDir::new("package-build-matrix");
    write_project_file(dir.path(), "src/index.tsp", HELLO_SOURCE);
    write_project_file(dir.path(), "src/extra.tsp", HELLO_SOURCE);
    let manifest = serde_json::json!({
        "name": "@acme/multi",
        "version": "0.1.0",
        "exports": {
            ".": "./src/index.tsp",
            "./extra": "./src/extra.tsp"
        },
        "bin": {
            "demo": "./src/index.tsp",
            "other": "./src/extra.tsp"
        },
        "build": [
            {
                "entry": {
                    "main": "./src/index.tsp",
                    "extra": "./src/extra.tsp"
                },
                "dtsp": false,
                "outDir": "dist/named",
                "target": ["js", "native"]
            },
            {
                "entry": ["./src/index.tsp", "./src/extra.tsp"],
                "dtsp": true,
                "outDir": "dist/multi",
                "target": ["js", "native"]
            }
        ]
    });
    write_project_file(
        dir.path(),
        "tsp.json",
        &serde_json::to_string_pretty(&manifest).expect("serialize test manifest"),
    );

    assert_success(
        &tsp_in(dir.path(), &["check"]),
        "check package with named and multiple entries",
    );
    assert_success(
        &tsp_in(dir.path(), &["build", "--target", "js"]),
        "build package with a target override",
    );
    assert!(dir.path().join("dist/named/main.mjs").is_file());
    assert!(dir.path().join("dist/named/extra.mjs").is_file());
    assert!(!dir.path().join("dist/named/main.c").exists());
    assert!(dir.path().join("dist/multi/index.mjs").is_file());
    assert!(dir.path().join("dist/multi/extra.mjs").is_file());
    assert!(dir.path().join("dist/multi/index.d.tsp").is_file());
    assert!(dir.path().join("dist/multi/extra.d.tsp").is_file());

    assert_failure(
        &tsp_in(dir.path(), &["build", "--target", "js", "--emit-c"]),
        "package build with --emit-c and a JS target override",
    );
    assert_success(
        &tsp_in(dir.path(), &["build", "--emit-c"]),
        "package build using each config target",
    );
    assert!(dir.path().join("dist/named/main.c").is_file());
    assert!(dir.path().join("dist/named/extra.c").is_file());
    assert!(dir.path().join("dist/multi/index.c").is_file());
    assert!(dir.path().join("dist/multi/extra.c").is_file());

    let selected = tsp_in(dir.path(), &["run", "demo"]);
    assert_success(&selected, "run a named package bin");
    assert!(text(&selected.stdout).contains("hello from tsp"));
    let ambiguous = tsp_in(dir.path(), &["run"]);
    assert_failure(&ambiguous, "run a package with multiple bins");
    let message = text(&ambiguous.stderr);
    assert!(message.contains("demo") && message.contains("other"));
    assert_failure(
        &tsp_in(dir.path(), &["run", "missing-bin"]),
        "run an unknown package bin",
    );
}

#[test]
fn package_build_mirrors_declaration_graph_for_multi_file_library() {
    let dir = TempDir::new("package-dtsp-mirror");
    write_project_file(
        dir.path(),
        "src/index.tsp",
        "export * from \"./format\"\nexport { Helper } from \"./utils/helper\"\n",
    );
    write_project_file(
        dir.path(),
        "src/format.tsp",
        "export function format(value: Int): String { return \"value\" }\n",
    );
    write_project_file(
        dir.path(),
        "src/utils/helper.tsp",
        "export class Helper {\n  value: Int\n  constructor(value: Int) { this.value = value }\n  read(): Int { return this.value }\n}\n",
    );
    let manifest = serde_json::json!({
        "name": "@acme/dtsp-mirror",
        "version": "0.1.0",
        "exports": {
            ".": "./src/index.tsp"
        },
        "build": {
            "entry": "./src/index.tsp",
            "dtsp": true,
            "outDir": "dist",
            "target": ["js"]
        }
    });
    write_project_file(
        dir.path(),
        "tsp.json",
        &serde_json::to_string_pretty(&manifest).expect("serialize test manifest"),
    );

    let build = tsp_in(dir.path(), &["build", "--target", "js"]);
    assert_success(&build, "package build with mirrored declarations");

    let index =
        fs::read_to_string(dir.path().join("dist/index.d.tsp")).expect("read entry declaration");
    assert!(index.contains("from \"./format.d.tsp\""), "{index}");
    assert!(index.contains("from \"./utils/helper.d.tsp\""), "{index}");
    assert!(!index.contains("../src/"), "{index}");

    let format = fs::read_to_string(dir.path().join("dist/format.d.tsp"))
        .expect("read mirrored format declaration");
    assert!(
        format.contains("@Implementation(\"../src/format.tsp\")"),
        "{format}"
    );
    let helper = fs::read_to_string(dir.path().join("dist/utils/helper.d.tsp"))
        .expect("read mirrored helper declaration");
    assert!(
        helper.contains("@Implementation(\"../../src/utils/helper.tsp\")"),
        "{helper}"
    );
}

#[test]
fn package_build_emits_macro_expanded_declarations() {
    let dir = TempDir::new("package-macro-dtsp");
    write_project_file(
        dir.path(),
        "src/index.tsp",
        r#"
import { ClassDeclaration, Node } from "std/ast"

/**
 * Exposes a generated public class.
 * @param offset value added by the generated method
 */
export macro expose(declaration: ClassDeclaration, offset: Int): Node {
  return quote {
    export class Box {
      public value: Int
      constructor(value: Int) { this.value = value }
      public generated(): Int { return this.value + ${offset} }
    }
  }
}

/**
 * Original class documentation remains attached to the expanded export.
 */
@expose(7)
export class Box {
  placeholder(): Int { return 0 }
}
"#,
    );
    let manifest = serde_json::json!({
        "name": "@acme/macro-dtsp",
        "version": "0.1.0",
        "exports": {
            ".": "./src/index.tsp"
        },
        "build": {
            "entry": "./src/index.tsp",
            "dtsp": true,
            "outDir": "dist",
            "target": ["js"]
        }
    });
    write_project_file(
        dir.path(),
        "tsp.json",
        &serde_json::to_string_pretty(&manifest).expect("serialize test manifest"),
    );

    let build = tsp_in(dir.path(), &["build", "--target", "js"]);
    assert_success(&build, "package build with macro-expanded declarations");

    let declaration = fs::read_to_string(dir.path().join("dist/index.d.tsp"))
        .expect("read macro-expanded declaration");
    assert!(
        declaration
            .contains("export macro expose(declaration: ClassDeclaration, offset: Int): Node;"),
        "{declaration}"
    );
    assert!(
        declaration.contains("public generated(): Int;"),
        "{declaration}"
    );
    assert!(
        declaration
            .contains("Original class documentation remains attached to the expanded export."),
        "{declaration}"
    );
    assert!(
        declaration.contains("@Implementation(\"../src/index.tsp\")"),
        "{declaration}"
    );
    assert!(!declaration.contains("placeholder"), "{declaration}");

    let parsed = tsp_syntax::parse_declaration(tsp_diagnostics::SourceId(0), &declaration);
    assert!(
        !parsed.diagnostics.has_errors(),
        "generated package declaration did not parse: {:#?}\n{declaration}",
        parsed.diagnostics
    );
}
