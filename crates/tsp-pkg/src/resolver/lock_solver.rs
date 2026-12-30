//! Lockfile solving, global cache discovery, and local git checkouts.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::fs::{
    absolute_path, normalize_lexical_path, normalize_path, path_to_string, relative_posix_path,
    DiskPackageFs, PackageFs,
};
use crate::lockfile::{
    compute_dir_integrity, git_cache_path, global_cache_dir, LockedPackage, LockedSource, Lockfile,
};
use crate::manifest::{DependencySpec, PackageManifest};

use super::graph::{
    insert_package, join_path, package_scope_roots, resolve_dependencies, PackageGraph,
};
use super::workspace::expand_workspace_members;

#[derive(Clone, Debug)]
enum LockedSourceKind {
    Registry,
    Path,
    Workspace,
    Git { git: String, rev: String },
}

impl LockedSourceKind {
    fn priority(&self) -> u8 {
        match self {
            Self::Workspace => 3,
            Self::Path => 2,
            Self::Git { .. } => 1,
            Self::Registry => 0,
        }
    }
}

/// The result of solving a lockfile, including non-fatal resolution warnings.
#[derive(Clone, Debug)]
pub struct SolvedLockfile {
    pub lockfile: Lockfile,
    pub warnings: Vec<String>,
}

/// Resolves the dependency graph rooted at `lock_root` and returns its lockfile.
pub fn solve_lockfile(lock_root: &Path) -> Result<Lockfile, String> {
    solve_lockfile_with_warnings(lock_root).map(|solved| solved.lockfile)
}

/// Resolves the dependency graph rooted at `lock_root`, preserving warnings for
/// unresolved registry or git packages that remain absent from local sources.
pub fn solve_lockfile_with_warnings(lock_root: &Path) -> Result<SolvedLockfile, String> {
    let lock_root = absolute_path(lock_root);
    let lock_root_string = path_to_string(&lock_root);
    let fs = DiskPackageFs::new();
    let mut graph = PackageGraph::default();

    let root_manifest_path = lock_root.join("tsp.json");
    let root_manifest = read_manifest_checked(&fs, &root_manifest_path)?;
    insert_package(&mut graph, &lock_root_string, root_manifest.clone());
    graph.entry_package = Some(lock_root_string.clone());

    if let Some(workspace) = &root_manifest.workspace {
        graph.workspace_root = Some(lock_root_string.clone());
        for member in expand_workspace_members(&lock_root, &workspace.members) {
            let member_manifest_path = member.join("tsp.json");
            let manifest = read_manifest_checked(&fs, &member_manifest_path)?;
            let member_root = path_to_string(&member);
            graph.workspace_members.insert(member_root.clone());
            insert_package(&mut graph, &member_root, manifest);
        }
    }

    discover_path_dependencies(&mut graph, &fs)?;
    load_locked_paths(&mut graph, &lock_root, &lock_root_string)?;
    let git_revisions = load_local_git_packages(&mut graph, &fs, &lock_root_string);
    load_cache_candidates(&mut graph, &fs)?;
    discover_path_dependencies(&mut graph, &fs)?;

    resolve_dependencies(&mut graph);

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for error in &graph.errors {
        if matches!(
            error.label.as_str(),
            "unresolved dependency" | "unresolved git dependency"
        ) {
            warnings.push(error.message.clone());
        } else {
            errors.push(error.message.clone());
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }

    let scope_roots = package_scope_roots(&graph);
    let mut target_sources: BTreeMap<String, LockedSourceKind> = BTreeMap::new();
    let mut reachable = BTreeSet::new();
    let mut work: VecDeque<String> = scope_roots.iter().cloned().collect();

    while let Some(requester) = work.pop_front() {
        let Some(edges) = graph.resolutions.get(&requester) else {
            continue;
        };
        for (dependency_name, target) in edges {
            let source =
                dependency_source(&graph, &requester, dependency_name, target, &git_revisions);
            let replace = target_sources
                .get(target)
                .is_none_or(|current| source.priority() > current.priority());
            if replace {
                target_sources.insert(target.clone(), source);
            }
            if reachable.insert(target.clone()) {
                work.push_back(target.clone());
            }
        }
    }

    let mut lockfile = Lockfile::default();
    for target in &reachable {
        let Some(package) = graph.packages.get(target) else {
            continue;
        };
        let Some(name) = package.manifest.name.clone() else {
            return Err(format!(
                "resolved package `{target}` does not declare a `name`"
            ));
        };
        let version = package
            .manifest
            .version
            .clone()
            .unwrap_or_else(|| "0.0.0".to_string());
        let integrity = compute_dir_integrity(Path::new(target))
            .map_err(|error| format!("failed to hash package `{name}` at {target}: {error}"))?;
        let source = match target_sources
            .get(target)
            .cloned()
            .unwrap_or(LockedSourceKind::Registry)
        {
            LockedSourceKind::Workspace => LockedSource::Workspace {
                path: relative_posix_path(&lock_root, Path::new(target)),
            },
            LockedSourceKind::Path => LockedSource::Path {
                path: relative_posix_path(&lock_root, Path::new(target)),
            },
            LockedSourceKind::Git { git, rev } => LockedSource::Git { git, rev },
            LockedSourceKind::Registry => LockedSource::Registry,
        };
        let mut dependencies = BTreeMap::new();
        if let Some(edges) = graph.resolutions.get(target) {
            for (dependency_name, dependency_root) in edges {
                if let Some(dependency) = graph.packages.get(dependency_root) {
                    dependencies.insert(
                        dependency_name.clone(),
                        dependency
                            .manifest
                            .version
                            .clone()
                            .unwrap_or_else(|| "0.0.0".to_string()),
                    );
                }
            }
        }
        lockfile.insert(LockedPackage {
            name,
            version,
            source,
            integrity,
            dependencies,
        });
    }

    Ok(SolvedLockfile { lockfile, warnings })
}

fn read_manifest_checked(fs: &dyn PackageFs, path: &Path) -> Result<PackageManifest, String> {
    let path_string = path_to_string(path);
    let text = fs
        .read_text(&path_string)
        .ok_or_else(|| format!("failed to read {}: file not found", path.display()))?;
    PackageManifest::parse_json(&text).map_err(|errors| {
        let details = errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        format!("invalid manifest {}: {details}", path.display())
    })
}

fn discover_path_dependencies(graph: &mut PackageGraph, fs: &dyn PackageFs) -> Result<(), String> {
    let scope_roots = package_scope_roots(graph);
    let mut visited: BTreeSet<String> = graph.packages.keys().cloned().collect();
    let mut queue: VecDeque<String> = graph.packages.keys().cloned().collect();
    while let Some(root) = queue.pop_front() {
        let Some(context) = graph.packages.get(&root).cloned() else {
            continue;
        };
        let mut specs: Vec<(&String, &DependencySpec)> =
            context.manifest.dependencies.iter().collect();
        if scope_roots.contains(&root) {
            specs.extend(context.manifest.dev_dependencies.iter());
        }
        for (dependency_name, spec) in specs {
            let DependencySpec::Path { path } = spec else {
                continue;
            };
            let target = normalize_path(&root, path);
            if !visited.insert(target.clone()) {
                continue;
            }
            let manifest_path = PathBuf::from(&target).join("tsp.json");
            let manifest = read_manifest_checked(fs, &manifest_path).map_err(|message| {
                format!(
                    "cannot resolve path dependency `{dependency_name}` declared by `{root}`: {message}"
                )
            })?;
            if manifest.name.as_deref() != Some(dependency_name.as_str()) {
                return Err(format!(
                    "path dependency `{dependency_name}` declared by `{}` resolves to `{target}`, whose package name is `{}`",
                    join_path(&root, "tsp.json"),
                    manifest.name.as_deref().unwrap_or("<none>")
                ));
            }
            insert_package(graph, &target, manifest);
            queue.push_back(target);
        }
    }
    Ok(())
}

fn load_locked_paths(
    graph: &mut PackageGraph,
    lock_root: &Path,
    lock_root_string: &str,
) -> Result<(), String> {
    let lock_path = lock_root.join("tsp.lock");
    let Ok(text) = std::fs::read_to_string(&lock_path) else {
        return Ok(());
    };
    let Ok(existing) = Lockfile::parse_json(&text) else {
        return Ok(());
    };
    let workspace_base = graph
        .workspace_root
        .clone()
        .unwrap_or_else(|| lock_root_string.to_string());
    for package in existing.packages.values() {
        let directory = match &package.source {
            LockedSource::Path { path } => normalize_path(lock_root_string, path),
            LockedSource::Workspace { path } => normalize_path(&workspace_base, path),
            LockedSource::Registry => continue,
            LockedSource::Git { git, rev } => path_to_string(&git_cache_path(git, rev)),
        };
        if graph.packages.contains_key(&directory) {
            continue;
        }
        let manifest_path = PathBuf::from(&directory).join("tsp.json");
        if let Ok(manifest) = read_manifest_checked(&DiskPackageFs::new(), &manifest_path) {
            insert_package(graph, &directory, manifest);
        }
    }
    Ok(())
}

fn load_cache_candidates(graph: &mut PackageGraph, fs: &dyn PackageFs) -> Result<(), String> {
    let needs_cache = graph
        .packages
        .values()
        .any(|package| has_remote_dependencies(&package.manifest));
    if !needs_cache {
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(global_cache_dir()) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let directory = entry.path();
        if !directory.is_dir() {
            continue;
        }
        let manifest_path = directory.join("tsp.json");
        let Ok(manifest) = read_manifest_checked(fs, &manifest_path) else {
            continue;
        };
        if manifest.name.is_none() || manifest.version.is_none() {
            continue;
        }
        let root = path_to_string(&directory);
        if graph.packages.contains_key(&root) {
            continue;
        }
        insert_package(graph, &root, manifest);
    }
    Ok(())
}

fn load_local_git_packages(
    graph: &mut PackageGraph,
    fs: &dyn PackageFs,
    lock_root: &str,
) -> BTreeMap<String, String> {
    let mut revisions = BTreeMap::new();
    let mut attempted = BTreeSet::new();
    loop {
        let scope_roots = package_scope_roots(graph);
        let mut requests = Vec::new();
        for (root, package) in &graph.packages {
            let mut dependencies: Vec<(&String, &DependencySpec)> =
                package.manifest.dependencies.iter().collect();
            if scope_roots.contains(root) {
                dependencies.extend(package.manifest.dev_dependencies.iter());
            }
            for (name, dependency) in dependencies {
                let DependencySpec::Git {
                    git,
                    rev,
                    tag,
                    branch,
                } = dependency
                else {
                    continue;
                };
                let reference = rev
                    .clone()
                    .or_else(|| tag.clone())
                    .or_else(|| branch.as_ref().map(|branch| format!("origin/{branch}")))
                    .unwrap_or_else(|| "HEAD".to_string());
                requests.push((root.clone(), name.clone(), git.clone(), reference));
            }
        }

        let mut added = false;
        for (requester, dependency_name, git, reference) in requests {
            let base = if requester == lock_root {
                lock_root
            } else {
                requester.as_str()
            };
            if !attempted.insert((base.to_string(), git.clone(), reference.clone())) {
                continue;
            }
            let Some(clone_source) = resolve_local_git_source(base, &git) else {
                continue;
            };
            let Ok((directory, revision)) = materialize_local_git(&clone_source, &git, &reference)
            else {
                continue;
            };
            let root = path_to_string(&directory);
            let manifest_path = directory.join("tsp.json");
            let manifest = match read_manifest_checked(fs, &manifest_path) {
                Ok(manifest) => manifest,
                Err(_) => continue,
            };
            if manifest.name.as_deref() != Some(dependency_name.as_str()) {
                continue;
            }
            if !graph.packages.contains_key(&root) {
                insert_package(graph, &root, manifest);
                added = true;
            }
            revisions.insert(root, revision);
        }
        if !added {
            break;
        }
    }
    revisions
}

fn resolve_local_git_source(package_root: &str, git: &str) -> Option<String> {
    if git.starts_with("file://") {
        return Some(git.to_string());
    }
    let candidate = Path::new(git);
    let candidate = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        PathBuf::from(package_root).join(candidate)
    };
    let candidate = normalize_lexical_path(&candidate);
    candidate.is_dir().then(|| path_to_string(&candidate))
}

fn materialize_local_git(
    clone_source: &str,
    lock_git: &str,
    reference: &str,
) -> Result<(PathBuf, String), String> {
    let cache = global_cache_dir();
    std::fs::create_dir_all(&cache)
        .map_err(|error| format!("failed to create {}: {error}", cache.display()))?;
    let nonce = std::process::id();
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = cache.join(format!(".git-checkout-{nonce}-{timestamp}"));

    let result = (|| {
        let clone = std::process::Command::new("git")
            .arg("clone")
            .arg("--quiet")
            .arg("--no-checkout")
            .arg(clone_source)
            .arg(&temporary)
            .output()
            .map_err(|error| format!("failed to run git clone: {error}"))?;
        if !clone.status.success() {
            return Err(format!(
                "git clone failed: {}",
                String::from_utf8_lossy(&clone.stderr).trim()
            ));
        }

        let resolve = std::process::Command::new("git")
            .arg("-C")
            .arg(&temporary)
            .arg("rev-parse")
            .arg(reference)
            .output()
            .map_err(|error| format!("failed to run git rev-parse: {error}"))?;
        if !resolve.status.success() {
            return Err(format!(
                "git revision `{reference}` was not found: {}",
                String::from_utf8_lossy(&resolve.stderr).trim()
            ));
        }
        let revision = String::from_utf8_lossy(&resolve.stdout).trim().to_string();

        let checkout = std::process::Command::new("git")
            .arg("-C")
            .arg(&temporary)
            .arg("checkout")
            .arg("--quiet")
            .arg("--detach")
            .arg(&revision)
            .output()
            .map_err(|error| format!("failed to run git checkout: {error}"))?;
        if !checkout.status.success() {
            return Err(format!(
                "git checkout failed: {}",
                String::from_utf8_lossy(&checkout.stderr).trim()
            ));
        }

        std::fs::remove_dir_all(temporary.join(".git"))
            .map_err(|error| format!("failed to finalize git checkout: {error}"))?;
        let destination = git_cache_path(lock_git, &revision);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
        }
        if destination.join("tsp.json").is_file() {
            let _ = std::fs::remove_dir_all(&temporary);
        } else {
            std::fs::rename(&temporary, &destination).map_err(|error| {
                format!(
                    "failed to store git checkout at {}: {error}",
                    destination.display()
                )
            })?;
        }
        Ok((destination, revision))
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&temporary);
    }
    result
}

fn has_remote_dependencies(manifest: &PackageManifest) -> bool {
    manifest
        .dependencies
        .values()
        .chain(manifest.dev_dependencies.values())
        .any(|spec| {
            matches!(
                spec,
                DependencySpec::Registry(_) | DependencySpec::Git { .. }
            )
        })
}

fn dependency_source(
    graph: &PackageGraph,
    requester: &str,
    dependency_name: &str,
    target: &str,
    git_revisions: &BTreeMap<String, String>,
) -> LockedSourceKind {
    let spec = graph.packages.get(requester).and_then(|context| {
        context
            .manifest
            .dependencies
            .get(dependency_name)
            .or_else(|| context.manifest.dev_dependencies.get(dependency_name))
    });
    let workspace_target = graph.workspace_members.contains(target);
    match spec {
        Some(DependencySpec::Path { .. }) => LockedSourceKind::Path,
        Some(DependencySpec::Workspace) => LockedSourceKind::Workspace,
        Some(DependencySpec::Git { git, rev, .. }) => LockedSourceKind::Git {
            git: git.clone(),
            rev: git_revisions
                .get(target)
                .cloned()
                .or_else(|| rev.clone())
                .unwrap_or_else(|| "HEAD".to_string()),
        },
        Some(DependencySpec::Registry(_)) | None if workspace_target => LockedSourceKind::Workspace,
        Some(DependencySpec::Registry(_)) | None => LockedSourceKind::Registry,
    }
}
