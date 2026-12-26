//! Locates the Rust runtime static archive, building it in an isolated target
//! directory when running from a Cargo workspace.
//!
//! The isolated directory is essential: a test launched by `cargo test` holds
//! the workspace `target/` lock, so invoking Cargo against that same directory
//! would deadlock waiting for the parent process.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::NativeOptions;

static RUNTIME_LIB: OnceLock<Result<PathBuf, String>> = OnceLock::new();

fn runtime_library_names() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        if cfg!(target_env = "msvc") {
            &["tsp_runtime.lib", "libtsp_runtime.a"]
        } else {
            &["libtsp_runtime.a", "tsp_runtime.lib"]
        }
    } else {
        &["libtsp_runtime.a"]
    }
}

fn first_existing_in(directory: &Path) -> Option<PathBuf> {
    runtime_library_names()
        .iter()
        .map(|name| directory.join(name))
        .find(|path| path.is_file())
}

fn env_override() -> Option<PathBuf> {
    let configured = env::var_os("TSP_RUNTIME_LIB")?;
    if configured.is_empty() {
        return None;
    }
    let path = PathBuf::from(configured);
    path.is_file().then_some(path)
}

fn is_workspace_manifest(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|contents| contents.lines().any(|line| line.trim() == "[workspace]"))
        .unwrap_or(false)
}

fn workspace_root_from(start: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        if is_workspace_manifest(&ancestor.join("Cargo.toml")) {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn find_workspace_root() -> Option<PathBuf> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    workspace_root_from(manifest_dir)
        .or_else(|| {
            env::current_dir()
                .ok()
                .and_then(|cwd| workspace_root_from(&cwd))
        })
        .or_else(|| {
            env::current_exe()
                .ok()
                .and_then(|exe| workspace_root_from(&exe))
        })
}

fn target_root(workspace: &Path) -> PathBuf {
    match env::var_os("CARGO_TARGET_DIR") {
        Some(value) if !value.is_empty() => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                workspace.join(path)
            }
        }
        _ => workspace.join("target"),
    }
}

fn isolated_target_dir() -> PathBuf {
    env::temp_dir().join("tsp-runtime-cargo-target")
}

fn find_built_runtime_lib(target_dir: &Path) -> Option<PathBuf> {
    for profile in ["runtime-release", "release", "debug"] {
        if let Some(path) = first_existing_in(&target_dir.join(profile)) {
            return Some(path);
        }
    }
    let entries = fs::read_dir(target_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            for profile in ["runtime-release", "release", "debug"] {
                if let Some(found) = first_existing_in(&path.join(profile)) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn build_runtime_lib(workspace: &Path) -> Result<PathBuf, String> {
    let target_dir = isolated_target_dir();
    fs::create_dir_all(&target_dir).map_err(|error| {
        format!(
            "failed to create isolated runtime target directory {}: {error}",
            target_dir.display()
        )
    })?;
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let manifest = workspace.join("Cargo.toml");
    let output = Command::new(&cargo)
        .arg("build")
        .arg("--profile")
        .arg("runtime-release")
        .arg("-p")
        .arg("tsp-runtime")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .env("CARGO_TARGET_DIR", &target_dir)
        .output()
        .map_err(|error| {
            format!(
                "failed to invoke Cargo to build tsp-runtime with manifest {}: {error}",
                manifest.display()
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "Cargo failed to build tsp-runtime with status {}:\n{stderr}{stdout}",
            output.status
        ));
    }
    find_built_runtime_lib(&target_dir).ok_or_else(|| {
        format!(
            "Cargo built tsp-runtime but no static library was found under {}",
            target_dir.display()
        )
    })
}

fn resolve_runtime_lib() -> Result<PathBuf, String> {
    if let Some(path) = env_override() {
        return Ok(path);
    }
    let workspace = find_workspace_root();
    if let Some(executable) = env::current_exe().ok().as_deref().and_then(Path::parent) {
        if let Some(path) = first_existing_in(&executable.join("lib")) {
            return Ok(path);
        }
        let in_workspace_target = workspace.as_ref().is_some_and(|root| {
            let target = target_root(root);
            executable.starts_with(fs::canonicalize(&target).unwrap_or(target))
        });
        if !in_workspace_target {
            if let Some(path) = first_existing_in(executable) {
                return Ok(path);
            }
        }
    }
    let Some(workspace) = workspace else {
        return Err(format!(
            "could not locate {}: set TSP_RUNTIME_LIB or install the runtime library beside the executable under lib/",
            runtime_library_names().join(" or ")
        ));
    };
    // Let Cargo validate source-workspace artifacts. A previous release build
    // sitting under target/ may expose an older C ABI than the current CLI.
    build_runtime_lib(&workspace)
}

/// Returns the cache-aware path to `libtsp_runtime.a` (or Windows equivalent).
///
/// The result is computed once per process.  A nested Cargo build always uses
/// an isolated target directory so it cannot deadlock against a parent
/// `cargo test` invocation holding the workspace target lock.
pub(crate) fn locate_or_build_runtime_lib(_options: &NativeOptions) -> Result<PathBuf, String> {
    RUNTIME_LIB.get_or_init(resolve_runtime_lib).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_search_finds_this_repository_root() {
        let root = find_workspace_root().expect("workspace root");
        assert!(root.join("crates/tsp-runtime/Cargo.toml").is_file());
    }

    #[test]
    fn isolated_target_is_not_the_workspace_target() {
        let isolated = isolated_target_dir();
        if let Some(workspace) = find_workspace_root() {
            assert_ne!(isolated, target_root(&workspace));
        }
        assert!(isolated.ends_with("tsp-runtime-cargo-target"));
    }
}
