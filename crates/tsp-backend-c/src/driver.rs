//! Host C compiler driver for `tsp-backend-c`.
//!
//! Writes the generated C11 translation unit into a unique temporary
//! directory, invokes the system `clang`/`cc` with strict warnings, optional
//! sanitizers, optimization, and Boehm GC detection, then removes all
//! temporary files.  The produced executable is written directly to the
//! caller-provided path.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::NativeOptions;

fn pick_compiler() -> String {
    if let Ok(compiler) = std::env::var("CC") {
        if !compiler.trim().is_empty() {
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
            return candidate.to_string();
        }
    }
    "cc".to_string()
}

fn detect_boehm_gc() -> Option<Vec<String>> {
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
}

fn unique_temp_dir() -> PathBuf {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("tsp-native-{}-{timestamp}", std::process::id()))
}

/// Compiles `c_source` to a native executable at `output_bin`.
pub fn compile_c_to_binary(
    c_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
) -> Result<(), String> {
    let temp_dir = unique_temp_dir();
    fs::create_dir_all(&temp_dir)
        .map_err(|error| format!("failed to create {}: {error}", temp_dir.display()))?;

    let result = compile_in_temp_dir(c_source, output_bin, options, &temp_dir);
    let _ = fs::remove_dir_all(&temp_dir);
    result
}

fn compile_in_temp_dir(
    c_source: &str,
    output_bin: &Path,
    options: &NativeOptions,
    temp_dir: &Path,
) -> Result<(), String> {
    let source_path = temp_dir.join("program.c");
    fs::write(&source_path, c_source)
        .map_err(|error| format!("failed to write {}: {error}", source_path.display()))?;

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

    let compiler = pick_compiler();
    let mut command = Command::new(&compiler);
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

    let mut boehm_flags = Vec::new();
    let use_boehm = match options.use_boehm_gc {
        Some(true) => {
            boehm_flags = detect_boehm_gc().unwrap_or_default();
            true
        }
        Some(false) => false,
        None => {
            boehm_flags = detect_boehm_gc().unwrap_or_default();
            !boehm_flags.is_empty()
        }
    };
    if use_boehm {
        command.arg("-DTSP_USE_BOEHM_GC");
        for flag in &boehm_flags {
            command.arg(flag);
        }
        if boehm_flags.is_empty() {
            command.arg("-lgc");
        }
    }

    command.arg(&source_path);
    command.arg("-o").arg(output_bin);
    if !cfg!(target_os = "windows") {
        command.arg("-lm");
    }

    let output = command
        .output()
        .map_err(|error| format!("failed to invoke C compiler `{compiler}`: {error}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "C compiler `{compiler}` failed with status {}:\n{stderr}{stdout}",
            output.status
        ));
    }

    Ok(())
}
