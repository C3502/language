//! Bounded filesystem discovery for workspace and module completion.

use std::path::{Path, PathBuf};

/// Directory names skipped by the bounded workspace walk.
const SCAN_SKIPPED_DIRS: &[&str] = &[".git", "node_modules", "target", "dist"];
/// Maximum directory nesting explored by the bounded workspace walk.
const SCAN_MAX_DEPTH: usize = 10;
/// Maximum number of files inspected before the walk stops.
const SCAN_MAX_FILES: usize = 2000;

/// Walks `roots` for `.tsp` files with depth and count bounds.
///
/// `excluded` holds canonical file paths to skip (open documents or the
/// standard-library tree); `current_path` is also skipped. Directory symlinks
/// are never followed, and common dependency/build directories are ignored.
pub(crate) struct DiscoveryResult {
    pub files: Vec<String>,
    pub truncated: bool,
    pub cancelled: bool,
}

pub(crate) fn discover_tsp_files(
    roots: &[PathBuf],
    excluded: &[PathBuf],
    current_path: &str,
    cancelled: impl Fn() -> bool,
) -> Vec<String> {
    discover_tsp_files_with_info(roots, excluded, current_path, cancelled).files
}

pub(crate) fn discover_tsp_files_with_info(
    roots: &[PathBuf],
    excluded: &[PathBuf],
    current_path: &str,
    cancelled: impl Fn() -> bool,
) -> DiscoveryResult {
    let mut files = Vec::new();
    let mut inspected = 0usize;
    let mut truncated = false;
    let mut was_cancelled = false;
    for root in roots {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !root.is_dir() {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if inspected >= SCAN_MAX_FILES {
                truncated |= inspected >= SCAN_MAX_FILES;
                break;
            }
            if cancelled() {
                was_cancelled = true;
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if inspected >= SCAN_MAX_FILES {
                    truncated |= inspected >= SCAN_MAX_FILES;
                    break;
                }
                if cancelled() {
                    was_cancelled = true;
                    break;
                }
                let file_type = match entry.file_type() {
                    Ok(file_type) => file_type,
                    Err(_) => continue,
                };
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    if depth >= SCAN_MAX_DEPTH
                        && !SCAN_SKIPPED_DIRS.contains(&name.as_ref())
                        && !excluded.iter().any(|skip| path.starts_with(skip))
                    {
                        truncated = true;
                    }
                    if depth < SCAN_MAX_DEPTH
                        && !SCAN_SKIPPED_DIRS.contains(&name.as_ref())
                        && !excluded.iter().any(|skip| path.starts_with(skip))
                    {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                inspected += 1;
                if !file_type.is_file() || !is_tsp_path(&path) {
                    continue;
                }
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                let text = canonical.to_string_lossy().into_owned();
                if text == current_path || excluded.iter().any(|skip| skip == &canonical) {
                    continue;
                }
                files.push(text);
            }
            if was_cancelled || inspected >= SCAN_MAX_FILES {
                break;
            }
        }
        if was_cancelled {
            break;
        }
    }
    files.sort();
    files.dedup();
    let _ = truncated;
    DiscoveryResult {
        files,
        truncated,
        cancelled: was_cancelled,
    }
}

fn is_tsp_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".tsp"))
}

pub(super) fn relative_module_path(base_dir: &Path, target: &str) -> Option<String> {
    let target = Path::new(target);
    let stripped = target.to_str().and_then(|path| {
        path.strip_suffix(".d.tsp")
            .or_else(|| path.strip_suffix(".tsp"))
    })?;
    let target = Path::new(stripped);
    let base_parts: Vec<_> = base_dir.components().collect();
    let target_parts: Vec<_> = target.components().collect();
    if target_parts.is_empty() {
        return None;
    }
    let mut common = 0;
    while common < base_parts.len()
        && common + 1 < target_parts.len()
        && base_parts[common] == target_parts[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..base_parts.len() {
        parts.push("..".to_string());
    }
    for part in &target_parts[common..] {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    let joined = parts.join("/");
    if joined.starts_with('.') {
        Some(joined)
    } else {
        Some(format!("./{joined}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cancelled_discovery_is_distinct_from_empty_workspace() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tsp-lsp-discovery-cancel-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("directory");
        std::fs::write(
            dir.join("one.tsp"),
            "export function one(): Int { return 1 }\n",
        )
        .expect("source");
        let cancelled = discover_tsp_files_with_info(std::slice::from_ref(&dir), &[], "", || true);
        assert!(cancelled.cancelled);
        assert!(cancelled.files.is_empty());
        let uncancelled =
            discover_tsp_files_with_info(std::slice::from_ref(&dir), &[], "", || false);
        assert!(!uncancelled.cancelled);
        assert_eq!(uncancelled.files.len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }
}
