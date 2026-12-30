//! POSIX path helpers and declaration mirror-output mapping.

use std::path::{Path, PathBuf};

pub(crate) fn path_to_posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn join_posix(base: &str, relative: &str) -> String {
    if base.is_empty() || base == "." {
        relative.to_owned()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), relative)
    }
}

/// Computes a lexical POSIX relative path from `from_dir` to `to`.
///
/// The result always starts with `./` or `../` as required by TSP
/// `@Implementation` paths.
pub(crate) fn relative_posix_path(from_dir: &str, to: &str) -> Result<String, String> {
    let (from_absolute, from_parts) = normalize_posix(from_dir);
    let (to_absolute, to_parts) = normalize_posix(to);
    if from_absolute != to_absolute {
        return Err(format!(
            "cannot compute a relative path between `{from_dir}` and `{to}`"
        ));
    }
    let common = from_parts
        .iter()
        .zip(&to_parts)
        .take_while(|(left, right)| left == right)
        .count();
    let mut result = Vec::new();
    result.extend(std::iter::repeat_n("..", from_parts.len() - common));
    result.extend(to_parts[common..].iter().map(String::as_str));
    let mut path = result.join("/");
    if path.is_empty() {
        path.push('.');
    } else if path != ".." && !path.starts_with("../") {
        path.insert_str(0, "./");
    }
    Ok(path)
}

fn normalize_posix(path: &str) -> (bool, Vec<String>) {
    let path = path.replace('\\', "/");
    let absolute = path.starts_with('/');
    let mut parts: Vec<String> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..".to_owned());
                }
            }
            other => parts.push(other.to_owned()),
        }
    }
    (absolute, parts)
}

/// Maps a package-internal source module to its mirrored declaration path.
///
/// Paths at or below the entry source directory keep their relative layout.
/// References that escape upward are contained under `_shared/` so generation
/// can never write outside the entry declaration directory.
pub(crate) fn mirror_module_output_path(
    entry_output_dtsp_path: &Path,
    entry_source_dir: &str,
    module_path: &str,
) -> Result<PathBuf, String> {
    let relative = relative_posix_path(entry_source_dir, module_path)?;
    let relative = relative.strip_prefix("./").unwrap_or(&relative);
    let mut up_count = 0usize;
    let mut parts = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => up_count += 1,
            other => parts.push(other.to_owned()),
        }
    }
    if parts.is_empty() {
        return Err(format!(
            "cannot map declaration mirror path for `{module_path}`"
        ));
    }

    let last = parts.last_mut().expect("non-empty module path");
    if let Some(stem) = last.strip_suffix(".tsp") {
        *last = format!("{stem}.d.tsp");
    }

    let entry_output_dir = entry_output_dtsp_path
        .parent()
        .unwrap_or_else(|| Path::new(""));
    let mut mirror = String::new();
    if up_count > 0 {
        mirror.push_str("_shared/");
        if up_count > 1 {
            mirror.push_str(&format!("_up{up_count}/"));
        }
    }
    mirror.push_str(&parts.join("/"));
    Ok(entry_output_dir.join(mirror))
}
