//! Workspace discovery, package graph construction, version convergence, and
//! the deterministic four-step module resolution rules from `language-design.md`
//! section 1.19.4.
//!
//! The resolver is layered on top of [`PackageFs`](crate::fs::PackageFs) rather than the real
//! filesystem, so every rule—workspace member expansion, `exports`
//! encapsulation, ghost-dependency rejection, multi-version convergence—can be
//! exercised with an in-memory filesystem.

mod graph;
mod lock_solver;
mod workspace;

pub use graph::{
    analyze_packages, module_file_candidates, module_key, relative_path_candidates, PackageContext,
    PackageError, PackageGraph, PackageIdentity, PackageName, ResolvedSpecifier,
};
pub use lock_solver::{solve_lockfile, solve_lockfile_with_warnings, SolvedLockfile};
pub use workspace::{
    expand_file_pattern, expand_workspace_members, find_nearest_manifest, find_workspace_root,
};

#[cfg(test)]
mod tests;
