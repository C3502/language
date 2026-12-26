//! Temporary build outputs and child process execution.

use crate::cli::reject_native_flags_for_js;
use crate::commands::{analyze_for_native, compile_to_js};
use crate::diagnostics::report_native_error;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, ExitCode, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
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
    interrupts::install();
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

/// Installs a minimal Unix interrupt handler which only records the signal.
///
/// Everything except an atomic store runs on the main thread, so temporary
/// directory cleanup can use the normal RAII `Drop` implementation.
#[cfg(unix)]
mod interrupts {
    use std::os::raw::c_int;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::Once;

    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;

    static INTERRUPTED: AtomicI32 = AtomicI32::new(0);
    static INSTALL: Once = Once::new();

    extern "C" {
        fn signal(signum: c_int, handler: usize) -> usize;
    }

    extern "C" fn record_signal(signum: c_int) {
        INTERRUPTED.store(signum, Ordering::SeqCst);
    }

    pub(super) fn install() {
        INSTALL.call_once(|| {
            let handler = record_signal as *const () as usize;
            // SAFETY: `record_signal` only performs a lock-free atomic store,
            // which is async-signal-safe, and the process runs one CLI command
            // per invocation.
            unsafe {
                signal(SIGINT, handler);
                signal(SIGTERM, handler);
            }
        });
    }

    pub(super) fn pending() -> Option<i32> {
        match INTERRUPTED.load(Ordering::SeqCst) {
            0 => None,
            signum => Some(signum),
        }
    }
}

#[cfg(not(unix))]
mod interrupts {
    pub(super) fn install() {}

    pub(super) fn pending() -> Option<i32> {
        None
    }
}

enum ChildOutcome {
    Exited(ExitStatus),
    Interrupted(i32),
}

/// Waits for `child` while noticing a pending terminal signal. On Unix the
/// signal only sets a flag; killing and reaping the child happens here on the
/// main thread so the caller can drop [`TempRunDir`] normally.
fn wait_for_child(child: &mut Child) -> std::io::Result<ChildOutcome> {
    loop {
        if let Some(signum) = interrupts::pending() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(ChildOutcome::Interrupted(signum));
        }
        match child.try_wait()? {
            Some(status) => return Ok(ChildOutcome::Exited(status)),
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn outcome_to_exit_code(outcome: Result<ChildOutcome, std::io::Error>, label: &str) -> ExitCode {
    match outcome {
        Ok(ChildOutcome::Exited(status)) => exit_code_from_status(status),
        Ok(ChildOutcome::Interrupted(signum)) => ExitCode::from(((128 + signum) & 0xff) as u8),
        Err(error) => {
            eprintln!("error: {label}: {error}");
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
    let mut child = match std::process::Command::new(&node)
        .arg(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            drop(temp_dir);
            eprintln!("error: failed to execute node (`{node}`): {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = wait_for_child(&mut child);
    drop(temp_dir);
    outcome_to_exit_code(outcome, &format!("failed to execute node (`{node}`)"))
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

    let mut child = match std::process::Command::new(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            drop(temp_dir);
            eprintln!("error: failed to execute native binary: {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = wait_for_child(&mut child);
    drop(temp_dir);
    outcome_to_exit_code(outcome, "failed to execute native binary")
}
