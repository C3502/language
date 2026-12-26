//! Host C compiler driver for `tsp-backend-c`.
//!
//! Compiles a small user translation unit and links it against a precompiled
//! runtime archive cached under the system temporary directory.  The cache key
//! covers the compiler invocation, optimization/sanitizer/GC settings, and the
//! embedded runtime sources, and entries are published atomically so parallel
//! builds can share them safely.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
fn kill_process_tree(child: &std::process::Child) {
    unsafe {
        unsafe extern "C" {
            fn killpg(pgid: i32, sig: i32) -> i32;
        }
        let _ = killpg(child.id() as i32, 9);
    }
}

#[cfg(not(unix))]
fn kill_process_tree(_child: &std::process::Child) {}

#[cfg(windows)]
struct WindowsJob(isize);

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        unsafe extern "system" {
            fn CloseHandle(handle: isize) -> i32;
        }
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
impl WindowsJob {
    fn terminate(&self) {
        unsafe extern "system" {
            fn TerminateJobObject(job: isize, exit_code: u32) -> i32;
        }
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
fn assign_windows_job(child: &std::process::Child) -> Option<WindowsJob> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct BasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }
    #[repr(C)]
    struct ExtendedLimitInformation {
        basic_limit_information: BasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }
    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *mut core::ffi::c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(
            job: isize,
            class: u32,
            info: *const core::ffi::c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        if job == 0 {
            return None;
        }
        let mut info = ExtendedLimitInformation {
            basic_limit_information: BasicLimitInformation {
                per_process_user_time_limit: 0,
                per_job_user_time_limit: 0,
                limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                minimum_working_set_size: 0,
                maximum_working_set_size: 0,
                active_process_limit: 0,
                affinity: 0,
                priority_class: 0,
                scheduling_class: 0,
            },
            io_info: IoCounters {
                read_operation_count: 0,
                write_operation_count: 0,
                other_operation_count: 0,
                read_transfer_count: 0,
                write_transfer_count: 0,
                other_transfer_count: 0,
            },
            process_memory_limit: 0,
            job_memory_limit: 0,
            peak_process_memory_used: 0,
            peak_job_memory_used: 0,
        };
        if SetInformationJobObject(
            job,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
            (&mut info as *mut ExtendedLimitInformation).cast::<core::ffi::c_void>(),
            std::mem::size_of::<ExtendedLimitInformation>() as u32,
        ) == 0
            || AssignProcessToJobObject(job, child.as_raw_handle() as isize) == 0
        {
            let _ = CloseHandle(job);
            return None;
        }
        Some(WindowsJob(job))
    }
}

use crate::emit::{runtime_header_bundle, RUNTIME_FFI_HEADER, RUNTIME_FILES, RUNTIME_HEADER};
use crate::runtime_lib::locate_or_build_runtime_lib;
use crate::NativeOptions;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
pub(crate) const INTERRUPTED_MESSAGE: &str = "native compilation interrupted";

fn is_interrupted(interrupt: Option<&Arc<AtomicBool>>) -> bool {
    interrupt.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Runs a child command while polling a cooperative cancellation flag.
///
/// stdout and stderr are drained on helper threads so a verbose compiler
/// cannot block on a full pipe. When interrupted, the child is killed and
/// reaped before returning `Err(INTERRUPTED_MESSAGE)`.
pub(crate) fn run_command_interruptible(
    command: &mut Command,
    interrupt: Option<&Arc<AtomicBool>>,
    label: &str,
) -> Result<std::process::Output, String> {
    if is_interrupted(interrupt) {
        return Err(INTERRUPTED_MESSAGE.to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                unsafe extern "C" {
                    fn setpgid(pid: i32, pgid: i32) -> i32;
                }
                if setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("{label}: {error}"))?;
    #[cfg(windows)]
    let job = assign_windows_job(&child);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    let stdout_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stdout {
            let _ = stream.read_to_end(&mut bytes);
        }
        let _ = stdout_tx.send(bytes);
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stderr {
            let _ = stream.read_to_end(&mut bytes);
        }
        let _ = stderr_tx.send(bytes);
    });
    let reap_readers = |timeout: bool,
                        stdout_reader: std::thread::JoinHandle<()>,
                        stderr_reader: std::thread::JoinHandle<()>|
     -> (Vec<u8>, Vec<u8>) {
        if timeout {
            let stdout = stdout_rx
                .recv_timeout(Duration::from_millis(200))
                .unwrap_or_default();
            let stderr = stderr_rx
                .recv_timeout(Duration::from_millis(200))
                .unwrap_or_default();
            if stdout.is_empty() {
                drop(stdout_reader);
            } else {
                let _ = stdout_reader.join();
            }
            if stderr.is_empty() {
                drop(stderr_reader);
            } else {
                let _ = stderr_reader.join();
            }
            (stdout, stderr)
        } else {
            let stdout = stdout_rx.recv().unwrap_or_default();
            let stderr = stderr_rx.recv().unwrap_or_default();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            (stdout, stderr)
        }
    };
    let status = loop {
        if is_interrupted(interrupt) {
            kill_process_tree(&child);
            #[cfg(windows)]
            if let Some(job) = &job {
                job.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            #[cfg(windows)]
            drop(job);
            let _ = reap_readers(true, stdout_reader, stderr_reader);
            return Err(INTERRUPTED_MESSAGE.to_owned());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
            Err(error) => {
                kill_process_tree(&child);
                #[cfg(windows)]
                if let Some(job) = &job {
                    job.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                #[cfg(windows)]
                drop(job);
                let _ = reap_readers(true, stdout_reader, stderr_reader);
                return Err(format!("{label}: {error}"));
            }
        }
    };
    #[cfg(windows)]
    drop(job);
    let (stdout, stderr) = reap_readers(false, stdout_reader, stderr_reader);
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Compiler {
    program: String,
    leading_args: Vec<String>,
}

impl Compiler {
    fn from_spec(spec: &str) -> Option<Self> {
        let mut parts = split_command_spec(spec).into_iter();
        let program = parts.next()?;
        Some(Self {
            program,
            leading_args: parts.collect(),
        })
    }

    fn display(&self) -> String {
        if self.leading_args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.leading_args.join(" "))
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.leading_args);
        command
    }
}

/// Splits a compiler specification such as `ccache clang` into words,
/// honoring single- and double-quoted segments.
fn split_command_spec(spec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = spec.chars();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') if ch == '\'' => quote = None,
            Some('"') if ch == '"' => quote = None,
            Some('"') if ch == '\\' => {
                if let Some(next @ ('"' | '\\')) = chars.next() {
                    current.push(next);
                } else {
                    current.push(ch);
                }
            }
            Some(active) if ch == active => quote = None,
            Some(_) => current.push(ch),
            None if ch == '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn pick_compiler(interrupt: Option<&Arc<AtomicBool>>) -> Result<&'static Compiler, String> {
    static COMPILER: OnceLock<Compiler> = OnceLock::new();
    if let Some(compiler) = COMPILER.get() {
        return Ok(compiler);
    }
    let compiler = if let Ok(spec) = std::env::var("CC") {
        if let Some(compiler) = Compiler::from_spec(&spec) {
            compiler
        } else {
            Compiler {
                program: "cc".to_string(),
                leading_args: Vec::new(),
            }
        }
    } else {
        let mut selected = None;
        for candidate in ["clang", "gcc", "cc"] {
            let mut command = Command::new(candidate);
            command.arg("--version");
            let available = match run_command_interruptible(
                &mut command,
                interrupt,
                &format!("probing C compiler `{candidate}`"),
            ) {
                Ok(output) => output.status.success(),
                Err(error) if error == INTERRUPTED_MESSAGE => return Err(error),
                Err(_) => false,
            };
            if available {
                selected = Some(Compiler {
                    program: candidate.to_string(),
                    leading_args: Vec::new(),
                });
                break;
            }
        }
        selected.unwrap_or_else(|| Compiler {
            program: "cc".to_string(),
            leading_args: Vec::new(),
        })
    };
    Ok(COMPILER.get_or_init(|| compiler))
}

fn compiler_target(
    compiler: &Compiler,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<&'static str, String> {
    static TARGET: OnceLock<String> = OnceLock::new();
    if std::env::var_os("CC").is_some() {
        // User-supplied compiler commands may be wrappers; probing them with
        // `-dumpmachine` would bypass the interruptible command path.
        return Ok(TARGET.get_or_init(String::new).as_str());
    }
    if let Some(target) = TARGET.get() {
        return Ok(target.as_str());
    }
    let mut command = compiler.command();
    command.arg("-dumpmachine");
    let target =
        match run_command_interruptible(&mut command, interrupt, "probing C compiler target") {
            Ok(output) if output.status.success() => {
                String::from_utf8_lossy(&output.stdout).trim().to_owned()
            }
            Ok(_) => String::new(),
            Err(error) => return Err(error),
        };
    Ok(TARGET.get_or_init(|| target).as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkerFlavor {
    WindowsMsvc,
    WindowsGnu,
    Darwin,
    Elf,
}

impl LinkerFlavor {
    fn from_target(triple: &str) -> Self {
        if triple.contains("msvc") || (triple.is_empty() && cfg!(target_env = "msvc")) {
            Self::WindowsMsvc
        } else if triple.contains("windows")
            || triple.contains("mingw")
            || (triple.is_empty() && cfg!(windows))
        {
            Self::WindowsGnu
        } else if triple.contains("apple") || (triple.is_empty() && cfg!(target_os = "macos")) {
            Self::Darwin
        } else {
            Self::Elf
        }
    }

    fn is_windows(self) -> bool {
        matches!(self, Self::WindowsMsvc | Self::WindowsGnu)
    }

    fn rust_target(self, c_target: &str) -> Option<String> {
        let arch = match c_target.split('-').next()? {
            "amd64" => "x86_64",
            "arm64" => "aarch64",
            arch => arch,
        };
        let canonical = match (self, arch) {
            (Self::WindowsMsvc, "x86_64") => Some("x86_64-pc-windows-msvc"),
            (Self::WindowsMsvc, "aarch64") => Some("aarch64-pc-windows-msvc"),
            (Self::WindowsMsvc, "i386" | "i486" | "i586" | "i686") => Some("i686-pc-windows-msvc"),
            (Self::WindowsGnu, "x86_64") => Some("x86_64-pc-windows-gnu"),
            (Self::WindowsGnu, "i386" | "i486" | "i586" | "i686") => Some("i686-pc-windows-gnu"),
            (Self::Darwin, "x86_64") => Some("x86_64-apple-darwin"),
            (Self::Darwin, "aarch64") => Some("aarch64-apple-darwin"),
            (Self::Elf, "x86_64") => Some("x86_64-unknown-linux-gnu"),
            (Self::Elf, "aarch64") => Some("aarch64-unknown-linux-gnu"),
            (Self::Elf, "riscv64") => Some("riscv64gc-unknown-linux-gnu"),
            (Self::Elf, "arm") | (Self::Elf, "armv7") => Some("armv7-unknown-linux-gnueabihf"),
            _ => None,
        };
        if canonical.is_some() {
            canonical.map(str::to_owned)
        } else if c_target.contains("linux") || c_target.contains("apple") {
            Some(c_target.to_owned())
        } else {
            None
        }
    }

    fn link_system_libraries(self, command: &mut Command, options: &NativeOptions) {
        if self.is_windows() {
            // Use driver-level library names. A bare *.lib is treated as an
            // input file by clang before the linker can search the SDK paths.
            command.args([
                "-lkernel32",
                "-lws2_32",
                "-luserenv",
                "-lbcrypt",
                "-lntdll",
                "-ladvapi32",
                "-ldbghelp",
                "-lsynchronization",
            ]);
        }
        match self {
            Self::WindowsMsvc => {
                command.args(["-Wl,/OPT:REF", "-Wl,/OPT:ICF"]);
            }
            Self::Darwin => {
                command.args(["-lm", "-lpthread", "-liconv", "-Wl,-dead_strip"]);
                if options.opt_level > 0 && !options.sanitize {
                    // Localize symbols so -dead_strip can discard unused C
                    // and Rust runtime entry points.
                    command.args(["-Wl,-x", "-Wl,-exported_symbols_list,/dev/null"]);
                    if options.opt_level >= 3 {
                        command.arg("-Wl,-S");
                    }
                }
            }
            Self::WindowsGnu | Self::Elf => {
                if self == Self::Elf {
                    command.args(["-lm", "-lpthread", "-ldl"]);
                }
                command.arg("-Wl,--gc-sections");
                if options.opt_level > 0 && !options.sanitize {
                    command.arg("-Wl,-s");
                }
            }
        }
    }
}

#[derive(Clone, Default)]
struct BoehmFlags {
    compile: Vec<String>,
    link: Vec<String>,
}

fn detect_boehm_gc(
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<&'static Option<BoehmFlags>, String> {
    static BOEHM: OnceLock<Option<BoehmFlags>> = OnceLock::new();
    if let Some(detected) = BOEHM.get() {
        return Ok(detected);
    }
    let flags = |mode| -> Result<Option<Vec<String>>, String> {
        let mut command = Command::new("pkg-config");
        command.args([mode, "bdw-gc"]);
        let output = match run_command_interruptible(&mut command, interrupt, "probing Boehm GC") {
            Ok(output) => output,
            Err(error) if error == INTERRUPTED_MESSAGE => return Err(error),
            Err(_) => return Ok(None),
        };
        Ok(output
            .status
            .success()
            .then(|| split_command_spec(&String::from_utf8_lossy(&output.stdout))))
    };
    let detected = if let (Some(compile), Some(link)) = (flags("--cflags")?, flags("--libs")?) {
        Some(BoehmFlags { compile, link })
    } else {
        let mut found = None;
        for prefix in ["/usr", "/usr/local", "/opt/homebrew", "/opt/local"] {
            let include = Path::new(prefix).join("include");
            let header = include.join("gc/gc.h");
            let library = Path::new(prefix).join("lib/libgc.so");
            let library = library.exists()
                || Path::new(prefix).join("lib/libgc.a").exists()
                || Path::new(prefix).join("lib/libgc.dylib").exists();
            if header.is_file() && library {
                found = Some(BoehmFlags {
                    compile: vec![format!("-I{}", include.display())],
                    link: vec![
                        format!("-L{}", Path::new(prefix).join("lib").display()),
                        "-lgc".to_owned(),
                    ],
                });
                break;
            }
        }
        found
    };
    Ok(BOEHM.get_or_init(|| detected))
}

struct Toolchain {
    compiler: &'static Compiler,
    target: &'static str,
    linker: LinkerFlavor,
    use_boehm: bool,
    boehm_flags: BoehmFlags,
}

impl Toolchain {
    fn resolve(options: &NativeOptions) -> Result<Self, String> {
        let compiler = pick_compiler(options.interrupt.as_ref())?;
        let target = compiler_target(compiler, options.interrupt.as_ref())?;
        let detected = detect_boehm_gc(options.interrupt.as_ref())?;
        let (use_boehm, boehm_flags) = match options.use_boehm_gc {
            Some(true) => (
                true,
                detected
                    .clone()
                    .ok_or_else(|| {
                        "Boehm GC was requested, but bdw-gc headers/library were not found via pkg-config or standard paths".to_owned()
                    })?,
            ),
            Some(false) => (false, BoehmFlags::default()),
            None => (detected.is_some(), detected.clone().unwrap_or_default()),
        };
        Ok(Self {
            compiler,
            target,
            linker: LinkerFlavor::from_target(target),
            use_boehm,
            boehm_flags,
        })
    }

    fn apply_flags(&self, command: &mut Command, options: &NativeOptions) {
        command
            .arg("-std=c11")
            .arg("-Wall")
            .arg("-Wextra")
            .arg("-Werror");
        if self.linker.is_windows() {
            command.arg("-D_CRT_SECURE_NO_WARNINGS");
        }
        if options.sanitize && !self.linker.is_windows() {
            command
                .arg("-fsanitize=address,undefined")
                .arg("-fno-omit-frame-pointer")
                .arg("-g");
        }
        // Clang emits one section per function/data item on every supported
        // target, including COFF. This lets the platform linker discard
        // optional runtime modules without relying on a Unix-only `strip`.
        command.arg("-ffunction-sections").arg("-fdata-sections");
        if options.opt_level > 0 {
            command.arg(format!("-O{}", options.opt_level));
        }
        if self.use_boehm {
            command.arg("-DTSP_USE_BOEHM_GC");
            command.args(&self.boehm_flags.compile);
        }
    }

    fn link_runtime(&self, command: &mut Command, options: &NativeOptions, runtime_lib: &Path) {
        command.arg(runtime_lib);
        if self.use_boehm {
            if self.boehm_flags.link.is_empty() {
                command.arg("-lgc");
            } else {
                command.args(&self.boehm_flags.link);
            }
        }
        self.linker.link_system_libraries(command, options);
    }
}

pub(crate) struct TempDirGuard {
    pub(crate) path: PathBuf,
}

impl TempDirGuard {
    fn create(label: &str) -> Result<Self, String> {
        Self::create_in(&std::env::temp_dir(), label)
    }

    pub(crate) fn create_in(parent: &Path, label: &str) -> Result<Self, String> {
        for _ in 0..64 {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = parent.join(format!(
                "tsp-{label}-{}-{timestamp}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!("failed to create {}: {error}", path.display()));
                }
            }
        }
        Err(format!(
            "failed to allocate a unique temporary directory for {label}"
        ))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn ensure_output_parent(output_bin: &Path) -> Result<(), String> {
    if let Some(parent) = output_bin.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "failed to create output directory {}: {error}",
                    parent.display()
                )
            })?;
        }
    }
    Ok(())
}

fn invoke_compiler(
    command: &mut Command,
    compiler: &Compiler,
    context: &str,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<(), String> {
    let output = run_command_interruptible(
        command,
        interrupt,
        &format!("failed to invoke C compiler `{}`", compiler.display()),
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "C compiler `{}` failed while {context} with status {}:\n{stderr}{stdout}",
            compiler.display(),
            output.status
        ));
    }
    Ok(())
}

pub(crate) fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn runtime_cache_key(toolchain: &Toolchain, options: &NativeOptions) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    hash_bytes(&mut hash, toolchain.compiler.program.as_bytes());
    hash_bytes(&mut hash, &[0]);
    for arg in &toolchain.compiler.leading_args {
        hash_bytes(&mut hash, arg.as_bytes());
        hash_bytes(&mut hash, &[0]);
    }
    hash_bytes(&mut hash, std::env::consts::OS.as_bytes());
    hash_bytes(&mut hash, std::env::consts::ARCH.as_bytes());
    hash_bytes(&mut hash, toolchain.target.as_bytes());
    hash_bytes(&mut hash, &[0]);
    hash_bytes(&mut hash, &[options.opt_level, u8::from(options.sanitize)]);
    hash_bytes(&mut hash, &[u8::from(toolchain.use_boehm)]);
    if let Some(ar) = std::env::var_os("AR") {
        hash_bytes(&mut hash, ar.to_string_lossy().as_bytes());
    }
    if let Some(deployment_target) = std::env::var_os("MACOSX_DEPLOYMENT_TARGET") {
        hash_bytes(&mut hash, deployment_target.to_string_lossy().as_bytes());
    }
    for flag in &toolchain.boehm_flags.compile {
        hash_bytes(&mut hash, flag.as_bytes());
        hash_bytes(&mut hash, &[0]);
    }
    hash_bytes(&mut hash, RUNTIME_HEADER.as_bytes());
    hash_bytes(&mut hash, RUNTIME_FFI_HEADER.as_bytes());
    for (name, source) in RUNTIME_FILES {
        hash_bytes(&mut hash, name.as_bytes());
        hash_bytes(&mut hash, &[0]);
        hash_bytes(&mut hash, source.as_bytes());
        hash_bytes(&mut hash, &[0]);
    }
    format!("{hash:016x}")
}

enum RuntimeObjects {
    Archive(PathBuf),
    Loose {
        objects: Vec<PathBuf>,
        _temp: TempDirGuard,
    },
}

impl RuntimeObjects {
    fn add_to(&self, command: &mut Command) {
        match self {
            Self::Archive(archive) => command.arg(archive),
            Self::Loose { objects, .. } => command.args(objects),
        };
    }
}

fn archiver_command(program: &Path, archive: &Path, msvc: bool) -> Command {
    let mut command = Command::new(program);
    if msvc {
        let mut output = OsString::from("/OUT:");
        output.push(archive);
        command.arg("/NOLOGO").arg(output);
    } else {
        command.arg("rcs").arg(archive);
    }
    command
}

fn create_runtime_archive(
    linker: LinkerFlavor,
    archive: &Path,
    objects: &[PathBuf],
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<bool, String> {
    let configured = std::env::var_os("AR").filter(|ar| !ar.is_empty());
    let mut candidates = vec![PathBuf::from("llvm-ar"), PathBuf::from("ar")];
    if linker == LinkerFlavor::WindowsMsvc {
        candidates.push(PathBuf::from("lib.exe"));
    }
    if let Some(ar) = configured {
        candidates.insert(0, ar.into());
    }
    let mut first_failure = None;
    for candidate in candidates {
        let msvc = candidate
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("lib") || name.eq_ignore_ascii_case("llvm-lib")
            });
        let mut command = archiver_command(&candidate, archive, msvc);
        command.args(objects);
        let failure = match run_command_interruptible(
            &mut command,
            interrupt,
            &format!("failed to invoke archiver {candidate:?}"),
        ) {
            Ok(output) if output.status.success() => return Ok(true),
            // Some toolchain shims report command-not-found as exit 127.
            Ok(output) if output.status.code() == Some(127) => continue,
            Ok(output) => format!(
                "archiver {candidate:?} failed with status {}: {}{}",
                output.status,
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            ),
            Err(error)
                if error.contains("os error 2")
                    || error.contains("No such file")
                    || error.contains("not found")
                    || error.contains("cannot find") =>
            {
                continue;
            }
            Err(error) => error,
        };
        first_failure.get_or_insert(failure);
        // A failed archiver may have left a partial archive that the next
        // candidate would try to update instead of recreating.
        if let Err(error) = fs::remove_file(archive) {
            if error.kind() != ErrorKind::NotFound {
                return Err(format!("failed to remove {}: {error}", archive.display()));
            }
        }
    }
    first_failure.map_or(Ok(false), Err)
}

fn compile_runtime_archive(
    toolchain: &Toolchain,
    options: &NativeOptions,
) -> Result<RuntimeObjects, String> {
    let cache_dir = std::env::temp_dir().join("tsp-runtime-cache");
    fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("failed to create {}: {error}", cache_dir.display()))?;
    let key = runtime_cache_key(toolchain, options);
    let suffix = if toolchain.linker == LinkerFlavor::WindowsMsvc {
        "lib"
    } else {
        "a"
    };
    let cached = cache_dir.join(format!("libtsp_c_runtime-{key}.{suffix}"));
    if cached.is_file() {
        return Ok(RuntimeObjects::Archive(cached));
    }

    // Put the staging directory beside the cache entry so publishing is atomic
    // even when multiple compiler processes populate the same cache key.
    let temp = TempDirGuard::create_in(&cache_dir, "runtime-build")?;
    write_source(&temp.path.join("tsp_runtime.h"), RUNTIME_HEADER)?;
    write_source(&temp.path.join("tsp_runtime_ffi.h"), RUNTIME_FFI_HEADER)?;
    let mut objects = Vec::with_capacity(RUNTIME_FILES.len());
    for (name, source) in RUNTIME_FILES {
        let source_path = temp.path.join(name);
        let object_path = source_path.with_extension("o");
        write_source(&source_path, source)?;
        let mut command = toolchain.compiler.command();
        toolchain.apply_flags(&mut command, options);
        command
            .arg("-c")
            .arg(&source_path)
            .arg("-o")
            .arg(&object_path);
        invoke_compiler(
            &mut command,
            toolchain.compiler,
            &format!("compiling {name}"),
            options.interrupt.as_ref(),
        )?;
        objects.push(object_path);
    }

    let archive = temp.path.join(format!("runtime.{suffix}"));
    if !create_runtime_archive(
        toolchain.linker,
        &archive,
        &objects,
        options.interrupt.as_ref(),
    )? {
        if toolchain.linker.is_windows() {
            return Ok(RuntimeObjects::Loose {
                objects,
                _temp: temp,
            });
        }
        return Err("no archiver found; set AR or install llvm-ar or ar".to_string());
    }
    match fs::rename(&archive, &cached) {
        Ok(()) => Ok(RuntimeObjects::Archive(cached)),
        Err(_) if cached.is_file() => Ok(RuntimeObjects::Archive(cached)),
        Err(error) => Err(format!(
            "failed to publish runtime archive {}: {error}",
            cached.display()
        )),
    }
}

fn write_source(path: &Path, source: &str) -> Result<(), String> {
    fs::write(path, source).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Compiles a self-contained C11 translation unit to a native executable.
pub fn compile_c_to_binary(
    c_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let toolchain = Toolchain::resolve(options)?;
    let temp = TempDirGuard::create("native")?;
    let source_path = temp.path.join("program.c");
    fs::write(&source_path, c_source)
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;
    ensure_output_parent(output_bin)?;

    let mut command = toolchain.compiler.command();
    toolchain.apply_flags(&mut command, options);
    command.arg(&source_path).arg("-o").arg(output_bin);
    let runtime_target = toolchain.linker.rust_target(toolchain.target);
    let runtime_lib =
        locate_or_build_runtime_lib(runtime_target.as_deref(), options.interrupt.as_ref())?;
    toolchain.link_runtime(&mut command, options, &runtime_lib);
    invoke_compiler(
        &mut command,
        toolchain.compiler,
        "compiling C source",
        options.interrupt.as_ref(),
    )
}

/// Compiles a user-only translation unit (which includes `tsp_runtime.h`) and
/// links it against the cached precompiled runtime archive.
pub fn compile_user_source_to_binary(
    user_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let toolchain = Toolchain::resolve(options)?;
    let runtime_archive = compile_runtime_archive(&toolchain, options)?;
    let runtime_target = toolchain.linker.rust_target(toolchain.target);
    let runtime_lib =
        locate_or_build_runtime_lib(runtime_target.as_deref(), options.interrupt.as_ref())?;
    let temp = TempDirGuard::create("native-user")?;
    let header_path = temp.path.join("tsp_runtime.h");
    fs::write(&header_path, runtime_header_bundle())
        .map_err(|error| format!("failed to write {}: {error}", header_path.display()))?;
    let source_path = temp.path.join("program.c");
    fs::write(&source_path, user_source)
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;
    ensure_output_parent(output_bin)?;

    let mut command = toolchain.compiler.command();
    toolchain.apply_flags(&mut command, options);
    command.arg("-I").arg(&temp.path).arg(&source_path);
    runtime_archive.add_to(&mut command);
    command.arg("-o").arg(output_bin);
    toolchain.link_runtime(&mut command, options, &runtime_lib);
    invoke_compiler(
        &mut command,
        toolchain.compiler,
        "linking the native program",
        options.interrupt.as_ref(),
    )
}

#[cfg(test)]
mod tests;
