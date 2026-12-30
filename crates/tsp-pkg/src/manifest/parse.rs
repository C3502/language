//! JSON parsing and validation for `tsp.json` manifests.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::semver::{Version, VersionReq};

use super::types::{
    BuildConfig, BuildEntry, BuildTarget, DependencySpec, ExportEntry, ManifestError,
    PackageManifest, WorkspaceConfig,
};

impl PackageManifest {
    /// Parses and validates a `tsp.json` document.
    pub fn parse_json(text: &str) -> Result<Self, Vec<ManifestError>> {
        let value: Value = serde_json::from_str(text)
            .map_err(|error| vec![ManifestError::root(format!("invalid JSON: {error}"))])?;
        let Some(object) = value.as_object() else {
            return Err(vec![ManifestError::root("manifest must be a JSON object")]);
        };

        let mut errors = Vec::new();
        let mut manifest = PackageManifest::default();

        if object.contains_key("targets") {
            errors.push(ManifestError::new(
                "targets",
                "`targets` is not supported; use `build` instead (for example `build.target`)",
            ));
        }

        manifest.name = optional_string(object, "name", &mut errors);
        if let Some(name) = &manifest.name {
            if let Err(message) = validate_package_name(name) {
                errors.push(ManifestError::new("name", message));
            }
        }

        manifest.version = optional_string(object, "version", &mut errors);
        if let Some(version) = &manifest.version {
            if let Err(error) = Version::parse(version) {
                errors.push(ManifestError::new(
                    "version",
                    format!("`{version}` is not a valid SemVer version: {error}"),
                ));
            }
        }

        if let Some(value) = object.get("private") {
            match value.as_bool() {
                Some(private) => manifest.private = private,
                None => errors.push(ManifestError::new("private", "expected a boolean")),
            }
        }

        manifest.description = optional_string(object, "description", &mut errors);
        manifest.license = optional_string(object, "license", &mut errors);
        manifest.tsp = optional_string(object, "tsp", &mut errors);
        if let Some(range) = &manifest.tsp {
            if let Err(error) = VersionReq::parse(range) {
                errors.push(ManifestError::new(
                    "tsp",
                    format!("`{range}` is not a valid SemVer range: {error}"),
                ));
            }
        }

        if let Some(value) = object.get("exports") {
            manifest.exports = parse_exports(value, &mut errors);
        }
        if let Some(value) = object.get("imports") {
            manifest.imports = parse_imports(value, &mut errors);
        }
        if let Some(value) = object.get("bin") {
            manifest.bin = parse_bin(value, &mut errors);
        }
        if let Some(value) = object.get("build") {
            manifest.build = parse_build_field(value, &mut errors);
        }
        if let Some(value) = object.get("dependencies") {
            manifest.dependencies = parse_dependencies(value, "dependencies", &mut errors);
        }
        if let Some(value) = object.get("devDependencies") {
            manifest.dev_dependencies = parse_dependencies(value, "devDependencies", &mut errors);
        }
        if let Some(value) = object.get("workspace") {
            manifest.workspace = parse_workspace(value, &mut errors);
        }

        let is_virtual_workspace =
            manifest.workspace.is_some() && manifest.name.is_none() && manifest.version.is_none();
        if !manifest.private && !is_virtual_workspace {
            if manifest.name.is_none() && !errors.iter().any(|error| error.path == "name") {
                errors.push(ManifestError::new(
                    "name",
                    "a non-private package must declare `name`",
                ));
            }
            if manifest.version.is_none() && !errors.iter().any(|error| error.path == "version") {
                errors.push(ManifestError::new(
                    "version",
                    "a non-private package must declare `version`",
                ));
            }
        }

        if errors.is_empty() {
            Ok(manifest)
        } else {
            Err(errors)
        }
    }
}

/// Returns whether `name` is a valid `@scope/name` TSP package name.
pub fn is_valid_package_name(name: &str) -> bool {
    validate_package_name(name).is_ok()
}

/// Validates a `@scope/name` TSP package name.
pub fn validate_package_name(name: &str) -> Result<(), String> {
    let Some(rest) = name.strip_prefix('@') else {
        return Err(format!(
            "package name `{name}` must use the `@scope/name` format"
        ));
    };
    let Some((scope, package)) = rest.split_once('/') else {
        return Err(format!(
            "package name `{name}` must use the `@scope/name` format"
        ));
    };
    if package.contains('/') || !is_valid_name_segment(scope) || !is_valid_name_segment(package) {
        return Err(format!(
            "package name `{name}` must match `@scope/name` using only lowercase letters, digits, `-`, `_`, and `.` (starting with a letter or digit)"
        ));
    }
    if scope == "std" || package == "std" {
        return Err(format!(
            "package name `{name}` may not use the reserved `std` segment"
        ));
    }
    Ok(())
}

fn is_valid_name_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '-' | '_' | '.')
        })
}

fn optional_string(
    object: &Map<String, Value>,
    field: &str,
    errors: &mut Vec<ManifestError>,
) -> Option<String> {
    let value = object.get(field)?;
    match value.as_str() {
        Some(text) => Some(text.to_string()),
        None => {
            errors.push(ManifestError::new(field, "expected a string"));
            None
        }
    }
}

fn parse_exports(value: &Value, errors: &mut Vec<ManifestError>) -> BTreeMap<String, ExportEntry> {
    let mut exports = BTreeMap::new();
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new("exports", "expected an object"));
        return exports;
    };
    for (key, value) in object {
        let path = format!("exports.{key}");
        let key_wildcard = match validate_export_key(key) {
            Ok(wildcard) => wildcard,
            Err(message) => {
                errors.push(ManifestError::new(&path, message));
                continue;
            }
        };
        let entry = if let Some(target) = value.as_str() {
            if let Err(message) = validate_export_target(&path, target, key_wildcard) {
                errors.push(ManifestError::new(&path, message));
                continue;
            }
            ExportEntry::Simple(target.to_string())
        } else if let Some(object) = value.as_object() {
            for unknown in object.keys() {
                if !matches!(unknown.as_str(), "types" | "source") {
                    errors.push(ManifestError::new(
                        format!("{path}.{unknown}"),
                        "unknown layered export field; expected `types` and/or `source`",
                    ));
                }
            }
            let types = parse_optional_export_field(object, "types", &path, errors);
            let source = parse_optional_export_field(object, "source", &path, errors);
            if types.is_none() && source.is_none() {
                errors.push(ManifestError::new(
                    &path,
                    "layered export must declare at least one of `types` or `source`",
                ));
                continue;
            }
            if let Some(types) = &types {
                if let Err(message) = validate_export_target(&path, types, key_wildcard) {
                    errors.push(ManifestError::new(format!("{path}.types"), message));
                    continue;
                }
            }
            if let Some(source) = &source {
                if let Err(message) = validate_export_target(&path, source, key_wildcard) {
                    errors.push(ManifestError::new(format!("{path}.source"), message));
                    continue;
                }
            }
            ExportEntry::Layered { types, source }
        } else {
            errors.push(ManifestError::new(
                &path,
                "expected a string or an object with `types` and/or `source`",
            ));
            continue;
        };
        exports.insert(key.clone(), entry);
    }
    exports
}

fn parse_optional_export_field(
    object: &Map<String, Value>,
    field: &str,
    path: &str,
    errors: &mut Vec<ManifestError>,
) -> Option<String> {
    let value = object.get(field)?;
    if value.is_null() {
        return None;
    }
    match value.as_str() {
        Some(text) => Some(text.to_string()),
        None => {
            errors.push(ManifestError::new(
                format!("{path}.{field}"),
                "expected a string",
            ));
            None
        }
    }
}

fn validate_export_key(key: &str) -> Result<bool, String> {
    if key != "." && !key.starts_with("./") {
        return Err(format!("export key `{key}` must be `.` or start with `./`"));
    }
    if key != "." && key[2..].is_empty() {
        return Err(format!("export key `{key}` has an empty subpath"));
    }
    if key.split('/').any(|segment| segment == "..") {
        return Err(format!("export key `{key}` may not contain `..`"));
    }
    let wildcard_count = key.matches('*').count();
    if wildcard_count > 1 {
        return Err(format!(
            "export key `{key}` may contain at most one `*` wildcard"
        ));
    }
    Ok(wildcard_count == 1)
}

fn validate_export_target(path: &str, target: &str, key_wildcard: bool) -> Result<(), String> {
    validate_relative_manifest_path(target)?;
    let wildcard_count = target.matches('*').count();
    if wildcard_count > 1 {
        return Err(format!(
            "export target `{target}` may contain at most one `*` wildcard"
        ));
    }
    if key_wildcard && wildcard_count != 1 {
        return Err(format!(
            "wildcard export `{path}` requires exactly one `*` in its target"
        ));
    }
    if !key_wildcard && wildcard_count != 0 {
        return Err(format!(
            "export target `{target}` may only use `*` when the export key contains `*`"
        ));
    }
    Ok(())
}

fn parse_imports(value: &Value, errors: &mut Vec<ManifestError>) -> BTreeMap<String, String> {
    let mut imports = BTreeMap::new();
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new("imports", "expected an object"));
        return imports;
    };
    for (key, value) in object {
        let path = format!("imports.{key}");
        if !key.starts_with('#') {
            errors.push(ManifestError::new(
                &path,
                format!("private import key `{key}` must start with `#`"),
            ));
            continue;
        }
        if key == "#" {
            errors.push(ManifestError::new(
                &path,
                "private import key must not be empty after `#`",
            ));
            continue;
        }
        let key_wildcard_count = key.matches('*').count();
        if key_wildcard_count > 1 {
            errors.push(ManifestError::new(
                &path,
                format!("private import key `{key}` may contain at most one `*`"),
            ));
            continue;
        }
        let Some(target) = value.as_str() else {
            errors.push(ManifestError::new(&path, "expected a string path"));
            continue;
        };
        if let Err(message) = validate_relative_manifest_path(target) {
            errors.push(ManifestError::new(&path, message));
            continue;
        }
        let target_wildcard_count = target.matches('*').count();
        if target_wildcard_count > 1 {
            errors.push(ManifestError::new(
                &path,
                format!("private import target `{target}` may contain at most one `*`"),
            ));
            continue;
        }
        if (key_wildcard_count == 1) != (target_wildcard_count == 1) {
            errors.push(ManifestError::new(
                &path,
                "private import key and target must either both contain one `*` or neither",
            ));
            continue;
        }
        imports.insert(key.clone(), target.to_string());
    }
    imports
}

fn parse_bin(value: &Value, errors: &mut Vec<ManifestError>) -> BTreeMap<String, String> {
    let mut bin = BTreeMap::new();
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new("bin", "expected an object"));
        return bin;
    };
    for (command, value) in object {
        let path = format!("bin.{command}");
        if command.is_empty() || command.chars().any(char::is_whitespace) {
            errors.push(ManifestError::new(
                &path,
                "command name must be non-empty and contain no whitespace",
            ));
            continue;
        }
        let Some(target) = value.as_str() else {
            errors.push(ManifestError::new(&path, "expected a string path"));
            continue;
        };
        if let Err(message) = validate_relative_manifest_path(target) {
            errors.push(ManifestError::new(&path, message));
            continue;
        }
        if !target.ends_with(".tsp") || target.ends_with(".d.tsp") {
            errors.push(ManifestError::new(
                &path,
                format!("bin entry `{target}` must point to a `.tsp` implementation file"),
            ));
            continue;
        }
        bin.insert(command.clone(), target.to_string());
    }
    bin
}

fn validate_relative_manifest_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path must not be empty".to_string());
    }
    if path.starts_with('/') || path.starts_with('\\') || path.contains('\\') {
        return Err(format!(
            "path `{path}` must be a relative path using `/` separators"
        ));
    }
    if !path.starts_with("./") && !path.starts_with("../") {
        return Err(format!("path `{path}` must start with `./` or `../`"));
    }
    Ok(())
}

fn parse_build_field(value: &Value, errors: &mut Vec<ManifestError>) -> Option<Vec<BuildConfig>> {
    if let Some(object) = value.as_object() {
        return Some(vec![parse_build_config(object, "build", errors)]);
    }
    if let Some(array) = value.as_array() {
        let mut configs = Vec::new();
        for (index, value) in array.iter().enumerate() {
            let path = format!("build[{index}]");
            let Some(object) = value.as_object() else {
                errors.push(ManifestError::new(&path, "expected a build object"));
                continue;
            };
            configs.push(parse_build_config(object, &path, errors));
        }
        return Some(configs);
    }
    errors.push(ManifestError::new(
        "build",
        "expected a build object or an array of build objects",
    ));
    None
}

fn parse_build_config(
    object: &Map<String, Value>,
    path: &str,
    errors: &mut Vec<ManifestError>,
) -> BuildConfig {
    let entry = match object.get("entry") {
        Some(value) => parse_build_entry(value, &format!("{path}.entry"), errors)
            .unwrap_or(BuildEntry::Single(String::new())),
        None => {
            errors.push(ManifestError::new(
                format!("{path}.entry"),
                "missing required `entry` field",
            ));
            BuildEntry::Single(String::new())
        }
    };

    let dtsp = match object.get("dtsp") {
        Some(value) => match value.as_bool() {
            Some(dtsp) => dtsp,
            None => {
                errors.push(ManifestError::new(
                    format!("{path}.dtsp"),
                    "expected a boolean",
                ));
                false
            }
        },
        None => false,
    };

    let out_dir = match (object.get("outDir"), object.get("out_dir")) {
        (Some(camel), Some(snake)) if camel != snake => {
            errors.push(ManifestError::new(
                format!("{path}.outDir"),
                "conflicting `outDir` and `out_dir` values",
            ));
            "dist".to_string()
        }
        (Some(value), _) | (_, Some(value)) => match value.as_str() {
            Some(text) if !text.is_empty() => text.to_string(),
            Some(_) => {
                errors.push(ManifestError::new(
                    format!("{path}.outDir"),
                    "output directory must not be empty",
                ));
                "dist".to_string()
            }
            None => {
                errors.push(ManifestError::new(
                    format!("{path}.outDir"),
                    "expected a string",
                ));
                "dist".to_string()
            }
        },
        (None, None) => "dist".to_string(),
    };

    let target = match object.get("target") {
        Some(value) => parse_build_targets(value, &format!("{path}.target"), errors),
        None => vec![BuildTarget::Js],
    };

    BuildConfig {
        entry,
        dtsp,
        out_dir,
        target,
    }
}

fn parse_build_entry(
    value: &Value,
    path: &str,
    errors: &mut Vec<ManifestError>,
) -> Option<BuildEntry> {
    if let Some(text) = value.as_str() {
        if text.is_empty() {
            errors.push(ManifestError::new(path, "entry must not be empty"));
            return None;
        }
        return Some(BuildEntry::Single(text.to_string()));
    }
    if let Some(array) = value.as_array() {
        let mut entries = Vec::new();
        for (index, value) in array.iter().enumerate() {
            match value.as_str() {
                Some(text) if !text.is_empty() => entries.push(text.to_string()),
                Some(_) => errors.push(ManifestError::new(
                    format!("{path}[{index}]"),
                    "entry must not be empty",
                )),
                None => errors.push(ManifestError::new(
                    format!("{path}[{index}]"),
                    "expected a string",
                )),
            }
        }
        if entries.is_empty() && array.is_empty() {
            errors.push(ManifestError::new(path, "entry array must not be empty"));
            return None;
        }
        return Some(BuildEntry::Multiple(entries));
    }
    if let Some(object) = value.as_object() {
        let mut entries = BTreeMap::new();
        for (key, value) in object {
            match value.as_str() {
                Some(text) if !text.is_empty() => {
                    entries.insert(key.clone(), text.to_string());
                }
                Some(_) => errors.push(ManifestError::new(
                    format!("{path}.{key}"),
                    "entry must not be empty",
                )),
                None => errors.push(ManifestError::new(
                    format!("{path}.{key}"),
                    "expected a string",
                )),
            }
        }
        return Some(BuildEntry::Named(entries));
    }
    errors.push(ManifestError::new(
        path,
        "expected a string, string array, or object of named entries",
    ));
    None
}

fn parse_build_targets(
    value: &Value,
    path: &str,
    errors: &mut Vec<ManifestError>,
) -> Vec<BuildTarget> {
    let mut parse_one = |value: &Value, item_path: &str| -> Option<BuildTarget> {
        match value.as_str() {
            Some("js") => Some(BuildTarget::Js),
            Some("native") => Some(BuildTarget::Native),
            Some(other) => {
                errors.push(ManifestError::new(
                    item_path,
                    format!("unknown build target `{other}`; expected `js` or `native`"),
                ));
                None
            }
            None => {
                errors.push(ManifestError::new(item_path, "expected a string target"));
                None
            }
        }
    };
    if value.is_string() {
        return parse_one(value, path)
            .map(|target| vec![target])
            .unwrap_or_else(|| vec![BuildTarget::Js]);
    }
    if let Some(array) = value.as_array() {
        if array.is_empty() {
            errors.push(ManifestError::new(path, "target array must not be empty"));
            return vec![BuildTarget::Js];
        }
        let mut targets = Vec::new();
        for (index, value) in array.iter().enumerate() {
            if let Some(target) = parse_one(value, &format!("{path}[{index}]")) {
                targets.push(target);
            }
        }
        if targets.is_empty() {
            targets.push(BuildTarget::Js);
        }
        return targets;
    }
    errors.push(ManifestError::new(
        path,
        "expected `\"js\"`, `\"native\"`, or an array of targets",
    ));
    vec![BuildTarget::Js]
}

fn parse_dependencies(
    value: &Value,
    field: &str,
    errors: &mut Vec<ManifestError>,
) -> BTreeMap<String, DependencySpec> {
    let mut dependencies = BTreeMap::new();
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new(field, "expected an object"));
        return dependencies;
    };
    for (name, value) in object {
        let path = format!("{field}.{name}");
        if let Err(message) = validate_package_name(name) {
            errors.push(ManifestError::new(&path, message));
            continue;
        }
        if let Some(spec) = parse_dependency_spec(value, &path, errors) {
            dependencies.insert(name.clone(), spec);
        }
    }
    dependencies
}

fn parse_dependency_spec(
    value: &Value,
    path: &str,
    errors: &mut Vec<ManifestError>,
) -> Option<DependencySpec> {
    if let Some(range) = value.as_str() {
        if let Err(error) = VersionReq::parse(range) {
            errors.push(ManifestError::new(
                path,
                format!("`{range}` is not a valid SemVer range: {error}"),
            ));
            return None;
        }
        return Some(DependencySpec::Registry(range.to_string()));
    }
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new(
            path,
            "expected a SemVer range string or a dependency source object",
        ));
        return None;
    };

    let has_path = object.contains_key("path");
    let has_workspace = object.contains_key("workspace");
    let has_git = object.contains_key("git");
    let source_count = usize::from(has_path) + usize::from(has_workspace) + usize::from(has_git);
    if source_count != 1 {
        errors.push(ManifestError::new(
            path,
            "dependency object must specify exactly one of `path`, `workspace`, or `git`",
        ));
        return None;
    }

    if has_path {
        let value = object.get("path")?;
        let Some(path_value) = value.as_str() else {
            errors.push(ManifestError::new(
                format!("{path}.path"),
                "expected a string path",
            ));
            return None;
        };
        if path_value.is_empty() {
            errors.push(ManifestError::new(
                format!("{path}.path"),
                "path must not be empty",
            ));
            return None;
        }
        return Some(DependencySpec::Path {
            path: path_value.to_string(),
        });
    }

    if has_workspace {
        let value = object.get("workspace")?;
        match value.as_bool() {
            Some(true) => return Some(DependencySpec::Workspace),
            Some(false) => {
                errors.push(ManifestError::new(
                    format!("{path}.workspace"),
                    "`workspace` dependency must be `true`",
                ));
                return None;
            }
            None => {
                errors.push(ManifestError::new(
                    format!("{path}.workspace"),
                    "expected `true`",
                ));
                return None;
            }
        }
    }

    let Some(git) = object.get("git").and_then(Value::as_str) else {
        errors.push(ManifestError::new(
            format!("{path}.git"),
            "expected a git URL string",
        ));
        return None;
    };
    if git.is_empty() {
        errors.push(ManifestError::new(
            format!("{path}.git"),
            "git URL must not be empty",
        ));
        return None;
    }
    let mut rev = None;
    let mut tag = None;
    let mut branch = None;
    for (field, slot) in [
        ("rev", &mut rev),
        ("tag", &mut tag),
        ("branch", &mut branch),
    ] {
        if let Some(value) = object.get(field) {
            match value.as_str() {
                Some(text) if !text.is_empty() => *slot = Some(text.to_string()),
                Some(_) => errors.push(ManifestError::new(
                    format!("{path}.{field}"),
                    format!("`{field}` must not be empty"),
                )),
                None => errors.push(ManifestError::new(
                    format!("{path}.{field}"),
                    format!("`{field}` must be a string"),
                )),
            }
        }
    }
    Some(DependencySpec::Git {
        git: git.to_string(),
        rev,
        tag,
        branch,
    })
}

fn parse_workspace(value: &Value, errors: &mut Vec<ManifestError>) -> Option<WorkspaceConfig> {
    let Some(object) = value.as_object() else {
        errors.push(ManifestError::new("workspace", "expected an object"));
        return None;
    };
    let Some(members) = object.get("members") else {
        errors.push(ManifestError::new(
            "workspace.members",
            "missing required `members` array",
        ));
        return None;
    };
    let Some(array) = members.as_array() else {
        errors.push(ManifestError::new(
            "workspace.members",
            "expected an array of member globs",
        ));
        return None;
    };
    let mut result = Vec::new();
    for (index, value) in array.iter().enumerate() {
        match value.as_str() {
            Some(member) if !member.is_empty() => result.push(member.to_string()),
            Some(_) => errors.push(ManifestError::new(
                format!("workspace.members[{index}]"),
                "member pattern must not be empty",
            )),
            None => errors.push(ManifestError::new(
                format!("workspace.members[{index}]"),
                "expected a string",
            )),
        }
    }
    Some(WorkspaceConfig { members: result })
}

/// Returns the output name derived from an entry path (without `.tsp` or `.d.tsp`).
pub fn entry_stem(path: &str) -> Option<String> {
    let file_name = std::path::Path::new(path).file_name()?.to_str()?;
    let stem = file_name.strip_suffix(".tsp").unwrap_or(file_name);
    let stem = stem.strip_suffix(".d").unwrap_or(stem);
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

/// Expands a [`BuildEntry`] into `(output_name, entry_path)` pairs.
pub fn build_entry_list(entry: &BuildEntry) -> Result<Vec<(String, String)>, String> {
    let mut list = Vec::new();
    match entry {
        BuildEntry::Single(path) => {
            let name = entry_stem(path)
                .ok_or_else(|| format!("cannot determine an output name from entry `{path}`"))?;
            list.push((name, path.clone()));
        }
        BuildEntry::Multiple(paths) => {
            for path in paths {
                let name = entry_stem(path).ok_or_else(|| {
                    format!("cannot determine an output name from entry `{path}`")
                })?;
                list.push((name, path.clone()));
            }
        }
        BuildEntry::Named(entries) => {
            for (name, path) in entries {
                list.push((name.clone(), path.clone()));
            }
        }
    }
    if list.is_empty() {
        return Err("build configuration has no entries".to_string());
    }
    let mut seen = std::collections::BTreeSet::new();
    for (name, _) in &list {
        if !seen.insert(name.clone()) {
            return Err(format!(
                "build configuration declares duplicate output name `{name}`"
            ));
        }
    }
    Ok(list)
}

fn collect_entry_paths(
    root: &std::path::Path,
    target: &str,
    out: &mut std::collections::BTreeSet<std::path::PathBuf>,
) {
    if target.contains('*') {
        for path in crate::resolver::expand_file_pattern(root, target) {
            if path.to_string_lossy().ends_with(".tsp") {
                out.insert(path);
            }
        }
    } else {
        out.insert(crate::fs::normalize_lexical_path(&root.join(target)));
    }
}

/// Collects every entry declared by `exports`, `bin`, `build.entry`, falling
/// back to `src/index.tsp` when none are declared.
pub fn collect_manifest_entries(
    root: &std::path::Path,
    manifest: &PackageManifest,
) -> Vec<std::path::PathBuf> {
    let mut entries = std::collections::BTreeSet::new();
    for export in manifest.exports.values() {
        let target = match export {
            ExportEntry::Simple(target) => Some(target.as_str()),
            ExportEntry::Layered { types, source } => source.as_deref().or(types.as_deref()),
        };
        if let Some(target) = target {
            collect_entry_paths(root, target, &mut entries);
        }
    }
    for target in manifest.bin.values() {
        collect_entry_paths(root, target, &mut entries);
    }
    if let Some(configs) = &manifest.build {
        for config in configs {
            let targets: Vec<&str> = match &config.entry {
                BuildEntry::Single(path) => vec![path.as_str()],
                BuildEntry::Multiple(paths) => paths.iter().map(String::as_str).collect(),
                BuildEntry::Named(entries) => entries.values().map(String::as_str).collect(),
            };
            for target in targets {
                collect_entry_paths(root, target, &mut entries);
            }
        }
    }
    if entries.is_empty() {
        let fallback = root.join("src/index.tsp");
        if fallback.is_file() {
            entries.insert(crate::fs::normalize_lexical_path(&fallback));
        }
    }
    entries.into_iter().collect()
}

/// Reads and validates a `tsp.json` manifest from disk.
pub fn read_manifest(path: &Path) -> Result<PackageManifest, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    PackageManifest::parse_json(&text).map_err(|errors| {
        let details = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        format!("invalid manifest {}: {details}", path.display())
    })
}

/// Resolves build targets from a configuration and optional CLI override.
pub fn resolve_build_targets(
    config: &BuildConfig,
    target_override: Option<&str>,
) -> Result<Vec<BuildTarget>, String> {
    if let Some(target) = target_override {
        let parsed = match target {
            "js" => BuildTarget::Js,
            "native" => BuildTarget::Native,
            other => {
                return Err(format!(
                    "unsupported build target \"{other}\" (supported: js, native)"
                ));
            }
        };
        return Ok(vec![parsed]);
    }
    if config.target.is_empty() {
        Ok(vec![BuildTarget::Js])
    } else {
        Ok(config.target.clone())
    }
}

/// Derives a valid unscoped package segment from a project directory name.
pub fn default_package_segment(directory: &Path) -> String {
    let raw = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("package");
    let mut segment = String::new();
    for character in raw.chars() {
        let lower = character.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() || matches!(lower, '-' | '_' | '.')
        {
            segment.push(lower);
        } else {
            segment.push('-');
        }
    }
    if !segment
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
    {
        segment.insert_str(0, "pkg");
    }
    if validate_package_name(&format!("@local/{segment}")).is_ok() {
        segment
    } else {
        "package".to_string()
    }
}
