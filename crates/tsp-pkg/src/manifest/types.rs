//! Data structures describing a `tsp.json` manifest.

use std::collections::BTreeMap;
use std::fmt;

/// One validation error associated with a manifest field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError {
    pub path: String,
    pub message: String,
}

impl ManifestError {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }

    pub(super) fn root(message: impl Into<String>) -> Self {
        Self::new("<root>", message)
    }
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for ManifestError {}

/// An export target, either a string shorthand or a layered `types`/`source`
/// pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportEntry {
    Simple(String),
    Layered {
        types: Option<String>,
        source: Option<String>,
    },
}

/// The `entry` field of a build configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildEntry {
    Single(String),
    Multiple(Vec<String>),
    Named(BTreeMap<String, String>),
}

/// Supported compilation targets for a build configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildTarget {
    Js,
    Native,
}

/// One `build` configuration object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildConfig {
    pub entry: BuildEntry,
    pub dtsp: bool,
    pub out_dir: String,
    pub target: Vec<BuildTarget>,
}

/// The `workspace` section of a root manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub members: Vec<String>,
}

/// A dependency declaration from `dependencies` or `devDependencies`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencySpec {
    Registry(String),
    Path {
        path: String,
    },
    Workspace,
    Git {
        git: String,
        rev: Option<String>,
        tag: Option<String>,
        branch: Option<String>,
    },
}

/// Parsed `tsp.json` manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageManifest {
    pub name: Option<String>,
    pub version: Option<String>,
    pub private: bool,
    pub description: Option<String>,
    pub license: Option<String>,
    pub tsp: Option<String>,
    pub exports: BTreeMap<String, ExportEntry>,
    pub imports: BTreeMap<String, String>,
    pub bin: BTreeMap<String, String>,
    pub build: Option<Vec<BuildConfig>>,
    pub dependencies: BTreeMap<String, DependencySpec>,
    pub dev_dependencies: BTreeMap<String, DependencySpec>,
    pub workspace: Option<WorkspaceConfig>,
}
