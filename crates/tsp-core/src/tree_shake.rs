//! Stage 2 unified mid-end tree shaking pass.
//!
//! The pass runs after macro expansion and name/type resolution and before any
//! backend code generation. It is deliberately conservative: anything that may
//! have an observable side effect or may trigger a Trap is retained.

use crate::ast::*;
use crate::ast_helpers::{binding_pattern_names, module_export_name};
use crate::span::Span;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeShakeRoots {
    /// Keep the entry module's public exports and top-level side effects
    /// (suitable for JS ESM module outputs).
    EntryExportsAndSideEffects,
    /// Keep only the entry module's top-level side effects (suitable for
    /// standalone executables such as Native binaries).
    EntrySideEffectsOnly,
}

/// Tree-shake a single macro-expanded source file.
pub fn tree_shake_file(source_file: &SourceFile, roots: TreeShakeRoots) -> SourceFile {
    let path = PathBuf::from("<tree-shake-file>");
    let mut modules = BTreeMap::new();
    modules.insert(path.clone(), source_file.clone());
    let shaken = shake_project(&path, &modules, roots);
    shaken
        .get(&path)
        .cloned()
        .unwrap_or_else(|| source_file.clone())
}

/// Tree-shake a multi-file module graph.
///
/// `entry` is the entry module path and `modules` maps module paths to their
/// macro-expanded `SourceFile`s. Pure modules that are completely unreachable
/// are removed from the returned map.
pub fn tree_shake_project(
    entry: &Path,
    modules: &BTreeMap<PathBuf, SourceFile>,
    roots: TreeShakeRoots,
) -> BTreeMap<PathBuf, SourceFile> {
    shake_project(entry, modules, roots)
}

mod activity;
mod model;
mod output;
mod purity;
mod resolver;
mod scanner;

use activity::*;
use model::*;
use output::*;
use purity::*;
use resolver::*;
use scanner::*;
