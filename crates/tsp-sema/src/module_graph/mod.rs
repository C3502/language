//! Module graph construction and source loading.
//!
//! The graph always loads the `std` module first (from embedded declarations,
//! or from a live directory supplied by [`ModuleSource::stdlib_dir`]), then
//! the entry module and every statically imported or re-exported module in
//! deterministic breadth-first order. Standard-library specifiers resolve
//! through [`crate::stdlib`]; relative specifiers are lexically normalized
//! against the importing module's directory and tried with the five supported
//! extensions. Syntax and loading diagnostics are collected alongside
//! immutable ASTs.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use tsp_diagnostics::{DiagnosticBag, SourceId, SourceMap};
use tsp_pkg::{canonicalize_path, directory_of, is_relative_specifier, normalize_path};
use tsp_syntax::ast::SourceFile;

use crate::package::{analyze_packages, module_key, PackageGraph, PackageIdentity};
use crate::stdlib::is_std_specifier;
use crate::target::{CompilationTarget, InactiveRegion};

use loader::Loader;

mod loader;
mod paths;

pub(crate) use loader::{collect_requests, Request};
pub use paths::{relative_import_candidates, specifier_text};

/// Stable identity of a loaded module.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleId(pub u32);

/// Source of module text for the module graph.
pub trait ModuleSource {
    /// Reads a module by its path. Returns `None` when the path does not exist.
    fn read_module(&self, path: &str) -> Option<String>;

    /// Optional directory containing on-disk standard-library declaration files
    /// (`std/*.d.tsp`). When `Some`, the module loader reads stdlib sources
    /// through [`Self::read_module`] (honoring editor overlays and live disk
    /// edits) and falls back to the embedded declarations for any missing file.
    fn stdlib_dir(&self) -> Option<&Path> {
        None
    }

    /// Reads arbitrary text (such as `tsp.json` or `tsp.lock`) by path.
    ///
    /// Implementations that only model module files can keep the default,
    /// which delegates to [`ModuleSource::read_module`].
    fn read_text(&self, path: &str) -> Option<String> {
        self.read_module(path)
    }

    /// Lists the direct child names of `dir`, when directory listing is
    /// available. Used to expand workspace member globs and find packages.
    fn list_dir(&self, _dir: &str) -> Option<Vec<String>> {
        None
    }
}

/// In-memory module source used by tests and `analyze_file`.
#[derive(Clone, Debug, Default)]
pub struct MemoryFs {
    files: HashMap<String, String>,
}

impl MemoryFs {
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

impl ModuleSource for MemoryFs {
    fn read_module(&self, path: &str) -> Option<String> {
        self.files.get(&canonicalize_path(path)).cloned()
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        let dir = canonicalize_path(dir);
        let prefix = if dir.is_empty() || dir.ends_with('/') {
            dir.clone()
        } else {
            format!("{dir}/")
        };
        let mut children = std::collections::BTreeSet::new();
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

/// Filesystem-backed module source used by `analyze_disk_file` and `tsp check`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiskFs;

impl DiskFs {
    pub fn new() -> Self {
        Self
    }
}

impl ModuleSource for DiskFs {
    fn read_module(&self, path: &str) -> Option<String> {
        // Windows accepts forward-slash separators, so the canonical module
        // paths produced by this module are readable on every platform.
        fs::read_to_string(path).ok()
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        let entries = fs::read_dir(dir).ok()?;
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        Some(names)
    }
}

/// One parsed module in the graph.
#[derive(Clone, Debug)]
pub struct LoadedModule {
    pub id: ModuleId,
    pub specifier: String,
    pub path: String,
    pub is_stdlib: bool,
    pub is_declaration_file: bool,
    pub source_id: SourceId,
    pub ast: Arc<SourceFile>,
    /// Regions excluded from `ast` by conditional compilation for the active
    /// target, each paired with a target where the region is active.
    pub inactive_regions: Vec<InactiveRegion>,
    /// Resolved `(name, version)` identity when this module belongs to a named,
    /// versioned package; `None` in zero-config single-file mode or for
    /// unversioned private packages.
    pub package: Option<PackageIdentity>,
    /// When this `.d.tsp` module is the `types` layer of a layered
    /// `exports: { types, source }` entry, the paired `.tsp` implementation
    /// source path.
    pub implementation_source_path: Option<String>,
}

/// Whether loading a declaration file also loads its backing implementation.
///
/// Declaration files (`.d.tsp`) and implementation modules (`.tsp`) form two
/// layers. Layer 1 (editing, hover, completion, contract checking) only needs
/// the declaration layer; layer 2 (code generation, macro expansion, and
/// secondary navigation) needs the implementation modules that the contracts
/// link to.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LinkMode {
    /// Loads backing `.tsp` implementation modules linked from `.d.tsp`
    /// contracts (`@Implementation`, `exports.source`, or same-stem sibling)
    /// and validates full signature/member compatibility.
    #[default]
    FullImplementation,
    /// Layer 1 contract-only mode: parses and type-checks `.d.tsp`
    /// declarations without loading backing `.tsp` implementation files.
    ContractOnly,
}

/// The complete module graph for one analysis run.
#[derive(Clone, Debug)]
pub struct ModuleGraph {
    pub modules: Vec<LoadedModule>,
    pub entry: ModuleId,
    pub std: ModuleId,
    pub sources: SourceMap,
    pub diagnostics: DiagnosticBag,
    /// Dependency edges aligned with `modules`; each list preserves source order.
    pub dependencies: Vec<Vec<ModuleId>>,
    /// Target used to evaluate conditional compilation directives.
    pub target: CompilationTarget,
    /// Whether backing `.tsp` implementation modules are loaded for `.d.tsp`
    /// contracts.
    pub link_mode: LinkMode,
    /// Lookup table for loader keys (`file:<path>` and `std:<specifier>`).
    pub by_key: HashMap<String, ModuleId>,
    /// Lookup table for canonical module paths.
    pub by_path: HashMap<String, ModuleId>,
    /// Resolved package graph (workspaces, dependencies, multi-version
    /// convergence). Empty in zero-config single-file mode.
    pub package_graph: PackageGraph,
}

impl ModuleGraph {
    /// Builds a module graph starting from `entry` for the host target.
    pub fn build(entry: &str, fs: &dyn ModuleSource) -> Self {
        Self::build_with_target(entry, fs, CompilationTarget::host())
    }

    /// Builds a module graph starting from `entry` for an explicit target.
    pub fn build_with_target(
        entry: &str,
        fs: &dyn ModuleSource,
        target: CompilationTarget,
    ) -> Self {
        Self::build_with_options(entry, fs, target, LinkMode::FullImplementation)
    }

    /// Builds a module graph starting from `entry` for an explicit target and
    /// declaration/implementation link mode.
    ///
    /// In [`LinkMode::ContractOnly`] mode the graph skips every
    /// `@Implementation`, `exports.source`, and same-stem sibling request
    /// issued by a non-stdlib `.d.tsp` module, so backing `.tsp`
    /// implementation files are never read, parsed, or type-checked. The
    /// `implementation_source_path` metadata recorded from
    /// `exports: { types, source }` is still preserved.
    pub fn build_with_options(
        entry: &str,
        fs: &dyn ModuleSource,
        target: CompilationTarget,
        link_mode: LinkMode,
    ) -> Self {
        let package_graph = if is_std_specifier(entry) {
            PackageGraph::default()
        } else {
            analyze_packages(entry, fs)
        };
        let mut loader = Loader::new(fs, target, package_graph, link_mode);
        let std_id = loader
            .load_std("std")
            .unwrap_or_else(|| loader.load_missing_std("std"));
        let entry_id = if is_std_specifier(entry) {
            loader
                .load_std(entry)
                .unwrap_or_else(|| loader.load_missing_std(entry))
        } else {
            loader.load_entry(entry)
        };
        loader.report_package_errors(entry_id);
        loader.discover(std_id, entry_id);
        let Loader {
            modules,
            dependencies,
            sources,
            diagnostics,
            by_key,
            package_graph,
            ..
        } = loader;
        let mut by_path = HashMap::with_capacity(modules.len());
        for module in &modules {
            by_path.entry(module.path.clone()).or_insert(module.id);
        }
        Self {
            modules,
            entry: entry_id,
            std: std_id,
            sources,
            diagnostics,
            dependencies,
            target,
            link_mode,
            by_key,
            by_path,
            package_graph,
        }
    }

    pub fn module(&self, id: ModuleId) -> &LoadedModule {
        &self.modules[id.0 as usize]
    }

    pub fn module_by_path(&self, path: &str) -> Option<&LoadedModule> {
        let path = canonicalize_path(path);
        self.by_path.get(&path).map(|&id| self.module(id))
    }

    pub fn dependencies(&self, id: ModuleId) -> &[ModuleId] {
        self.dependencies
            .get(id.0 as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &LoadedModule> {
        self.modules.iter()
    }

    /// Resolves a specifier that was already recorded as an edge of `from`.
    ///
    /// Follows the deterministic four-step order from `language-design.md`
    /// section 1.19.4: `std`/`std/*`, relative paths, `#` private aliases, and
    /// bare `@scope/name` packages with strict `exports` matching.
    pub fn resolve_specifier(&self, from: ModuleId, specifier: &str) -> Option<ModuleId> {
        let specifier = specifier_text(specifier);
        if is_std_specifier(&specifier) {
            return self.by_key.get(&format!("std:{specifier}")).copied();
        }
        let from_module = self.module(from);
        let resolved = self
            .package_graph
            .resolve_specifier(&from_module.path, &specifier)
            .ok()?;
        resolved
            .candidates
            .iter()
            .find_map(|candidate| self.module_for_loaded_path(candidate))
    }

    /// Looks up a loaded module by canonical path, preferring the key qualified
    /// by the package identity that encloses the path.
    fn module_for_loaded_path(&self, path: &str) -> Option<ModuleId> {
        let path = canonicalize_path(path);
        let identity = self.package_graph.identity_for_path(&path);
        if let Some(&id) = self.by_key.get(&module_key(identity.as_ref(), &path)) {
            if !self.module(id).is_stdlib {
                return Some(id);
            }
        }
        if let Some(&id) = self.by_key.get(&module_key(None, &path)) {
            if !self.module(id).is_stdlib {
                return Some(id);
            }
        }
        self.by_path
            .get(&path)
            .copied()
            .filter(|&id| !self.module(id).is_stdlib)
    }

    /// Returns the same-directory same-stem `.tsp` implementation module that
    /// backs a `.d.tsp` declaration module, when the module graph loaded one.
    ///
    /// For example, `./src/foo.d.tsp` links to `./src/foo.tsp`. Standard-library
    /// declaration modules and pure external contracts return `None`.
    pub fn default_implementation_module(&self, decl_module: ModuleId) -> Option<ModuleId> {
        let module = self.module(decl_module);
        if module.is_stdlib || !module.is_declaration_file {
            return None;
        }
        // Priority: an explicit `@Implementation` annotation (handled before
        // this fallback by the linker) > the `source` paired with a layered
        // `exports: { types, source }` contract > the same-directory
        // same-stem `foo.tsp`.
        if let Some(source_path) = &module.implementation_source_path {
            return self
                .module_for_loaded_path(source_path)
                .filter(|&id| !self.module(id).is_stdlib);
        }
        let stem = module.path.strip_suffix(".d.tsp")?;
        let path = format!("{stem}.tsp");
        let identity = self
            .package_graph
            .identity_for_path(&path)
            .or_else(|| module.package.clone());
        self.by_key
            .get(&module_key(identity.as_ref(), &path))
            .copied()
            .or_else(|| self.module_for_loaded_path(&path))
            .filter(|&id| !self.module(id).is_stdlib)
    }

    /// Resolves an `@Implementation` `path` written in `decl_module` to the
    /// loaded `.tsp` implementation module, when it exists.
    ///
    /// The path is interpreted relative to the declaring `.d.tsp` file. Paths
    /// that are not relative, point at a `.d.tsp` file, or do not name a loaded
    /// implementation module return `None`.
    pub fn implementation_module_by_path(
        &self,
        decl_module: ModuleId,
        path: &str,
    ) -> Option<ModuleId> {
        let module = self.module(decl_module);
        if module.is_stdlib || !module.is_declaration_file {
            return None;
        }
        if !is_relative_specifier(path) {
            return None;
        }
        let base = directory_of(&module.path);
        let target = normalize_path(&base, path);
        if target.ends_with(".d.tsp") {
            return None;
        }
        let candidates = if target.ends_with(".tsp") {
            vec![target]
        } else {
            vec![format!("{target}.tsp")]
        };
        candidates.into_iter().find_map(|candidate| {
            self.module_for_loaded_path(&candidate).filter(|&id| {
                let module = self.module(id);
                !module.is_stdlib && !module.is_declaration_file
            })
        })
    }
}

#[cfg(test)]
mod tests;
