//! `tsp.json` manifest parsing, validation, and serialization.

mod parse;
mod serialize;
mod types;

pub use parse::{
    build_entry_list, collect_manifest_entries, default_package_segment, entry_stem,
    is_valid_package_name, read_manifest, resolve_build_targets, validate_package_name,
};
pub use serialize::{write_initial_manifest, write_manifest};
pub use types::{
    BuildConfig, BuildEntry, BuildTarget, DependencySpec, ExportEntry, ManifestError,
    PackageManifest, WorkspaceConfig,
};

#[cfg(test)]
mod tests;
