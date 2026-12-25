//! Host C compiler driver for `tsp-backend-c`.
//!
//! Compiles a small user translation unit and links it against a precompiled
//! runtime object cached under the system temporary directory.  The cache key
//! covers the compiler invocation, optimization/sanitizer/GC settings, and the
//! embedded runtime sources, and entries are published atomically so parallel
//! builds can share them safely.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::emit::{runtime_bundle, RUNTIME_HEADER};
use crate::NativeOptions;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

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
    for ch in spec.chars() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => current.push(ch),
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

fn pick_compiler() -> &'static Compiler {
    static COMPILER: OnceLock<Compiler> = OnceLock::new();
    COMPILER.get_or_init(|| {
        if let Ok(spec) = std::env::var("CC") {
            if let Some(compiler) = Compiler::from_spec(&spec) {
                return compiler;
            }
        }
        for candidate in ["clang", "cc"] {
            let available = Command::new(candidate)
                .arg("--version")
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false);
            if available {
                return Compiler {
                    program: candidate.to_string(),
                    leading_args: Vec::new(),
                };
            }
        }
        Compiler {
            program: "cc".to_string(),
            leading_args: Vec::new(),
        }
    })
}

fn detect_boehm_gc() -> &'static Option<Vec<String>> {
    static BOEHM: OnceLock<Option<Vec<String>>> = OnceLock::new();
    BOEHM.get_or_init(|| {
        let output = Command::new("pkg-config")
            .args(["--cflags", "--libs", "bdw-gc"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let flags = text
            .split_whitespace()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if flags.is_empty() {
            None
        } else {
            Some(flags)
        }
    })
}

struct Toolchain {
    compiler: &'static Compiler,
    use_boehm: bool,
    boehm_flags: Vec<String>,
}

impl Toolchain {
    fn resolve(options: &NativeOptions) -> Self {
        let compiler = pick_compiler();
        let detected = detect_boehm_gc();
        let (use_boehm, boehm_flags) = match options.use_boehm_gc {
            Some(true) => (true, detected.clone().unwrap_or_default()),
            Some(false) => (false, Vec::new()),
            None => (detected.is_some(), detected.clone().unwrap_or_default()),
        };
        Self {
            compiler,
            use_boehm,
            boehm_flags,
        }
    }

    fn apply_flags(&self, command: &mut Command, options: &NativeOptions) {
        command
            .arg("-std=c11")
            .arg("-Wall")
            .arg("-Wextra")
            .arg("-Werror");
        if cfg!(target_os = "windows") {
            command.arg("-D_CRT_SECURE_NO_WARNINGS");
        }
        if options.sanitize && !cfg!(target_os = "windows") {
            command
                .arg("-fsanitize=address,undefined")
                .arg("-fno-omit-frame-pointer")
                .arg("-g");
        }
        if options.opt_level > 0 {
            command.arg(format!("-O{}", options.opt_level));
        }
        if self.use_boehm {
            command.arg("-DTSP_USE_BOEHM_GC");
            for flag in &self.boehm_flags {
                command.arg(flag);
            }
            if self.boehm_flags.is_empty() {
                command.arg("-lgc");
            }
        }
    }
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn create(label: &str) -> Result<Self, String> {
        for _ in 0..64 {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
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
) -> Result<(), String> {
    let output = command.output().map_err(|error| {
        format!(
            "failed to invoke C compiler `{}`: {error}",
            compiler.display()
        )
    })?;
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

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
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
    hash_bytes(&mut hash, &[options.opt_level, u8::from(options.sanitize)]);
    hash_bytes(&mut hash, &[u8::from(toolchain.use_boehm)]);
    for flag in &toolchain.boehm_flags {
        hash_bytes(&mut hash, flag.as_bytes());
        hash_bytes(&mut hash, &[0]);
    }
    hash_bytes(&mut hash, RUNTIME_HEADER.as_bytes());
    hash_bytes(&mut hash, runtime_bundle().as_bytes());
    format!("{hash:016x}")
}

fn compile_runtime_object(
    toolchain: &Toolchain,
    options: &NativeOptions,
) -> Result<PathBuf, String> {
    let cache_dir = std::env::temp_dir().join("tsp-runtime-cache");
    fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("failed to create {}: {error}", cache_dir.display()))?;
    let key = runtime_cache_key(toolchain, options);
    let cached = cache_dir.join(format!("runtime-{key}.o"));
    if cached.exists() {
        return Ok(cached);
    }

    let temp = TempDirGuard::create("runtime-build")?;
    let header_path = temp.path.join("tsp_runtime.h");
    fs::write(&header_path, RUNTIME_HEADER)
        .map_err(|error| format!("failed to write {}: {error}", header_path.display()))?;
    let source_path = temp.path.join("tsp_runtime.c");
    fs::write(&source_path, runtime_bundle())
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;

    let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temp_object = cache_dir.join(format!(".runtime-{key}-{}-{id}.o.tmp", std::process::id()));
    let mut command = toolchain.compiler.command();
    toolchain.apply_flags(&mut command, options);
    command
        .arg("-I")
        .arg(&temp.path)
        .arg("-c")
        .arg(&source_path)
        .arg("-o")
        .arg(&temp_object);
    let compiled = invoke_compiler(&mut command, toolchain.compiler, "compiling the C runtime");
    if let Err(error) = compiled {
        let _ = fs::remove_file(&temp_object);
        return Err(error);
    }

    match fs::rename(&temp_object, &cached) {
        Ok(()) => Ok(cached),
        Err(_) if cached.exists() => {
            let _ = fs::remove_file(&temp_object);
            Ok(cached)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_object);
            Err(format!(
                "failed to publish cached runtime object {}: {error}",
                cached.display()
            ))
        }
    }
}

/// Compiles a self-contained C11 translation unit to a native executable.
pub fn compile_c_to_binary(
    c_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let toolchain = Toolchain::resolve(options);
    let temp = TempDirGuard::create("native")?;
    let source_path = temp.path.join("program.c");
    fs::write(&source_path, c_source)
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;
    ensure_output_parent(output_bin)?;

    let mut command = toolchain.compiler.command();
    toolchain.apply_flags(&mut command, options);
    command.arg(&source_path).arg("-o").arg(output_bin);
    if !cfg!(target_os = "windows") {
        command.arg("-lm");
    }
    invoke_compiler(&mut command, toolchain.compiler, "compiling C source")
}

/// Compiles a user-only translation unit (which includes `tsp_runtime.h`) and
/// links it against the cached precompiled runtime object.
pub fn compile_user_source_to_binary(
    user_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let toolchain = Toolchain::resolve(options);
    let runtime_object = compile_runtime_object(&toolchain, options)?;
    let temp = TempDirGuard::create("native-user")?;
    let header_path = temp.path.join("tsp_runtime.h");
    fs::write(&header_path, RUNTIME_HEADER)
        .map_err(|error| format!("failed to write {}: {error}", header_path.display()))?;
    let source_path = temp.path.join("program.c");
    fs::write(&source_path, user_source)
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;
    ensure_output_parent(output_bin)?;

    let mut command = toolchain.compiler.command();
    toolchain.apply_flags(&mut command, options);
    command
        .arg("-I")
        .arg(&temp.path)
        .arg(&source_path)
        .arg(&runtime_object)
        .arg("-o")
        .arg(output_bin);
    if !cfg!(target_os = "windows") {
        command.arg("-lm");
    }
    invoke_compiler(
        &mut command,
        toolchain.compiler,
        "linking the native program",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_command_spec_handles_multiple_words_and_quotes() {
        assert_eq!(split_command_spec("ccache clang"), ["ccache", "clang"]);
        assert_eq!(
            split_command_spec("  ccache   /usr/bin/clang  "),
            ["ccache", "/usr/bin/clang"]
        );
        assert_eq!(
            split_command_spec("\"/opt/My Tools/clang\" -target x86_64"),
            ["/opt/My Tools/clang", "-target", "x86_64"]
        );
        assert_eq!(
            split_command_spec("'ccache' \"clang -wrapper\""),
            ["ccache", "clang -wrapper"]
        );
        assert!(split_command_spec("   ").is_empty());
        assert_eq!(Compiler::from_spec("   "), None);
        let compiler = Compiler::from_spec("ccache clang").expect("compiler spec");
        assert_eq!(compiler.program, "ccache");
        assert_eq!(compiler.leading_args, ["clang"]);
        assert_eq!(compiler.display(), "ccache clang");
    }

    #[test]
    fn runtime_cache_key_covers_compiler_and_build_flags() {
        let compiler: &'static Compiler = Box::leak(Box::new(Compiler {
            program: "ccache".to_string(),
            leading_args: vec!["clang".to_string()],
        }));
        let toolchain = Toolchain {
            compiler,
            use_boehm: false,
            boehm_flags: Vec::new(),
        };
        let options = NativeOptions {
            opt_level: 0,
            sanitize: false,
            use_boehm_gc: Some(false),
        };
        let key = runtime_cache_key(&toolchain, &options);
        assert_eq!(key.len(), 16);
        assert_eq!(key, runtime_cache_key(&toolchain, &options));

        let optimized = NativeOptions {
            opt_level: 2,
            ..options.clone()
        };
        let sanitized = NativeOptions {
            sanitize: true,
            ..options.clone()
        };
        assert_ne!(key, runtime_cache_key(&toolchain, &optimized));
        assert_ne!(key, runtime_cache_key(&toolchain, &sanitized));

        let with_gc = Toolchain {
            compiler,
            use_boehm: true,
            boehm_flags: vec!["-I/gc".to_string()],
        };
        assert_ne!(key, runtime_cache_key(&with_gc, &options));

        let other_compiler: &'static Compiler = Box::leak(Box::new(Compiler {
            program: "clang".to_string(),
            leading_args: Vec::new(),
        }));
        let other_toolchain = Toolchain {
            compiler: other_compiler,
            use_boehm: false,
            boehm_flags: Vec::new(),
        };
        assert_ne!(key, runtime_cache_key(&other_toolchain, &options));
    }
}
