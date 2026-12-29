//! Temporary build outputs and child process execution.

use crate::cli::reject_native_flags_for_js;
use crate::commands::{analyze_prepared_for_native, compile_to_js};
use crate::diagnostics::report_native_error;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, ExitCode, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tsp_backend_c::NativeOptions;
use tsp_diagnostics::render_all;
use tsp_driver::{CompileError, CompileSession};

/// Compiles `path` to a temporary `.mjs` file or native executable and runs
/// it, inheriting stdio and forwarding the child exit status.
pub(crate) fn run_file(
    path: &Path,
    target: &str,
    options: NativeOptions,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    let signal_guard = interrupts::SignalGuard::install();
    match target {
        "js" => {
            if let Err(code) = reject_native_flags_for_js(&options) {
                return code;
            }
            run_js_file(path, compilation_target, &signal_guard)
        }
        "native" => run_native_file(path, options, compilation_target, &signal_guard),
        other => {
            eprintln!("error: unsupported run target \"{other}\" (supported: js, native)");
            ExitCode::FAILURE
        }
    }
}

/// Installs a minimal Unix interrupt handler which only records the signal.
///
/// The guard restores the previous handlers when dropped. Everything except
/// the atomic store runs on the main thread, so temporary directory cleanup
/// can use the normal RAII `Drop` implementation.
#[cfg(unix)]
pub(crate) mod interrupts {
    use std::os::raw::c_int;
    use std::sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc, OnceLock,
    };

    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;
    const SIG_ERR: usize = usize::MAX;

    static INTERRUPTED: AtomicI32 = AtomicI32::new(0);
    static FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();

    extern "C" {
        fn signal(signum: c_int, handler: usize) -> usize;
    }

    extern "C" fn record_signal(signum: c_int) {
        INTERRUPTED.store(signum, Ordering::SeqCst);
        if let Some(flag) = FLAG.get() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) struct SignalGuard {
        previous_int: Option<usize>,
        previous_term: Option<usize>,
    }

    impl SignalGuard {
        pub(crate) fn install() -> Self {
            INTERRUPTED.store(0, Ordering::SeqCst);
            FLAG.get_or_init(|| Arc::new(AtomicBool::new(false)))
                .store(false, Ordering::SeqCst);
            let handler = record_signal as *const () as usize;
            // SAFETY: `record_signal` only performs a lock-free atomic store,
            // which is async-signal-safe. Drop restores the handlers returned
            // by `signal`, so embedded and repeated invocations are clean.
            let previous_int = unsafe { signal(SIGINT, handler) };
            let previous_term = unsafe { signal(SIGTERM, handler) };
            Self {
                previous_int: (previous_int != SIG_ERR).then_some(previous_int),
                previous_term: (previous_term != SIG_ERR).then_some(previous_term),
            }
        }

        pub(crate) fn pending(&self) -> Option<i32> {
            match INTERRUPTED.load(Ordering::SeqCst) {
                0 => None,
                signum => Some(signum),
            }
        }

        pub(crate) fn flag(&self) -> Option<Arc<AtomicBool>> {
            FLAG.get().cloned()
        }
    }

    impl Drop for SignalGuard {
        fn drop(&mut self) {
            // SAFETY: these are the handler values returned by `signal` when
            // this guard installed its handlers.
            unsafe {
                if let Some(handler) = self.previous_term {
                    signal(SIGTERM, handler);
                }
                if let Some(handler) = self.previous_int {
                    signal(SIGINT, handler);
                }
            }
        }
    }
}

#[cfg(windows)]
pub(crate) mod interrupts {
    use std::sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc, OnceLock,
    };

    const CTRL_C_EVENT: u32 = 0;
    const CTRL_BREAK_EVENT: u32 = 1;
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;

    static INTERRUPTED: AtomicI32 = AtomicI32::new(0);
    static FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    unsafe extern "system" fn record_console_event(event: u32) -> i32 {
        match event {
            CTRL_C_EVENT => {
                INTERRUPTED.store(SIGINT, Ordering::SeqCst);
                if let Some(flag) = FLAG.get() {
                    flag.store(true, Ordering::SeqCst);
                }
                1
            }
            CTRL_BREAK_EVENT => {
                INTERRUPTED.store(SIGTERM, Ordering::SeqCst);
                if let Some(flag) = FLAG.get() {
                    flag.store(true, Ordering::SeqCst);
                }
                1
            }
            _ => 0,
        }
    }

    pub(crate) struct SignalGuard {
        installed: bool,
    }

    impl SignalGuard {
        pub(crate) fn install() -> Self {
            INTERRUPTED.store(0, Ordering::SeqCst);
            FLAG.get_or_init(|| Arc::new(AtomicBool::new(false)))
                .store(false, Ordering::SeqCst);
            // SAFETY: the handler only performs an atomic store, and is a
            // valid `PHANDLER_ROUTINE` with the matching calling convention.
            let installed = unsafe { SetConsoleCtrlHandler(Some(record_console_event), 1) } != 0;
            Self { installed }
        }

        pub(crate) fn pending(&self) -> Option<i32> {
            match INTERRUPTED.load(Ordering::SeqCst) {
                0 => None,
                signum => Some(signum),
            }
        }

        pub(crate) fn flag(&self) -> Option<Arc<AtomicBool>> {
            FLAG.get().cloned()
        }
    }

    impl Drop for SignalGuard {
        fn drop(&mut self) {
            if self.installed {
                // SAFETY: removes the exact handler registered by install.
                unsafe {
                    SetConsoleCtrlHandler(Some(record_console_event), 0);
                }
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) mod interrupts {
    use std::sync::{atomic::AtomicBool, Arc};

    pub(crate) struct SignalGuard;

    impl SignalGuard {
        pub(crate) fn install() -> Self {
            Self
        }

        pub(crate) fn pending(&self) -> Option<i32> {
            None
        }

        pub(crate) fn flag(&self) -> Option<Arc<AtomicBool>> {
            None
        }
    }
}

enum ChildOutcome {
    Exited(ExitStatus),
    Interrupted(i32),
}

/// Waits for `child` while noticing a pending terminal signal. On Unix the
/// signal only sets a flag; killing and reaping the child happens here on the
/// main thread so the caller can drop [`TempRunDir`] normally.
fn wait_for_child(
    child: &mut Child,
    signal_guard: &interrupts::SignalGuard,
) -> std::io::Result<ChildOutcome> {
    loop {
        if let Some(signum) = signal_guard.pending() {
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

fn interrupted_exit_code(signal_guard: &interrupts::SignalGuard) -> Option<ExitCode> {
    signal_guard
        .pending()
        .map(|signum| ExitCode::from(((128 + signum) & 0xff) as u8))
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

fn run_js_file(
    path: &Path,
    target: tsp_sema::CompilationTarget,
    signal_guard: &interrupts::SignalGuard,
) -> ExitCode {
    if let Some(code) = interrupted_exit_code(signal_guard) {
        return code;
    }
    let interrupt = signal_guard.flag();
    let output = match compile_to_js(path, target, interrupt.as_ref()) {
        Ok(output) => output,
        Err(code) => return code,
    };
    if let Some(code) = interrupted_exit_code(signal_guard) {
        return code;
    }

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
    let outcome = wait_for_child(&mut child, signal_guard);
    drop(temp_dir);
    outcome_to_exit_code(outcome, &format!("failed to execute node (`{node}`)"))
}

/// Compiles `path` to a temporary native executable, runs it with inherited
/// stdio, and forwards its exit status.
fn run_native_file(
    path: &Path,
    mut options: NativeOptions,
    target: tsp_sema::CompilationTarget,
    signal_guard: &interrupts::SignalGuard,
) -> ExitCode {
    if let Some(code) = interrupted_exit_code(signal_guard) {
        return code;
    }
    let interrupt = signal_guard.flag();
    if options.interrupt.is_none() {
        options.interrupt = interrupt.clone();
    }
    let prepared = match analyze_prepared_for_native(path, target, options.interrupt.as_ref()) {
        Ok(prepared) => prepared,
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
    if let Some(code) = interrupted_exit_code(signal_guard) {
        return code;
    }
    let session =
        CompileSession::from_prepared_with_interrupt(prepared, options.interrupt.as_ref());
    let compiled = match session.compile() {
        Ok(compiled) => compiled,
        Err(CompileError::Interrupted) => {
            return interrupted_exit_code(signal_guard).unwrap_or(ExitCode::from(130));
        }
    };
    if compiled.lowering_diagnostics.has_errors() {
        eprintln!(
            "{}",
            render_all(
                &compiled.lowering_diagnostics.clone().into_vec(),
                compiled.codegen_sources(),
            )
        );
        return ExitCode::FAILURE;
    }
    let compile_result =
        tsp_backend_c::compile_program_to_binary(&compiled.program, &temp_path, &options);
    if let Some(code) = interrupted_exit_code(signal_guard) {
        return code;
    }
    if let Err(error) = compile_result {
        if error == "native compilation interrupted" {
            return interrupted_exit_code(signal_guard).unwrap_or(ExitCode::from(130));
        }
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
    let outcome = wait_for_child(&mut child, signal_guard);
    drop(temp_dir);
    outcome_to_exit_code(outcome, "failed to execute native binary")
}
