//! Semantic snapshot records and dependency metadata.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use tsp_macro::ExpandedModel;
use tsp_sema::SemanticModel;

use crate::handlers::ast_index::ModuleIndex;
use crate::handlers::semantic_position::QuotePreview;

/// A cached semantic model together with the module paths it depends on.
pub(super) struct CachedModel {
    pub(super) model: SemanticModel,
    pub(super) deps: HashSet<String>,
}

/// A cached expanded model together with its module dependency closure.
pub(super) struct CachedExpanded {
    pub(super) expanded: Option<ExpandedModel>,
    pub(super) quote_preview: OnceLock<Option<QuotePreview>>,
    pub(super) deps: HashSet<String>,
}

/// White-box cache statistics used by focused workspace tests.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub models: usize,
    pub target_models: usize,
    pub expanded: usize,
    pub index_caches: usize,
    pub index_files: usize,
}

pub(super) fn model_dependencies(
    model: &SemanticModel,
    stdlib_dir: Option<&Path>,
) -> HashSet<String> {
    let mut dependencies: HashSet<String> = model
        .modules()
        .iter()
        .map(|module| module.path.clone())
        .collect();
    for module in model.modules().iter() {
        if module.is_stdlib {
            if let Some(dir) = stdlib_dir {
                dependencies.insert(dir.join(&module.path).to_string_lossy().replace('\\', "/"));
            }
            continue;
        }
        let index = ModuleIndex::build(&module.ast);
        for (raw, _) in &index.module_specifiers {
            dependencies.extend(tsp_sema::module_graph::relative_import_candidates(
                &module.path,
                raw,
            ));
        }
    }
    let package_graph = &model.modules().package_graph;
    if let Some(root) = &package_graph.workspace_root {
        dependencies.insert(manifest_path(root));
    }
    if let Some(root) = &package_graph.entry_package {
        dependencies.insert(manifest_path(root));
    }
    for root in package_graph.packages.keys() {
        dependencies.insert(manifest_path(root));
    }
    dependencies
}

fn manifest_path(root: &str) -> String {
    if root.is_empty() {
        "tsp.json".to_string()
    } else if root.ends_with('/') {
        format!("{root}tsp.json")
    } else {
        format!("{root}/tsp.json")
    }
}
