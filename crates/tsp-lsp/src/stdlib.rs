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
}
