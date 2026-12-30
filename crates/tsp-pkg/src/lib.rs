//! TSP package-management foundation.
//!
//! This crate owns package manifests, SemVer ranges, lockfiles, workspace
//! discovery, dependency resolution, and the filesystem abstraction used by
//! those operations. It deliberately has no dependency on any compiler
//! frontend crate.

pub mod fs;
pub mod lockfile;
pub mod manifest;
pub mod resolver;
pub mod semver;

pub use fs::{
    absolute_path, canonicalize_path, directory_of, is_relative_specifier,
    normalize_dependency_path, normalize_lexical_path, normalize_path, path_to_string,
    relative_posix_path, DiskPackageFs, MemoryPackageFs, PackageFs,
};
pub use lockfile::{
    cached_package_path, compute_dir_integrity, git_cache_path, global_cache_dir, package_key,
    sha256, sha256_hex, split_package_key, LockedPackage, LockedSource, Lockfile, LockfileError,
};
pub use manifest::{
    build_entry_list, collect_manifest_entries, default_package_segment, entry_stem,
    is_valid_package_name, read_manifest, resolve_build_targets, validate_package_name,
    write_initial_manifest, write_manifest, BuildConfig, BuildEntry, BuildTarget, DependencySpec,
    ExportEntry, ManifestError, PackageManifest, WorkspaceConfig,
};
pub use resolver::{
    analyze_packages, expand_file_pattern, expand_workspace_members, find_nearest_manifest,
    find_workspace_root, module_file_candidates, module_key, relative_path_candidates,
    solve_lockfile, solve_lockfile_with_warnings, PackageContext, PackageError, PackageGraph,
    PackageIdentity, PackageName, ResolvedSpecifier, SolvedLockfile,
};
pub use semver::{is_same_major_compatible, SemVerError, Version, VersionReq};
