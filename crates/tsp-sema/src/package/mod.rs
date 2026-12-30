//! Compatibility bridge between semantic-analysis module sources and the
//! package-management crate.

pub use tsp_pkg::*;

use crate::module_graph::ModuleSource;

/// Adapts a semantic [`ModuleSource`] to the package layer's [`PackageFs`].
pub struct ModuleSourcePackageFs<'a>(&'a dyn ModuleSource);

impl PackageFs for ModuleSourcePackageFs<'_> {
    fn read_text(&self, path: &str) -> Option<String> {
        self.0.read_text(path)
    }

    fn list_dir(&self, dir: &str) -> Option<Vec<String>> {
        self.0.list_dir(dir)
    }
}

/// Analyzes package discovery and dependency resolution through a
/// [`ModuleSource`], preserving the semantic layer's historical API.
pub fn analyze_packages(entry: &str, fs: &dyn ModuleSource) -> PackageGraph {
    tsp_pkg::analyze_packages(entry, &ModuleSourcePackageFs(fs))
}

#[cfg(test)]
mod tests;
