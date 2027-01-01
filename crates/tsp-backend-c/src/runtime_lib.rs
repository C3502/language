//! Locates the Rust runtime static archive, building it in an isolated target
//! directory when running from a Cargo workspace.
//!
//! The isolated directory is essential: a test launched by `cargo test` holds
//! the workspace `target/` lock, so invoking Cargo against that same directory
//! would deadlock waiting for the parent process.

use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::driver::{hash_bytes, run_command_interruptible, TempDirGuard, INTERRUPTED_MESSAGE};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    target_triple: Option<String>,
    profile: String,
    env_override: Option<PathBuf>,
    workspace_fingerprint: String,
}

static RUNTIME_LIB: OnceLock<Mutex<HashMap<CacheKey, PathBuf>>> = OnceLock::new();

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

fn hash_part(hash: &mut u64, bytes: &[u8]) {
    hash_bytes(hash, &(bytes.len() as u64).to_le_bytes());
    hash_bytes(hash, bytes);
}

fn hash_file(hash: &mut u64, path: &Path, name: &Path) -> Result<(), String> {
    hash_part(hash, name.as_os_str().as_encoded_bytes());
    let bytes =
        fs::read(path).map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    hash_part(hash, &bytes);
    Ok(())
}

fn hash_sources(hash: &mut u64, root: &Path, directory: &Path) -> Result<(), String> {
    let mut visited = HashSet::new();
    hash_sources_visited(hash, root, directory, &mut visited)
}

fn hash_sources_visited(
    hash: &mut u64,
    root: &Path,
    directory: &Path,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    let canonical = fs::canonicalize(directory)
        .map_err(|error| format!("failed to resolve {}: {error}", directory.display()))?;
    if !visited.insert(canonical) {
        return Ok(());
    }
    let mut entries = fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|e| e.path()))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| format!("failed to list {}: {error}", directory.display()))?;
    entries.sort_unstable();
    for path in entries {
        if path.is_dir() {
            hash_sources_visited(hash, root, &path, visited)?;
        } else {
            // Include non-Rust inputs too (e.g. include_bytes! data).
            hash_file(hash, &path, path.strip_prefix(root).unwrap_or(&path))?;
        }
    }
    Ok(())
}

fn runtime_fingerprint(
    workspace: &Path,
    cargo: &OsStr,
    target: Option<&OsStr>,
    rustc_version: &[u8],
) -> Result<String, String> {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for part in [
        b"tsp-runtime-v1".as_slice(),
        env::consts::OS.as_bytes(),
        env::consts::ARCH.as_bytes(),
        cargo.as_encoded_bytes(),
        target.unwrap_or_default().as_encoded_bytes(),
        rustc_version,
    ] {
        hash_part(&mut hash, part);
    }
    let mut environment: Vec<_> = env::vars_os()
        .filter(|(key, _)| {
            let key = key.to_string_lossy();
            matches!(
                key.as_ref(),
                "TARGET"
                    | "HOST"
                    | "MACOSX_DEPLOYMENT_TARGET"
                    | "SDKROOT"
                    | "RUSTFLAGS"
                    | "RUSTC"
                    | "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
                    | "RUSTUP_TOOLCHAIN"
                    | "CARGO_ENCODED_RUSTFLAGS"
            ) || key.starts_with("CARGO_BUILD_")
                || key.starts_with("CARGO_PROFILE_")
                || (key.starts_with("CARGO_TARGET_") && key != "CARGO_TARGET_DIR")
        })
        .collect();
    environment.sort_unstable();
    for (key, value) in environment {
        hash_part(&mut hash, key.as_encoded_bytes());
        hash_part(&mut hash, value.as_encoded_bytes());
    }
    for name in ["Cargo.toml", "Cargo.lock", "crates/tsp-runtime/Cargo.toml"] {
        hash_file(&mut hash, &workspace.join(name), Path::new(name))?;
    }
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".cargo")));
    for directory in workspace
        .ancestors()
        .map(|path| path.join(".cargo"))
        .chain(cargo_home)
    {
        for name in ["config", "config.toml"] {
            let path = directory.join(name);
            if path.is_file() {
                hash_file(&mut hash, &path, Path::new(name))?;
            }
        }
    }
    hash_sources(
        &mut hash,
        workspace,
        &workspace.join("crates/tsp-runtime/src"),
    )?;
    Ok(format!("{hash:016x}"))
}

fn build_runtime_lib(
    workspace: &Path,
    cargo: &OsStr,
    target: Option<&OsStr>,
    target_dir: &Path,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<PathBuf, String> {
    let manifest = workspace.join("Cargo.toml");
    let mut command = Command::new(cargo);
    command
        .current_dir(workspace)
        .arg("build")
        .arg("--profile")
        .arg("runtime-release")
        .arg("-p")
        .arg("tsp-runtime")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(target_dir);
    if let Some(target) = target {
        command.arg("--target").arg(target);
    }
    let output = run_command_interruptible(
        &mut command,
        interrupt,
        &format!(
            "failed to invoke Cargo to build tsp-runtime with manifest {}",
            manifest.display()
        ),
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "Cargo failed to build tsp-runtime with status {}:\n{stderr}{stdout}",
            output.status
        ));
    }
    // Only inspect this invocation's fresh target directory, not an older
    // debug/release archive or an archive built for a different target.
    first_existing_in(&target_dir.join("runtime-release"))
        .or_else(|| {
            fs::read_dir(target_dir)
                .ok()?
                .flatten()
                .find_map(|entry| first_existing_in(&entry.path().join("runtime-release")))
        })
        .ok_or_else(|| {
            format!(
                "Cargo built tsp-runtime but no static library was found under {}",
                target_dir.display()
            )
        })
}

fn cached_runtime_lib(
    cache_dir: &Path,
    key: &str,
    msvc: bool,
    build: impl FnOnce(&Path) -> Result<PathBuf, String>,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<PathBuf, String> {
    let name = if msvc {
        format!("tsp_runtime-{key}.lib")
    } else {
        format!("libtsp_runtime-{key}.a")
    };
    let archive = cache_dir.join(&name);
    if archive.is_file() {
        return Ok(archive);
    }
    fs::create_dir_all(cache_dir)
        .map_err(|error| format!("failed to create {}: {error}", cache_dir.display()))?;
    let lock_path = cache_dir.join(format!(".build-{key}.lock"));
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|error| format!("failed to open {}: {error}", lock_path.display()))?;
    // Keep the lock file in place, so all contenders lock the same inode.
    // The OS releases the lock on close or process exit, with no stale timeout
    // that could displace a live builder on a slow machine.
    lock.lock()
        .map_err(|error| format!("failed to lock {}: {error}", lock_path.display()))?;
    if archive.is_file() {
        return Ok(archive);
    }
    let staging = TempDirGuard::create_in(cache_dir, "rust-runtime-build")?;
    if interrupt.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        return Err(INTERRUPTED_MESSAGE.to_owned());
    }
    let built = build(&staging.path.join("target"))?;
    let staged = staging.path.join(name);
    fs::copy(&built, &staged)
        .map_err(|error| format!("failed to stage {}: {error}", built.display()))?;
    match fs::rename(&staged, &archive) {
        Ok(()) => Ok(archive),
        Err(_) if archive.is_file() => Ok(archive),
        Err(error) => Err(format!("failed to publish {}: {error}", archive.display())),
    }
}

fn resolve_runtime_lib(
    rust_target: Option<&str>,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<PathBuf, String> {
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
            let target = fs::canonicalize(&target).unwrap_or(target);
            let executable =
                fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());
            executable.starts_with(target)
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
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let target = env::var_os("CARGO_BUILD_TARGET")
        .filter(|target| !target.is_empty())
        .or_else(|| rust_target.map(OsString::from));
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
    let version = {
        let mut command = Command::new(rustc);
        command.current_dir(&workspace).arg("-vV");
        run_command_interruptible(
            &mut command,
            interrupt,
            "failed to invoke Rust compiler for version detection",
        )
    };
    // A prebuilt workspace archive is useful if the Rust toolchain is absent.
    // When it is present, don't trust unversioned workspace artifacts: they
    // may expose an older ABI than the CLI.
    if matches!(&version, Err(error)
        if error.contains("os error 2")
            || error.contains("No such file")
            || error.contains("not found"))
        || !workspace.join("crates/tsp-runtime/src").is_dir()
    {
        let root = target_root(&workspace);
        let target_dir = target.as_ref().map(|triple| root.join(triple));
        for root in target_dir.iter().chain(std::iter::once(&root)) {
            for profile in ["runtime-release", "release", "debug"] {
                if let Some(archive) = first_existing_in(&root.join(profile)) {
                    return Ok(archive);
                }
            }
        }
    }
    let version =
        version.map_err(|error| format!("failed to identify the Rust compiler: {error}"))?;
    if !version.status.success() {
        return Err(format!(
            "failed to identify the Rust compiler ({}): {}",
            version.status,
            String::from_utf8_lossy(&version.stderr)
        ));
    }
    let key = runtime_fingerprint(&workspace, &cargo, target.as_deref(), &version.stdout)?;
    let msvc = target.as_ref().map_or(cfg!(target_env = "msvc"), |target| {
        target.to_string_lossy().contains("msvc")
    });
    cached_runtime_lib(
        &env::temp_dir().join("tsp-runtime-cache"),
        &key,
        msvc,
        |target_dir| {
            build_runtime_lib(&workspace, &cargo, target.as_deref(), target_dir, interrupt)
        },
        interrupt,
    )
}

fn workspace_fingerprint() -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    if let Some(workspace) = find_workspace_root() {
        hash_part(&mut hash, workspace.as_os_str().as_encoded_bytes());
        for name in ["Cargo.toml", "Cargo.lock"] {
            let _ = hash_file(&mut hash, &workspace.join(name), Path::new(name));
        }
        let _ = hash_sources(
            &mut hash,
            &workspace,
            &workspace.join("crates/tsp-runtime/src"),
        );
    }
    format!("{hash:016x}")
}

fn cache_key(rust_target: Option<&str>) -> CacheKey {
    let target = env::var_os("CARGO_BUILD_TARGET")
        .filter(|target| !target.is_empty())
        .map(|target| target.to_string_lossy().into_owned())
        .or_else(|| rust_target.map(str::to_owned));
    CacheKey {
        target_triple: target,
        profile: "runtime-release".to_owned(),
        env_override: env_override(),
        workspace_fingerprint: workspace_fingerprint(),
    }
}

/// Returns the cache-aware path to `libtsp_runtime.a` (or Windows equivalent).
///
/// Results are keyed by target/profile/environment/workspace fingerprint. A
/// nested Cargo build always uses an isolated target directory so it cannot
/// deadlock against a parent `cargo test` invocation holding the workspace lock.
pub(crate) fn locate_or_build_runtime_lib(
    rust_target: Option<&str>,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<PathBuf, String> {
    let key = cache_key(rust_target);
    let cache = RUNTIME_LIB.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(path) = cache.lock().expect("runtime cache poisoned").get(&key) {
        return Ok(path.clone());
    }
    let result = resolve_runtime_lib(rust_target, interrupt)?;
    cache
        .lock()
        .expect("runtime cache poisoned")
        .insert(key, result.clone());
    Ok(result)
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
    fn fingerprint_tracks_sources_profile_and_target() {
        let temp = TempDirGuard::create_in(&env::temp_dir(), "fingerprint-test").unwrap();
        let root = &temp.path;
        let src = root.join("crates/tsp-runtime/src");
        fs::create_dir_all(src.join("ffi")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[profile.runtime-release]\nopt-level = 2\n",
        )
        .unwrap();
        fs::write(root.join("Cargo.lock"), "").unwrap();
        fs::write(
            root.join("crates/tsp-runtime/Cargo.toml"),
            "[package]\nname = 'tsp-runtime'",
        )
        .unwrap();
        fs::write(src.join("lib.rs"), "mod ffi;").unwrap();
        let nested = src.join("ffi/mod.rs");
        fs::write(&nested, "pub fn probe() {}").unwrap();

        let key = |target, version| {
            runtime_fingerprint(root, OsStr::new("cargo"), Some(OsStr::new(target)), version)
                .unwrap()
        };
        let original = key("target-one", b"rustc v1");
        assert_eq!(original, key("target-one", b"rustc v1"));
        assert_ne!(original, key("target-two", b"rustc v1"));
        assert_ne!(original, key("target-one", b"rustc v2"));
        fs::write(&nested, "pub fn probe() -> u32 { 1 }").unwrap();
        let edited = key("target-one", b"rustc v1");
        assert_ne!(original, edited);
        fs::write(
            root.join("Cargo.toml"),
            "[profile.runtime-release]\nopt-level = 3\n",
        )
        .unwrap();
        assert_ne!(edited, key("target-one", b"rustc v1"));
    }

    #[cfg(unix)]
    #[test]
    fn hash_sources_terminates_on_symlink_cycle() {
        let temp = TempDirGuard::create_in(&env::temp_dir(), "hash-symlink-cycle").unwrap();
        let source_root = temp.path.join("crates/tsp-runtime/src");
        fs::create_dir_all(&source_root).unwrap();
        fs::write(source_root.join("lib.rs"), "pub fn probe() {}").unwrap();
        std::os::unix::fs::symlink(&source_root, source_root.join("cycle")).unwrap();

        let mut with_cycle = 0xcbf2_9ce4_8422_2325u64;
        hash_sources(&mut with_cycle, &temp.path, &source_root).unwrap();

        let clean = TempDirGuard::create_in(&env::temp_dir(), "hash-symlink-clean").unwrap();
        let clean_root = clean.path.join("crates/tsp-runtime/src");
        fs::create_dir_all(&clean_root).unwrap();
        fs::write(clean_root.join("lib.rs"), "pub fn probe() {}").unwrap();
        let mut without_cycle = 0xcbf2_9ce4_8422_2325u64;
        hash_sources(&mut without_cycle, &clean.path, &clean_root).unwrap();

        assert_eq!(with_cycle, without_cycle);
    }

    #[test]
    fn runtime_cache_map_isolated_by_key() {
        let cache = RUNTIME_LIB.get_or_init(|| Mutex::new(HashMap::new()));
        let first = CacheKey {
            target_triple: Some("test-target-a".to_owned()),
            profile: "runtime-release".to_owned(),
            env_override: None,
            workspace_fingerprint: "fingerprint-a".to_owned(),
        };
        let second = CacheKey {
            target_triple: Some("test-target-b".to_owned()),
            profile: "runtime-release".to_owned(),
            env_override: None,
            workspace_fingerprint: "fingerprint-b".to_owned(),
        };
        let first_path = PathBuf::from("/tmp/tsp-runtime-a.a");
        let second_path = PathBuf::from("/tmp/tsp-runtime-b.a");
        let mut entries = cache.lock().expect("runtime cache poisoned");
        entries.insert(first.clone(), first_path.clone());
        entries.insert(second.clone(), second_path.clone());
        assert_eq!(entries.get(&first), Some(&first_path));
        assert_eq!(entries.get(&second), Some(&second_path));
        assert_ne!(entries.get(&first), entries.get(&second));
        entries.remove(&first);
        entries.remove(&second);
    }

    #[test]
    fn runtime_cache_child() {
        let Some(root) = env::var_os("TSP_TEST_RUNTIME_CACHE_CHILD").map(PathBuf::from) else {
            return;
        };
        let archive = cached_runtime_lib(
            &root,
            "test-key",
            cfg!(windows),
            |target| {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(root.join("only-one-builder"))
                    .expect("another process already ran the build");
                fs::create_dir(target).unwrap();
                let built = target.join("mutable-cargo-output");
                fs::write(&built, "complete archive").unwrap();
                Ok(built)
            },
            None,
        )
        .unwrap();
        assert_eq!(archive.parent(), Some(root.as_path()));
        assert_eq!(fs::read_to_string(archive).unwrap(), "complete archive");
    }

    #[test]
    fn independent_processes_publish_one_archive() {
        let temp = TempDirGuard::create_in(&env::temp_dir(), "runtime-cache-test").unwrap();
        let children: Vec<_> = (0..4)
            .map(|_| {
                Command::new(env::current_exe().unwrap())
                    .args(["--exact", "runtime_lib::tests::runtime_cache_child"])
                    .env("TSP_TEST_RUNTIME_CACHE_CHILD", &temp.path)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for child in children {
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        assert!(temp.path.join("only-one-builder").is_file());
        let lock = fs::OpenOptions::new()
            .write(true)
            .open(temp.path.join(".build-test-key.lock"))
            .unwrap();
        lock.lock().unwrap();
        // A cache hit shouldn't need either the build lock or a Cargo target.
        let archive = cached_runtime_lib(
            &temp.path,
            "test-key",
            cfg!(windows),
            |_| panic!("immutable archive should be used without building"),
            None,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(archive).unwrap(), "complete archive");
    }
}
