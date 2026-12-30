//! Deterministic JSON serialization for `tsp.json` manifests.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use super::types::{
    BuildConfig, BuildEntry, BuildTarget, DependencySpec, ExportEntry, PackageManifest,
};

impl PackageManifest {
    /// Serializes the manifest as deterministic pretty-printed JSON.
    pub fn to_json_pretty(&self) -> String {
        let mut object = Map::new();
        if let Some(name) = &self.name {
            object.insert("name".to_string(), Value::String(name.clone()));
        }
        if let Some(version) = &self.version {
            object.insert("version".to_string(), Value::String(version.clone()));
        }
        if self.private {
            object.insert("private".to_string(), Value::Bool(true));
        }
        if let Some(description) = &self.description {
            object.insert(
                "description".to_string(),
                Value::String(description.clone()),
            );
        }
        if let Some(license) = &self.license {
            object.insert("license".to_string(), Value::String(license.clone()));
        }
        if let Some(tsp) = &self.tsp {
            object.insert("tsp".to_string(), Value::String(tsp.clone()));
        }
        if !self.exports.is_empty() {
            let mut exports = Map::new();
            for (key, entry) in &self.exports {
                let value = match entry {
                    ExportEntry::Simple(target) => Value::String(target.clone()),
                    ExportEntry::Layered { types, source } => {
                        let mut layered = Map::new();
                        if let Some(types) = types {
                            layered.insert("types".to_string(), Value::String(types.clone()));
                        }
                        if let Some(source) = source {
                            layered.insert("source".to_string(), Value::String(source.clone()));
                        }
                        Value::Object(layered)
                    }
                };
                exports.insert(key.clone(), value);
            }
            object.insert("exports".to_string(), Value::Object(exports));
        }
        if !self.imports.is_empty() {
            object.insert(
                "imports".to_string(),
                Value::Object(
                    self.imports
                        .iter()
                        .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                        .collect(),
                ),
            );
        }
        if !self.bin.is_empty() {
            object.insert(
                "bin".to_string(),
                Value::Object(
                    self.bin
                        .iter()
                        .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                        .collect(),
                ),
            );
        }
        if let Some(build) = &self.build {
            let values: Vec<Value> = build.iter().map(build_config_to_value).collect();
            let value = if values.len() == 1 {
                values.into_iter().next().unwrap_or(Value::Null)
            } else {
                Value::Array(values)
            };
            object.insert("build".to_string(), value);
        }
        if !self.dependencies.is_empty() {
            object.insert(
                "dependencies".to_string(),
                dependencies_to_value(&self.dependencies),
            );
        }
        if !self.dev_dependencies.is_empty() {
            object.insert(
                "devDependencies".to_string(),
                dependencies_to_value(&self.dev_dependencies),
            );
        }
        if let Some(workspace) = &self.workspace {
            let mut config = Map::new();
            config.insert(
                "members".to_string(),
                Value::Array(
                    workspace
                        .members
                        .iter()
                        .map(|member| Value::String(member.clone()))
                        .collect(),
                ),
            );
            object.insert("workspace".to_string(), Value::Object(config));
        }
        serde_json::to_string_pretty(&Value::Object(object))
            .expect("serializing a manifest object cannot fail")
    }
}

fn build_config_to_value(config: &BuildConfig) -> Value {
    let mut object = Map::new();
    let entry = match &config.entry {
        BuildEntry::Single(text) => Value::String(text.clone()),
        BuildEntry::Multiple(entries) => Value::Array(
            entries
                .iter()
                .map(|entry| Value::String(entry.clone()))
                .collect(),
        ),
        BuildEntry::Named(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                .collect(),
        ),
    };
    object.insert("entry".to_string(), entry);
    object.insert("dtsp".to_string(), Value::Bool(config.dtsp));
    object.insert("outDir".to_string(), Value::String(config.out_dir.clone()));
    let target = if config.target.len() == 1 {
        Value::String(build_target_name(config.target[0]).to_string())
    } else {
        Value::Array(
            config
                .target
                .iter()
                .map(|target| Value::String(build_target_name(*target).to_string()))
                .collect(),
        )
    };
    object.insert("target".to_string(), target);
    Value::Object(object)
}

fn build_target_name(target: BuildTarget) -> &'static str {
    match target {
        BuildTarget::Js => "js",
        BuildTarget::Native => "native",
    }
}

fn dependencies_to_value(dependencies: &BTreeMap<String, DependencySpec>) -> Value {
    Value::Object(
        dependencies
            .iter()
            .map(|(name, spec)| {
                let value = match spec {
                    DependencySpec::Registry(range) => Value::String(range.clone()),
                    DependencySpec::Path { path } => {
                        let mut object = Map::new();
                        object.insert("path".to_string(), Value::String(path.clone()));
                        Value::Object(object)
                    }
                    DependencySpec::Workspace => {
                        let mut object = Map::new();
                        object.insert("workspace".to_string(), Value::Bool(true));
                        Value::Object(object)
                    }
                    DependencySpec::Git {
                        git,
                        rev,
                        tag,
                        branch,
                    } => {
                        let mut object = Map::new();
                        object.insert("git".to_string(), Value::String(git.clone()));
                        if let Some(rev) = rev {
                            object.insert("rev".to_string(), Value::String(rev.clone()));
                        }
                        if let Some(tag) = tag {
                            object.insert("tag".to_string(), Value::String(tag.clone()));
                        }
                        if let Some(branch) = branch {
                            object.insert("branch".to_string(), Value::String(branch.clone()));
                        }
                        Value::Object(object)
                    }
                };
                (name.clone(), value)
            })
            .collect(),
    )
}

/// Writes a manifest as deterministic pretty-printed JSON with a trailing newline.
pub fn write_manifest(path: &Path, manifest: &PackageManifest) -> Result<(), String> {
    let mut text = manifest.to_json_pretty();
    text.push('\n');
    fs::write(path, text).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Writes an initial package manifest while keeping `build.target` as an array.
pub fn write_initial_manifest(path: &Path, manifest: &PackageManifest) -> Result<(), String> {
    let mut value: Value = serde_json::from_str(&manifest.to_json_pretty())
        .map_err(|error| format!("failed to serialize {}: {error}", path.display()))?;
    let configs: Vec<&mut Value> = match value.get_mut("build") {
        Some(Value::Array(configs)) => configs.iter_mut().collect(),
        Some(config) => vec![config],
        None => Vec::new(),
    };
    for config in configs {
        let Some(target) = config.get_mut("target") else {
            continue;
        };
        if let Some(name) = target.as_str().map(str::to_string) {
            *target = Value::Array(vec![Value::String(name)]);
        }
    }
    let mut text = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("failed to serialize {}: {error}", path.display()))?;
    text.push('\n');
    fs::write(path, text).map_err(|error| format!("failed to write {}: {error}", path.display()))
}
