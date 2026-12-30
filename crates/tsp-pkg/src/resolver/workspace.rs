//! Manifest lookup, workspace discovery, and wildcard expansion on disk.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::fs::{absolute_path, normalize_lexical_path, path_to_string, DiskPackageFs, PackageFs};
use crate::manifest::PackageManifest;

use super::graph::join_path;

pub(super) fn expand_member_pattern(base: &str, pattern: &str, fs: &dyn PackageFs) -> Vec<String> {
    let mut current = vec![base.to_string()];
    for segment in pattern.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        let mut next = Vec::new();
        for directory in &current {
            if segment.contains('*') {
                let Some(children) = fs.list_dir(directory) else {
                    continue;
                };
                let mut matched: Vec<String> = children
                    .into_iter()
                    .filter(|child| segment_wildcard_match(segment, child))
                    .collect();
                matched.sort();
                for child in matched {
                    next.push(join_path(directory, &child));
                }
            } else {
                next.push(join_path(directory, segment));
            }
        }
        current = next;
    }
    current
}

fn segment_wildcard_match(pattern: &str, text: &str) -> bool {
    let Some((prefix, suffix)) = pattern.split_once('*') else {
        return pattern == text;
    };
    text.len() >= prefix.len() + suffix.len() && text.starts_with(prefix) && text.ends_with(suffix)
}

/// Walks up from `start` and returns the nearest `tsp.json` path.
pub fn find_nearest_manifest(start: &Path) -> Option<PathBuf> {
    let mut dir = absolute_path(start);
    loop {
        let candidate = dir.join("tsp.json");
        if candidate.is_file() {
            return Some(candidate);
        }
        match dir.parent() {
            Some(parent) if parent != dir => dir = parent.to_path_buf(),
            _ => return None,
        }
    }
}

/// Expands `workspace.members` patterns into package roots containing `tsp.json`.
pub fn expand_workspace_members(root: &Path, patterns: &[String]) -> Vec<PathBuf> {
    let fs = DiskPackageFs::new();
    let base = path_to_string(&absolute_path(root));
    let mut members = BTreeSet::new();
    for pattern in patterns {
        for directory in expand_member_pattern(&base, pattern, &fs) {
            let path = PathBuf::from(directory);
            if path.join("tsp.json").is_file() {
                members.insert(absolute_path(&path));
            }
        }
    }
    members.into_iter().collect()
}

/// Expands a manifest-relative path that may contain a single `*` wildcard per segment.
pub fn expand_file_pattern(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut current = vec![base.to_path_buf()];
    for segment in pattern.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        let mut next = Vec::new();
        for directory in &current {
            if segment.contains('*') {
                let Ok(entries) = std::fs::read_dir(directory) else {
                    continue;
                };
                let mut names: Vec<String> = entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                for name in names {
                    if segment_wildcard_match(segment, &name) {
                        next.push(directory.join(name));
                    }
                }
            } else {
                next.push(directory.join(segment));
            }
        }
        current = next;
    }
    current
        .into_iter()
        .map(|path| normalize_lexical_path(&path))
        .filter(|path| path.is_file())
        .collect()
}

/// Returns the workspace root enclosing `package_root`, when it belongs to one.
pub fn find_workspace_root(package_root: &Path) -> Option<(PathBuf, PackageManifest)> {
    let package_root = absolute_path(package_root);
    let mut dir = Some(package_root.as_path());
    while let Some(current) = dir {
        let manifest_path = current.join("tsp.json");
        if let Ok(text) = std::fs::read_to_string(&manifest_path) {
            if let Ok(manifest) = PackageManifest::parse_json(&text) {
                if let Some(workspace) = &manifest.workspace {
                    let current = absolute_path(current);
                    if current == package_root
                        || expand_workspace_members(&current, &workspace.members)
                            .iter()
                            .any(|member| member == &package_root)
                    {
                        return Some((current, manifest));
                    }
                }
            }
        }
        dir = current.parent();
    }
    None
}
