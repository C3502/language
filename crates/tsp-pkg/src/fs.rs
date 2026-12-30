//! Filesystem abstraction for package resolution and path normalization.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

/// Filesystem operations required by package discovery and lockfile solving.
pub trait PackageFs {
    /// Reads arbitrary text (such as `tsp.json` or `tsp.lock`) by path.
    fn read_text(&self, path: &str) -> Option<String>;

    /// Lists the direct child names of `dir`, when directory listing is available.
    fn list_dir(&self, dir: &str) -> Option<Vec<String>>;
}

/// Filesystem-backed package source.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiskPackageFs;

impl DiskPackageFs {
    pub fn new() -> Self {
        Self
    }
}

impl PackageFs for DiskPackageFs {
    fn read_text(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        let entries = std::fs::read_dir(dir).ok()?;
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        Some(names)
    }
}

/// In-memory package source used by tests and virtual workspaces.
#[derive(Clone, Debug, Default)]
pub struct MemoryPackageFs {
    files: HashMap<String, String>,
}

impl MemoryPackageFs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, path: impl Into<String>, text: impl Into<String>) {
        let path = path.into();
        self.files.insert(canonicalize_path(&path), text.into());
    }

    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.add(path, text);
        self
    }
}

impl PackageFs for MemoryPackageFs {
    fn read_text(&self, path: &str) -> Option<String> {
        self.files.get(&canonicalize_path(path)).cloned()
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        let dir = canonicalize_path(dir);
        let prefix = if dir.is_empty() || dir.ends_with('/') {
            dir.clone()
        } else {
            format!("{dir}/")
        };
        let mut children = BTreeSet::new();
        for path in self.files.keys() {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let child = rest.split('/').next().unwrap_or_default();
            if !child.is_empty() {
                children.insert(child.to_string());
            }
        }
        if children.is_empty() {
            None
        } else {
            Some(children.into_iter().collect())
        }
    }
}

/// Lexically normalizes `.` and `..` components without touching the disk.
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Returns `path` as a lexically normalized absolute path.
pub fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_lexical_path(path)
    } else {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        normalize_lexical_path(&base.join(path))
    }
}

/// Computes a `/`-separated relative path from `from` to `to`.
pub fn relative_posix_path(from: &Path, to: &Path) -> String {
    let from = absolute_path(from);
    let to = absolute_path(to);
    let from_parts: Vec<_> = from.components().collect();
    let to_parts: Vec<_> = to.components().collect();
    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from_parts.len() {
        parts.push("..".to_string());
    }
    for component in &to_parts[common..] {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

pub fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./")
        || specifier.starts_with("../")
        || specifier.starts_with(".\\")
        || specifier.starts_with("..\\")
}

fn normalize_separators(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

fn split_root(path: &str) -> (String, &str) {
    if let Some(rest) = path.strip_prefix("//") {
        if rest.is_empty() || rest.starts_with('/') {
            return ("/".to_string(), path.trim_start_matches('/'));
        }
        let mut components = rest.splitn(3, '/');
        let server = components.next().unwrap_or_default();
        let share = components.next().unwrap_or_default();
        let remainder = components.next().unwrap_or_default();
        if share.is_empty() {
            return (format!("//{server}/"), "");
        }
        return (format!("//{server}/{share}/"), remainder);
    }
    if let Some(rest) = path.strip_prefix('/') {
        return ("/".to_string(), rest);
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.get(2) == Some(&b'/') {
            return (path[..3].to_string(), &path[3..]);
        }
        return (path[..2].to_string(), &path[2..]);
    }
    (String::new(), path)
}

fn apply_segments(segments: &mut Vec<String>, root: &str, path: &str) {
    let rooted = root.ends_with('/');
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if matches!(segments.last(), Some(last) if last.as_str() != "..") {
                    segments.pop();
                } else if !rooted {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_string()),
        }
    }
}

fn render_path(root: &str, segments: &[String]) -> String {
    let mut path = String::from(root);
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            path.push('/');
        }
        path.push_str(segment);
    }
    path
}

/// Normalizes separators and `.`/`..` segments while preserving the root.
pub fn canonicalize_path(path: &str) -> String {
    let normalized = normalize_separators(path);
    let (root, remainder) = split_root(&normalized);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);
    render_path(&root, &segments)
}

pub fn directory_of(path: &str) -> String {
    let normalized = normalize_separators(path);
    let (root, remainder) = split_root(&normalized);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);
    segments.pop();
    render_path(&root, &segments)
}

pub fn normalize_path(base_dir: &str, specifier: &str) -> String {
    let normalized_base = normalize_separators(base_dir);
    let (root, remainder) = split_root(&normalized_base);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);

    let normalized_specifier = normalize_separators(specifier);
    let (specifier_root, specifier_remainder) = split_root(&normalized_specifier);
    if specifier_root.is_empty() {
        apply_segments(&mut segments, &root, specifier_remainder);
        render_path(&root, &segments)
    } else {
        let mut specifier_segments = Vec::new();
        apply_segments(
            &mut specifier_segments,
            &specifier_root,
            specifier_remainder,
        );
        render_path(&specifier_root, &specifier_segments)
    }
}

pub fn path_to_string(path: &Path) -> String {
    canonicalize_path(&path.to_string_lossy().replace('\\', "/"))
}

/// Normalizes a CLI dependency path (relative or absolute, with native or `/`
/// separators) to a `/`-separated relative path for `tsp.json`.
pub fn normalize_dependency_path(root: &Path, path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("dependency path must not be empty".to_string());
    }
    let candidate = Path::new(path);
    let (base, target) = if candidate.is_absolute() {
        let base = std::fs::canonicalize(root).unwrap_or_else(|_| absolute_path(root));
        let target = std::fs::canonicalize(candidate).unwrap_or_else(|_| absolute_path(candidate));
        (base, target)
    } else {
        let normalized_rel = path.replace('\\', "/");
        let base = absolute_path(root);
        let target = normalize_lexical_path(&base.join(&normalized_rel));
        (base, target)
    };
    let relative = relative_posix_path(&base, &target);
    if relative == "." {
        Ok("./".to_string())
    } else if relative.starts_with("../") {
        Ok(relative)
    } else {
        Ok(format!("./{relative}"))
    }
}
