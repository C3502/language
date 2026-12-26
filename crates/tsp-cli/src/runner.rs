//! Temporary build outputs and child process execution.

use crate::cli::reject_native_flags_for_js;
use crate::commands::{analyze_for_native, compile_to_js};
use crate::diagnostics::report_native_error;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{ExitCode, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tsp_backend_c::NativeOptions;

/// Compiles `path` to a temporary `.mjs` file or native executable and runs
/// it, inheriting stdio and forwarding the child exit status.
pub(crate) fn run_file(
    path: &Path,
    target: &str,
    options: NativeOptions,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    match target {
        "js" => {
            if let Err(code) = reject_native_flags_for_js(&options) {
                return code;
            }
            run_js_file(path, compilation_target)
        }
        "native" => run_native_file(path, options, compilation_target),
        other => {
            eprintln!("error: unsupported run target \"{other}\" (supported: js, native)");
            ExitCode::FAILURE
        }
    }
}

static NEXT_RUN_DIR: AtomicU64 = AtomicU64::new(0);

/// A uniquely created temporary directory removed when dropped.
struct TempRunDir {
    path: PathBuf,
}

impl TempRunDir {
    fn create() -> Result<Self, String> {
        for _ in 0..64 {
            let id = NEXT_RUN_DIR.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir()
                .join(format!("tsp-run-{}-{timestamp}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "failed to create temporary directory {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("failed to allocate a unique temporary directory".to_string())
    }
}

impl Drop for TempRunDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Resolves the Node.js executable from `TSP_NODE_BIN`, then `NODE`, then
/// `"node"`.
fn node_command() -> String {
    for key in ["TSP_NODE_BIN", "NODE"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "node".to_string()
}

/// Converts a child exit status to an [`ExitCode`], mapping Unix signal
/// termination to `128 + signal`.
fn exit_code_from_status(status: ExitStatus) -> ExitCode {
    if let Some(code) = status.code() {
        return if code == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::from((code & 0xff) as u8)
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return ExitCode::from(((128 + signal) & 0xff) as u8);
        }
    }
    ExitCode::FAILURE
}

fn run_js_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let output = match compile_to_js(path, target) {
        Ok(output) => output,
        Err(code) => return code,
    };

    let temp_dir = match TempRunDir::create() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let temp_path = temp_dir.path.join("program.mjs");
    if let Err(error) = fs::write(&temp_path, &output.code) {
        eprintln!("error: failed to write {}: {error}", temp_path.display());
        return ExitCode::FAILURE;
    }

    let node = node_command();
    let status = std::process::Command::new(&node)
        .arg(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    drop(temp_dir);

    match status {
        Ok(status) => exit_code_from_status(status),
        Err(error) => {
            eprintln!("error: failed to execute node (`{node}`): {error}");
            ExitCode::FAILURE
        }
    }
}

/// Compiles `path` to a temporary native executable, runs it with inherited
/// stdio, and forwards its exit status.
fn run_native_file(
    path: &Path,
    options: NativeOptions,
    target: tsp_sema::CompilationTarget,
) -> ExitCode {
    let model = match analyze_for_native(path, target) {
        Ok(model) => model,
        Err(code) => return code,
    };
    let temp_dir = match TempRunDir::create() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let temp_path = temp_dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    if let Err(error) = tsp_backend_c::compile_model_to_binary(&model, &temp_path, &options) {
        report_native_error(error);
        return ExitCode::FAILURE;
    }

    let status = std::process::Command::new(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    drop(temp_dir);

    match status {
        Ok(status) => exit_code_from_status(status),
        Err(error) => {
            eprintln!("error: failed to execute native binary: {error}");
            ExitCode::FAILURE
        }
    }
}
