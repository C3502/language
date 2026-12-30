//! Package graph construction and deterministic module resolution.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::fs::{
    canonicalize_path, directory_of, is_relative_specifier, normalize_path, path_to_string,
    PackageFs,
};
use crate::lockfile::{cached_package_path, git_cache_path, LockedSource, Lockfile};
use crate::manifest::{validate_package_name, DependencySpec, ExportEntry, PackageManifest};
use crate::semver::{Version, VersionReq};

use super::workspace::expand_member_pattern;

/// The identity of a resolved package instance.
///
/// Two modules share a package identity—and therefore, when they resolve to
/// the same path, a module instance and nominal type identity—only when both
/// `name` and exact `version` match.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageIdentity {
    pub name: String,
    pub version: String,
}

impl PackageIdentity {
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
        }
    }
}

/// A validated dependency name (`@scope/name`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageName(pub String);

/// One discovered `tsp.json` package.
#[derive(Clone, Debug)]
pub struct PackageContext {
    /// Canonical directory containing the package's `tsp.json`.
    pub root: String,
    pub manifest: PackageManifest,
    /// Present only when the manifest declares both `name` and `version`.
    pub identity: Option<PackageIdentity>,
}

/// A package-level resolution failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageError {
    pub message: String,
    pub label: String,
}

impl PackageError {
    fn new(message: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            label: label.into(),
        }
    }
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PackageError {}

/// The result of resolving a module specifier to candidate file paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSpecifier {
    /// Candidate paths in priority order; the first existing file wins.
    pub candidates: Vec<String>,
    /// For a layered `{ types, source }` export, the paired `.tsp`
    /// implementation source recorded on the loaded declaration module.
    pub implementation_source: Option<String>,
}

/// The resolved package graph for an entry module or directory.
#[derive(Clone, Debug, Default)]
pub struct PackageGraph {
    /// All discovered packages keyed by canonical root directory.
    pub packages: BTreeMap<String, PackageContext>,
    /// Dependency resolutions: requester package root → dependency name →
    /// resolved target package root.
    pub resolutions: BTreeMap<String, BTreeMap<String, String>>,
    /// Workspace member roots expanded from the workspace root manifest.
    pub workspace_members: BTreeSet<String>,
    /// Directory containing the workspace root `tsp.json`, when present.
    pub workspace_root: Option<String>,
    /// Directory of the nearest `tsp.json` enclosing the entry path.
    pub entry_package: Option<String>,
    /// Non-fatal package analysis errors (invalid manifests, unresolved
    /// dependencies, version conflicts) surfaced as module-graph diagnostics.
    pub errors: Vec<PackageError>,
}

impl PackageGraph {
    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// Returns the innermost package whose root contains `path`.
    pub fn package_for_path(&self, path: &str) -> Option<&PackageContext> {
        let path = canonicalize_path(path);
        let mut best: Option<&PackageContext> = None;
        for (root, context) in &self.packages {
            if !path_is_within(root, &path) {
                continue;
            }
            if best.is_none_or(|current| root.len() > current.root.len()) {
                best = Some(context);
            }
        }
        best
    }

    /// Returns the package identity of the innermost package containing `path`.
    pub fn identity_for_path(&self, path: &str) -> Option<PackageIdentity> {
        self.package_for_path(path)
            .and_then(|context| context.identity.clone())
    }

    /// Returns the resolved target package root for `requester_root`'s
    /// dependency named `name`.
    pub fn dependency_root(&self, requester_root: &str, name: &str) -> Option<&str> {
        self.resolutions
            .get(requester_root)
            .and_then(|dependencies| dependencies.get(name))
            .map(String::as_str)
    }

    /// Resolves a non-stdlib module specifier from `from_path` according to
    /// the deterministic four-step order (relative, `#` alias, bare package).
    pub fn resolve_specifier(
        &self,
        from_path: &str,
        specifier: &str,
    ) -> Result<ResolvedSpecifier, PackageError> {
        if is_relative_specifier(specifier) {
            return Ok(ResolvedSpecifier {
                candidates: relative_path_candidates(from_path, specifier),
                implementation_source: None,
            });
        }
        if specifier.starts_with('#') {
            self.resolve_private_alias(from_path, specifier)
                .map(|candidates| ResolvedSpecifier {
                    candidates,
                    implementation_source: None,
                })
        } else if specifier.starts_with('@') {
            self.resolve_bare_specifier(from_path, specifier)
        } else {
            Err(PackageError::new(
                format!(
                    "cannot resolve module `{specifier}`: only relative paths, `#` imports, `@scope/name` packages, and `std/*` are supported"
                ),
                "unsupported module specifier",
            ))
        }
    }

    /// Resolves a `#...` private import within the enclosing package's
    /// `imports` table. A miss is an error and never falls back to another
    /// resolution category.
    pub fn resolve_private_alias(
        &self,
        from_path: &str,
        specifier: &str,
    ) -> Result<Vec<String>, PackageError> {
        let Some(current) = self.package_for_path(from_path) else {
            return Err(PackageError::new(
                format!(
                    "cannot resolve private import `{specifier}`: no `tsp.json` package encloses `{from_path}`"
                ),
                "private import outside a package",
            ));
        };
        let Some((target, capture)) = match_import_alias(&current.manifest.imports, specifier)
        else {
            return Err(PackageError::new(
                format!(
                    "private import `{specifier}` is not defined in `imports` of `{}`",
                    join_path(&current.root, "tsp.json")
                ),
                "unknown private import",
            ));
        };
        let target = substitute_wildcard(target, capture.as_deref());
        let normalized = normalize_path(&current.root, &target);
        Ok(module_file_candidates(&normalized))
    }

    /// Resolves a bare `@scope/name[/subpath]` specifier using package
    /// self-reference, explicit dependency declarations, and strict `exports`
    /// matching on the target package.
    pub fn resolve_bare_specifier(
        &self,
        from_path: &str,
        specifier: &str,
    ) -> Result<ResolvedSpecifier, PackageError> {
        let (name, subpath) = parse_bare_specifier(specifier)?;
        let Some(current) = self.package_for_path(from_path) else {
            return Err(PackageError::new(
                format!(
                    "cannot resolve package `{specifier}`: no `tsp.json` package encloses `{from_path}`"
                ),
                "bare import outside a package",
            ));
        };

        let target: &PackageContext = if current.manifest.name.as_deref() == Some(name.as_str()) {
            current
        } else {
            let declared = current.manifest.dependencies.contains_key(&name)
                || current.manifest.dev_dependencies.contains_key(&name);
            if !declared {
                return Err(PackageError::new(
                    format!(
                        "cannot resolve `{specifier}`: package `{name}` is not declared in `dependencies` or `devDependencies` of `{}` (ghost dependencies are not allowed)",
                        join_path(&current.root, "tsp.json")
                    ),
                    "undeclared dependency",
                ));
            }
            let Some(target_root) = self.dependency_root(&current.root, &name) else {
                return Err(PackageError::new(
                    format!(
                        "cannot resolve dependency `{name}` declared by `{}`: no matching version was resolved",
                        join_path(&current.root, "tsp.json")
                    ),
                    "unresolved dependency",
                ));
            };
            let Some(context) = self.packages.get(target_root) else {
                return Err(PackageError::new(
                    format!(
                        "cannot resolve dependency `{name}` declared by `{}`: resolved package root `{target_root}` is missing",
                        join_path(&current.root, "tsp.json")
                    ),
                    "unresolved dependency",
                ));
            };
            context
        };

        let Some((entry, capture)) = match_export(&target.manifest, &subpath) else {
            return Err(PackageError::new(
                format!(
                    "module `{specifier}` is not exported by package `{}`: add it to `exports` in `{}` (deep imports into package internals are not allowed)",
                    target
                        .manifest
                        .name
                        .as_deref()
                        .unwrap_or(&target.root),
                    join_path(&target.root, "tsp.json")
                ),
                "module is not exported",
            ));
        };

        materialize_export(target, entry, capture.as_deref())
    }
}

/// Computes the loader key for a module at `path` belonging to `identity`.
///
/// Named, versioned package modules use `pkg:<name>@<version>:<path>` so the
/// same module path under different package versions cannot collide. Modules
/// outside a named package keep the single-file `file:<path>` key.
pub fn module_key(identity: Option<&PackageIdentity>, path: &str) -> String {
    match identity {
        Some(identity) => format!("pkg:{}@{}:{}", identity.name, identity.version, path),
        None => format!("file:{path}"),
    }
}

/// Resolves `specifier` relative to `from_path` into candidate paths.
///
/// Explicit `.tsp` / `.d.tsp` specifiers match exactly. Specifiers without an
/// extension try `<p>.tsp` → `<p>.d.tsp` → `<p>/index.tsp` →
/// `<p>/index.d.tsp`, in that order.
pub fn relative_path_candidates(from_path: &str, specifier: &str) -> Vec<String> {
    let base = directory_of(&canonicalize_path(from_path));
    let normalized = normalize_path(&base, specifier);
    module_file_candidates(&normalized)
}

/// Returns the ordered file candidates for an extension-less or explicit
/// module path.
pub fn module_file_candidates(normalized: &str) -> Vec<String> {
    if normalized.ends_with(".d.tsp") || normalized.ends_with(".tsp") {
        vec![normalized.to_string()]
    } else {
        vec![
            format!("{normalized}.tsp"),
            format!("{normalized}.d.tsp"),
            format!("{normalized}/index.tsp"),
            format!("{normalized}/index.d.tsp"),
        ]
    }
}

/// Discovers workspaces, packages, and dependency resolutions for `entry`.
pub fn analyze_packages(entry: &str, fs: &dyn PackageFs) -> PackageGraph {
    let mut graph = PackageGraph::default();
    let entry = canonicalize_path(entry);
    let start = entry_start_directory(&entry, fs);

    let mut manifest_cache: BTreeMap<String, Option<PackageManifest>> = BTreeMap::new();

    // 1. Walk up from the entry looking for the nearest `tsp.json` package and
    //    the nearest ancestor workspace root manifest.
    let mut directory = start;
    loop {
        let manifest_path = join_path(&directory, "tsp.json");
        if fs.read_text(&manifest_path).is_some() {
            if let Some(manifest) =
                load_manifest(&directory, fs, &mut manifest_cache, &mut graph.errors)
            {
                if graph.entry_package.is_none() {
                    graph.entry_package = Some(directory.clone());
                }
                if graph.workspace_root.is_none() && manifest.workspace.is_some() {
                    graph.workspace_root = Some(directory.clone());
                }
                insert_package(&mut graph, &directory, manifest);
            }
        }
        let parent = directory_of(&directory);
        if parent == directory {
            break;
        }
        directory = parent;
    }

    // 2. Expand workspace members (`packages/*` style simple globs).
    if let Some(workspace_root) = graph.workspace_root.clone() {
        let members = manifest_cache
            .get(&workspace_root)
            .cloned()
            .flatten()
            .and_then(|manifest| manifest.workspace)
            .map(|workspace| workspace.members)
            .unwrap_or_default();
        for pattern in &members {
            for member_dir in expand_member_pattern(&workspace_root, pattern, fs) {
                if let Some(manifest) =
                    load_manifest(&member_dir, fs, &mut manifest_cache, &mut graph.errors)
                {
                    graph.workspace_members.insert(member_dir.clone());
                    insert_package(&mut graph, &member_dir, manifest);
                }
            }
        }
    }
    let scope_roots = package_scope_roots(&graph);

    // 3. Follow local `path` dependencies to discover packages outside the
    //    workspace.
    let mut visited: BTreeSet<String> = graph.packages.keys().cloned().collect();
    let mut queue: VecDeque<String> = graph.packages.keys().cloned().collect();
    while let Some(root) = queue.pop_front() {
        let Some(context) = graph.packages.get(&root).cloned() else {
            continue;
        };
        let mut dependencies: Vec<&DependencySpec> =
            context.manifest.dependencies.values().collect();
        if scope_roots.contains(&root) {
            dependencies.extend(context.manifest.dev_dependencies.values());
        }
        for dependency in dependencies {
            let DependencySpec::Path { path } = dependency else {
                continue;
            };
            let target = normalize_path(&root, path);
            if !visited.insert(target.clone()) {
                continue;
            }
            let manifest_path = join_path(&target, "tsp.json");
            if let Some(manifest) =
                load_manifest(&target, fs, &mut manifest_cache, &mut graph.errors)
            {
                insert_package(&mut graph, &target, manifest);
                queue.push_back(target);
            } else if fs.read_text(&manifest_path).is_none() {
                graph.errors.push(PackageError::new(
                    format!(
                        "path dependency `{path}` declared by `{}` does not contain `tsp.json`",
                        join_path(&root, "tsp.json")
                    ),
                    "missing path dependency",
                ));
            }
        }
    }

    // 4. Add packages addressed by the project's `tsp.lock` (path, workspace,
    //    or content-addressed cache entries).
    let lock_root = graph
        .workspace_root
        .clone()
        .or_else(|| graph.entry_package.clone());
    if let Some(lock_root) = lock_root {
        let lock_path = join_path(&lock_root, "tsp.lock");
        if let Some(text) = fs.read_text(&lock_path) {
            match Lockfile::parse_json(&text) {
                Ok(lockfile) => {
                    for package in lockfile.packages.values() {
                        let root = match &package.source {
                            LockedSource::Path { path } => Some(normalize_path(&lock_root, path)),
                            LockedSource::Workspace { path } => Some(normalize_path(
                                graph.workspace_root.as_deref().unwrap_or(&lock_root),
                                path,
                            )),
                            LockedSource::Registry => {
                                Some(path_to_string(&cached_package_path(&package.integrity)))
                            }
                            LockedSource::Git { git, rev } => {
                                Some(path_to_string(&git_cache_path(git, rev)))
                            }
                        };
                        let Some(root) = root else {
                            continue;
                        };
                        if visited.insert(root.clone()) {
                            if let Some(manifest) =
                                load_manifest(&root, fs, &mut manifest_cache, &mut graph.errors)
                            {
                                insert_package(&mut graph, &root, manifest);
                            }
                        }
                    }
                }
                Err(error) => graph.errors.push(PackageError::new(
                    format!("{lock_path}: {error}"),
                    "invalid lockfile",
                )),
            }
        }
    }

    // 5. Resolve dependency constraints with semver-compatible convergence.
    resolve_dependencies(&mut graph);
    graph
}

fn entry_start_directory(entry: &str, fs: &dyn PackageFs) -> String {
    if entry.ends_with(".tsp") {
        return directory_of(entry);
    }
    if fs.read_text(&join_path(entry, "tsp.json")).is_some() || fs.list_dir(entry).is_some() {
        return entry.to_string();
    }
    directory_of(entry)
}

fn load_manifest(
    root: &str,
    fs: &dyn PackageFs,
    cache: &mut BTreeMap<String, Option<PackageManifest>>,
    errors: &mut Vec<PackageError>,
) -> Option<PackageManifest> {
    if let Some(cached) = cache.get(root) {
        return cached.clone();
    }
    let manifest_path = join_path(root, "tsp.json");
    let parsed = match fs.read_text(&manifest_path) {
        Some(text) => match PackageManifest::parse_json(&text) {
            Ok(manifest) => Some(manifest),
            Err(manifest_errors) => {
                for error in manifest_errors {
                    errors.push(PackageError::new(
                        format!("{manifest_path}: {error}"),
                        "invalid tsp.json",
                    ));
                }
                None
            }
        },
        None => None,
    };
    cache.insert(root.to_string(), parsed.clone());
    parsed
}

pub(super) fn insert_package(graph: &mut PackageGraph, root: &str, manifest: PackageManifest) {
    let identity = match (&manifest.name, &manifest.version) {
        (Some(name), Some(version)) => Some(PackageIdentity::new(name, version)),
        _ => None,
    };
    graph
        .packages
        .entry(root.to_string())
        .or_insert_with(|| PackageContext {
            root: root.to_string(),
            manifest,
            identity,
        });
}

pub(super) fn package_scope_roots(graph: &PackageGraph) -> BTreeSet<String> {
    let mut roots = graph.workspace_members.clone();
    if let Some(root) = &graph.workspace_root {
        roots.insert(root.clone());
    }
    if let Some(entry) = &graph.entry_package {
        roots.insert(entry.clone());
    }
    roots
}

/// Returns the wildcard capture when `text` matches a single-`*` `pattern`.
fn wildcard_capture(pattern: &str, text: &str) -> Option<String> {
    let (prefix, suffix) = pattern.split_once('*')?;
    if text.len() < prefix.len() + suffix.len() {
        return None;
    }
    if text.starts_with(prefix) && text.ends_with(suffix) {
        Some(text[prefix.len()..text.len() - suffix.len()].to_string())
    } else {
        None
    }
}

fn substitute_wildcard(target: &str, capture: Option<&str>) -> String {
    match (target.find('*'), capture) {
        (Some(index), Some(capture)) => {
            let mut substituted = String::with_capacity(target.len() + capture.len());
            substituted.push_str(&target[..index]);
            substituted.push_str(capture);
            substituted.push_str(&target[index + 1..]);
            substituted
        }
        _ => target.to_string(),
    }
}

type ImportMatch<'a> = (&'a String, Option<String>);

fn match_import_alias<'a>(
    imports: &'a BTreeMap<String, String>,
    specifier: &str,
) -> Option<ImportMatch<'a>> {
    if let Some(target) = imports.get(specifier) {
        return Some((target, None));
    }
    let mut best: Option<(usize, ImportMatch<'a>)> = None;
    for (pattern, target) in imports {
        let Some(capture) = wildcard_capture(pattern, specifier) else {
            continue;
        };
        let prefix_len = pattern.find('*').unwrap_or(0);
        if best.as_ref().is_none_or(|(length, _)| prefix_len > *length) {
            best = Some((prefix_len, (target, Some(capture))));
        }
    }
    best.map(|(_, matched)| matched)
}

fn match_export<'a>(
    manifest: &'a PackageManifest,
    subpath: &str,
) -> Option<(&'a ExportEntry, Option<String>)> {
    if let Some(entry) = manifest.exports.get(subpath) {
        return Some((entry, None));
    }
    let mut best: Option<(usize, usize, &ExportEntry, String)> = None;
    for (pattern, entry) in &manifest.exports {
        let Some(capture) = wildcard_capture(pattern, subpath) else {
            continue;
        };
        let Some(star) = pattern.find('*') else {
            continue;
        };
        let prefix_len = star;
        let suffix_len = pattern.len() - star - 1;
        let is_better = match &best {
            None => true,
            Some((best_prefix, best_suffix, _, _)) => {
                (prefix_len, suffix_len) > (*best_prefix, *best_suffix)
            }
        };
        if is_better {
            best = Some((prefix_len, suffix_len, entry, capture));
        }
    }
    best.map(|(_, _, entry, capture)| (entry, Some(capture)))
}

fn materialize_export(
    target: &PackageContext,
    entry: &ExportEntry,
    capture: Option<&str>,
) -> Result<ResolvedSpecifier, PackageError> {
    match entry {
        ExportEntry::Simple(path) => {
            let substituted = substitute_wildcard(path, capture);
            let normalized = normalize_path(&target.root, &substituted);
            let candidates = export_file_candidates(&normalized);
            Ok(ResolvedSpecifier {
                candidates,
                implementation_source: None,
            })
        }
        ExportEntry::Layered { types, source } => {
            let primary = types.as_deref().or(source.as_deref()).ok_or_else(|| {
                PackageError::new(
                    "layered export must declare `types` and/or `source`",
                    "invalid export",
                )
            })?;
            let substituted = substitute_wildcard(primary, capture);
            let normalized = normalize_path(&target.root, &substituted);
            let candidates = export_file_candidates(&normalized);
            let implementation_source = if types.is_some() {
                source.as_ref().map(|source| {
                    normalize_path(&target.root, &substitute_wildcard(source, capture))
                })
            } else {
                None
            };
            Ok(ResolvedSpecifier {
                candidates,
                implementation_source,
            })
        }
    }
}

fn export_file_candidates(normalized: &str) -> Vec<String> {
    module_file_candidates(normalized)
}

fn parse_bare_specifier(specifier: &str) -> Result<(String, String), PackageError> {
    let Some(rest) = specifier.strip_prefix('@') else {
        return Err(PackageError::new(
            format!("invalid package specifier `{specifier}`: expected `@scope/name`"),
            "invalid package specifier",
        ));
    };
    let mut parts = rest.split('/');
    let scope = parts.next().unwrap_or_default();
    let Some(package) = parts.next() else {
        return Err(PackageError::new(
            format!("invalid package specifier `{specifier}`: expected `@scope/name`"),
            "invalid package specifier",
        ));
    };
    let name = format!("@{scope}/{package}");
    if let Err(message) = validate_package_name(&name) {
        return Err(PackageError::new(
            format!("invalid package specifier `{specifier}`: {message}"),
            "invalid package specifier",
        ));
    }
    let subpath_parts: Vec<&str> = parts.collect();
    let mut subpath = String::from(".");
    let has_subpath = subpath_parts.iter().any(|part| !part.is_empty());
    if has_subpath {
        if subpath_parts
            .iter()
            .any(|part| *part == ".." || part.contains('\\'))
        {
            return Err(PackageError::new(
                format!("invalid package specifier `{specifier}`: subpath may not contain `..`"),
                "invalid package specifier",
            ));
        }
        subpath.push('/');
        subpath.push_str(&subpath_parts.join("/"));
    }
    Ok((name, subpath))
}

fn path_is_within(root: &str, path: &str) -> bool {
    if root.is_empty() {
        return !path.starts_with('/');
    }
    if root.ends_with('/') {
        return path.starts_with(root);
    }
    path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

pub(super) fn join_path(directory: &str, child: &str) -> String {
    if directory.is_empty() {
        child.to_string()
    } else if directory.ends_with('/') {
        format!("{directory}{child}")
    } else {
        format!("{directory}/{child}")
    }
}

#[derive(Clone, Debug)]
struct RegistryConstraint {
    requester: String,
    requirement: VersionReq,
}

pub(super) fn resolve_dependencies(graph: &mut PackageGraph) {
    let scope_roots = package_scope_roots(graph);
    let mut active = scope_roots.clone();
    let mut final_resolutions = BTreeMap::new();
    let mut final_errors = Vec::new();

    for _ in 0..=graph.packages.len() {
        let (resolutions, errors) = compute_resolutions(graph, &active);
        let mut next_active = scope_roots.clone();
        let mut work: VecDeque<String> = scope_roots.iter().cloned().collect();
        while let Some(requester) = work.pop_front() {
            let Some(edges) = resolutions.get(&requester) else {
                continue;
            };
            for target in edges.values() {
                if next_active.insert(target.clone()) {
                    work.push_back(target.clone());
                }
            }
        }
        if next_active == active {
            final_resolutions = resolutions;
            final_errors = errors;
            break;
        }
        active = next_active;
        final_resolutions = resolutions;
        final_errors = errors;
    }

    graph.resolutions = final_resolutions;
    graph.errors.extend(final_errors);
}

fn compute_resolutions(
    graph: &PackageGraph,
    active: &BTreeSet<String>,
) -> (
    BTreeMap<String, BTreeMap<String, String>>,
    Vec<PackageError>,
) {
    let candidates = candidate_index(graph);
    let scope_roots = package_scope_roots(graph);
    let mut errors = Vec::new();
    let mut resolutions: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    type RegistryGroups = BTreeMap<(String, Option<(u64, u64, u64)>), Vec<RegistryConstraint>>;
    let mut registry_groups: RegistryGroups = BTreeMap::new();

    let roots: Vec<String> = active.iter().cloned().collect();
    for requester in &roots {
        let Some(context) = graph.packages.get(requester) else {
            continue;
        };
        let mut dependencies: Vec<(&String, &DependencySpec)> =
            context.manifest.dependencies.iter().collect();
        if scope_roots.contains(requester) {
            dependencies.extend(context.manifest.dev_dependencies.iter());
        }
        for (name, dependency) in dependencies {
            match dependency {
                DependencySpec::Registry(range) => match VersionReq::parse(range) {
                    Ok(requirement) => {
                        let group = requirement
                            .minimum_version()
                            .map(|version| version.compatibility_class());
                        registry_groups
                            .entry((name.clone(), group))
                            .or_default()
                            .push(RegistryConstraint {
                                requester: requester.clone(),
                                requirement,
                            });
                    }
                    Err(error) => errors.push(PackageError::new(
                        format!(
                            "dependency `{name}` of `{}` has invalid version range `{range}`: {error}",
                            join_path(requester, "tsp.json")
                        ),
                        "invalid version range",
                    )),
                },
                DependencySpec::Path { path } => {
                    let target_root = normalize_path(requester, path);
                    match graph.packages.get(&target_root) {
                        Some(target) => {
                            match target.manifest.name.as_deref() {
                                Some(target_name) if target_name == name => {
                                    resolutions
                                        .entry(requester.clone())
                                        .or_default()
                                        .insert(name.clone(), target_root);
                                }
                                Some(target_name) => errors.push(PackageError::new(
                                    format!(
                                        "path dependency `{name}` declared by `{}` resolves to `{target_root}`, whose package name is `{target_name}`",
                                        join_path(requester, "tsp.json")
                                    ),
                                    "path dependency name mismatch",
                                )),
                                None => errors.push(PackageError::new(
                                    format!(
                                        "path dependency `{name}` declared by `{}` resolves to `{target_root}`, which does not declare a `name`",
                                        join_path(requester, "tsp.json")
                                    ),
                                    "path dependency missing name",
                                )),
                            }
                        }
                        None => errors.push(PackageError::new(
                            format!(
                                "cannot resolve path dependency `{name}` declared by `{}` (looked in `{target_root}`)",
                                join_path(requester, "tsp.json")
                            ),
                            "unresolved path dependency",
                        )),
                    }
                }
                DependencySpec::Workspace => {
                    let mut best: Option<(&String, Version)> = None;
                    for member in &graph.workspace_members {
                        let Some(member_context) = graph.packages.get(member) else {
                            continue;
                        };
                        if member_context.manifest.name.as_deref() != Some(name.as_str()) {
                            continue;
                        }
                        let version = member_context
                            .manifest
                            .version
                            .as_deref()
                            .and_then(|text| Version::parse(text).ok())
                            .unwrap_or_else(|| Version::new(0, 0, 0));
                        if best
                            .as_ref()
                            .is_none_or(|(_, current)| version > *current)
                        {
                            best = Some((member, version));
                        }
                    }
                    if let Some((member, _)) = best {
                        resolutions
                            .entry(requester.clone())
                            .or_default()
                            .insert(name.clone(), member.clone());
                    } else {
                        errors.push(PackageError::new(
                            format!(
                                "dependency `{name}` of `{}` is declared as a workspace member, but no workspace member has that name",
                                join_path(requester, "tsp.json")
                            ),
                            "unresolved workspace dependency",
                        ));
                    }
                }
                DependencySpec::Git { .. } => {
                    let resolved = candidates
                        .get(name)
                        .and_then(|versions| versions.iter().next_back())
                        .map(|(_, root)| root.clone());
                    if let Some(root) = resolved {
                        resolutions
                            .entry(requester.clone())
                            .or_default()
                            .insert(name.clone(), root);
                    } else {
                        errors.push(PackageError::new(
                            format!(
                                "cannot resolve git dependency `{name}` declared by `{}`: no local package with that name is available",
                                join_path(requester, "tsp.json")
                            ),
                            "unresolved git dependency",
                        ));
                    }
                }
            }
        }
    }

    for ((name, group), constraints) in &registry_groups {
        let Some(versions) = candidates.get(name) else {
            errors.push(PackageError::new(
                format!(
                    "cannot resolve dependency `{name}`: no package named `{name}` is available in the workspace or local packages"
                ),
                "unresolved dependency",
            ));
            continue;
        };
        let chosen = versions.iter().rev().find(|(version, _)| {
            group.is_none_or(|class| version.compatibility_class() == class)
                && constraints
                    .iter()
                    .all(|constraint| constraint.requirement.matches(version))
        });
        match chosen {
            Some((_, root)) => {
                for constraint in constraints {
                    resolutions
                        .entry(constraint.requester.clone())
                        .or_default()
                        .insert(name.clone(), root.clone());
                }
            }
            None => {
                let listed = constraints
                    .iter()
                    .map(|constraint| constraint.requirement.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let requesters: BTreeSet<&str> = constraints
                    .iter()
                    .map(|constraint| constraint.requester.as_str())
                    .collect();
                errors.push(PackageError::new(
                    format!(
                        "no version of `{name}` satisfies the converged constraints [{listed}] required by [{}]",
                        requesters.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                    "version conflict",
                ));
            }
        }
    }

    (resolutions, errors)
}

fn candidate_index(graph: &PackageGraph) -> BTreeMap<String, BTreeMap<Version, String>> {
    let mut roots: Vec<&String> = graph.packages.keys().collect();
    // Workspace members take precedence when the same name/version appears in
    // several places (for example a workspace member and a path copy).
    roots.sort_by_key(|root| !graph.workspace_members.contains(*root));
    let mut index: BTreeMap<String, BTreeMap<Version, String>> = BTreeMap::new();
    for root in roots {
        let Some(context) = graph.packages.get(root) else {
            continue;
        };
        let (Some(name), Some(version)) = (&context.manifest.name, &context.manifest.version)
        else {
            continue;
        };
        let Ok(parsed) = Version::parse(version) else {
            continue;
        };
        index
            .entry(name.clone())
            .or_default()
            .entry(parsed)
            .or_insert_with(|| root.clone());
    }
    index
}
