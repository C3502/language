//! Standard-library directory discovery and command-line parsing.
//!
//! The language server can expose real `stdlib/std/*.d.tsp` files to the
//! editor instead of virtual `tsp://stdlib/...` URIs when a local standard
//! library checkout is available. This module resolves that directory from
//! explicit arguments, the `TSP_STDLIB_DIR` environment variable, common
//! executable-relative locations, and client workspace roots.

use std::path::{Path, PathBuf};

/// Relative location of the standard-library index inside a stdlib directory.
const STDLIB_INDEX: &str = "std/index.d.tsp";

/// Returns whether `dir` looks like a TSP standard-library directory.
pub fn is_valid_stdlib_dir(dir: &Path) -> bool {
    dir.join(STDLIB_INDEX).is_file()
}

/// Returns a canonicalized path when possible, otherwise the original path.
pub fn normalize_dir(dir: PathBuf) -> PathBuf {
    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// Returns whether `file_path` belongs to the local standard library.
///
/// Disk paths are compared after canonicalization so symlinked checkouts such
/// as `packages/stdlib/std/index.d.tsp` are recognized. Virtual module paths
/// (`std/<name>.d.tsp`) are accepted directly.
pub fn is_stdlib_file(stdlib_dir: Option<&Path>, file_path: &str) -> bool {
    if !file_path.ends_with(".d.tsp") {
        return false;
    }
    let path = Path::new(file_path);
    if !path.is_absolute() {
        return path.starts_with("std");
    }
    let Some(dir) = stdlib_dir else {
        return false;
    };
    let canon_dir = normalize_dir(dir.to_path_buf());
    let canon_std_dir = normalize_dir(dir.join("std"));
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.starts_with(&canon_dir) || path.starts_with(&canon_std_dir)
}

/// Parses `--stdlib-dir <path>` and `--stdlib-dir=<path>` from CLI arguments.
pub fn parse_stdlib_dir_args<I>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        if let Some(value) = argument.strip_prefix("--stdlib-dir=") {
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
            continue;
        }
        if argument == "--stdlib-dir" {
            if let Some(value) = args.next() {
                if !value.is_empty() {
                    return Some(PathBuf::from(value));
                }
            }
        }
    }
    None
}

/// Reads the `TSP_STDLIB_DIR` environment variable when it is non-empty.
pub fn env_stdlib_dir() -> Option<PathBuf> {
    std::env::var_os("TSP_STDLIB_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Probes well-known locations relative to the current executable and cwd.
///
/// The order is `<exe dir>/stdlib`, `<exe dir>/../../stdlib`, then
/// `<cwd>/stdlib`; the first directory containing `std/index.d.tsp` wins.
pub fn detect_stdlib_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(dir) = executable.parent() {
            candidates.push(dir.join("stdlib"));
            candidates.push(dir.join("..").join("..").join("stdlib"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("stdlib"));
    }
    candidates
        .into_iter()
        .find(|candidate| is_valid_stdlib_dir(candidate))
        .map(normalize_dir)
}

/// Probes `<root>/stdlib` and `<root>/../stdlib` for a client workspace root.
pub fn probe_root_dir(root: &Path) -> Option<PathBuf> {
    let candidates = [root.join("stdlib"), root.join("..").join("stdlib")];
    candidates
        .into_iter()
        .find(|candidate| is_valid_stdlib_dir(candidate))
        .map(normalize_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_separate_and_equals_forms() {
        let args = vec![
            "--stdio".to_string(),
            "--stdlib-dir".to_string(),
            "/a/b".to_string(),
        ];
        assert_eq!(parse_stdlib_dir_args(args), Some(PathBuf::from("/a/b")));

        let args = vec!["--stdlib-dir=/c/d".to_string()];
        assert_eq!(parse_stdlib_dir_args(args), Some(PathBuf::from("/c/d")));

        let args = vec!["--stdio".to_string()];
        assert_eq!(parse_stdlib_dir_args(args), None);
    }

    #[test]
    fn validates_and_probes_workspace_roots() {
        let root = std::env::temp_dir().join(format!("tsp-lsp-stdlib-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let stdlib = root.join("stdlib");
        fs::create_dir_all(stdlib.join("std")).expect("create workspace stdlib");
        fs::write(stdlib.join(STDLIB_INDEX), "// index\n").expect("write index");

        assert!(is_valid_stdlib_dir(&stdlib));
        assert_eq!(probe_root_dir(&root), Some(normalize_dir(stdlib.clone())));

        let nested = root.join("nested");
        fs::create_dir_all(&nested).expect("create nested");
        assert_eq!(probe_root_dir(&nested), Some(normalize_dir(stdlib.clone())));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_stdlib_files_through_normal_and_symlink_paths() {
        let root = std::env::temp_dir().join(format!("tsp-lsp-stdlib-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let stdlib = root.join("stdlib");
        let index = stdlib.join("std/index.d.tsp");
        fs::create_dir_all(index.parent().expect("index parent")).expect("create stdlib/std");
        fs::write(&index, "// index\n").expect("write index");
        let normalized = normalize_dir(stdlib.clone());

        assert!(is_stdlib_file(
            Some(&normalized),
            index.to_string_lossy().as_ref()
        ));
        assert!(is_stdlib_file(Some(&normalized), "std/index.d.tsp"));
        assert!(is_stdlib_file(None, "std/index.d.tsp"));
        assert!(!is_stdlib_file(
            Some(&normalized),
            root.join("src/main.tsp").to_string_lossy().as_ref()
        ));
        assert!(!is_stdlib_file(None, index.to_string_lossy().as_ref()));

        #[cfg(unix)]
        {
            let link = root.join("linked-stdlib");
            std::os::unix::fs::symlink(&stdlib, &link).expect("symlink stdlib");
            let linked_index = link.join("std/index.d.tsp");
            assert!(is_stdlib_file(
                Some(&normalized),
                linked_index.to_string_lossy().as_ref()
            ));
            assert!(is_stdlib_file(
                Some(&link),
                index.to_string_lossy().as_ref()
            ));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_stdlib_files_when_std_subdir_is_symlink() {
        #[cfg(unix)]
        {
            let root = std::env::temp_dir()
                .join(format!("tsp-lsp-stdlib-symlink-std-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let real_root = root.join("real_root");
            let real_stdlib = real_root.join("stdlib");
            let real_index = real_stdlib.join(STDLIB_INDEX);
            fs::create_dir_all(real_index.parent().expect("index parent"))
                .expect("create real std");
            fs::write(&real_index, "// index\n").expect("write index");

            let bundled_stdlib = root.join("bundled/stdlib");
            fs::create_dir_all(&bundled_stdlib).expect("create bundled stdlib");

            std::os::unix::fs::symlink(real_stdlib.join("std"), bundled_stdlib.join("std"))
                .expect("symlink std");

            assert!(is_stdlib_file(
                Some(&bundled_stdlib),
                real_index.to_string_lossy().as_ref()
            ));

            let _ = fs::remove_dir_all(&root);
        }
    }
}
