//! Export candidates from already analyzed dependency and open-document modules.
//!
//! Unopened disk modules are handled separately by the lightweight workspace
//! index; this module only reuses semantic models that the current request
//! already has a reason to hold.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use tsp_sema::SemanticModel;

use crate::workspace::Workspace;

/// Per-name export flags: `(has_value, has_type)`.
pub(crate) type ExportFlags = HashMap<String, (bool, bool)>;

pub(crate) struct WorkspaceCandidate {
    pub(crate) path: String,
    pub(crate) exports: ExportFlags,
}

/// Collects matching exports from dependency closure modules and other open
/// documents without analyzing any unopened disk module.
pub(crate) fn semantic_workspace_candidates<F>(
    workspace: &mut Workspace,
    current_uri: &str,
    current_path: &str,
    matches: F,
) -> Vec<WorkspaceCandidate>
where
    F: Fn(&str) -> bool,
{
    let mut candidates = Vec::new();
    let mut seen_paths = HashSet::new();

    let dependency_exports: Vec<(String, ExportFlags)> = workspace
        .analysis(current_uri)
        .map(|model| dependency_exports(model, current_path))
        .unwrap_or_default();
    push_candidates(
        &mut candidates,
        &mut seen_paths,
        dependency_exports,
        &matches,
    );

    let open_docs: Vec<(String, String)> = workspace
        .open_uris()
        .into_iter()
        .filter(|uri| uri != current_uri)
        .filter_map(|uri| {
            let path = workspace.path(&uri).map(str::to_string)?;
            (path != current_path && !paths_under_stdlib(workspace, &path)).then_some((uri, path))
        })
        .collect();
    for (uri, path) in open_docs {
        if seen_paths.contains(&path) {
            continue;
        }
        let exports = workspace
            .analysis(&uri)
            .and_then(|model| entry_export_flags(model, &path));
        if let Some(exports) = exports {
            push_candidate(&mut candidates, &mut seen_paths, path, exports, &matches);
        }
    }

    candidates
}

fn dependency_exports(model: &SemanticModel, current_path: &str) -> Vec<(String, ExportFlags)> {
    model
        .modules()
        .iter()
        .filter(|module| !module.is_stdlib && module.path != current_path)
        .filter_map(|module| {
            let exports = model.symbols().module_exports(module.id)?;
            Some((module.path.clone(), export_flags(&exports.named)))
        })
        .collect()
}

fn push_candidates<F>(
    candidates: &mut Vec<WorkspaceCandidate>,
    seen_paths: &mut HashSet<String>,
    entries: impl IntoIterator<Item = (String, ExportFlags)>,
    matches: &F,
) where
    F: Fn(&str) -> bool,
{
    for (path, exports) in entries {
        push_candidate(candidates, seen_paths, path, exports, matches);
    }
}

fn push_candidate<F>(
    candidates: &mut Vec<WorkspaceCandidate>,
    seen_paths: &mut HashSet<String>,
    path: String,
    exports: ExportFlags,
    matches: &F,
) where
    F: Fn(&str) -> bool,
{
    let exports: ExportFlags = exports
        .into_iter()
        .filter(|(name, _)| matches(name))
        .collect();
    if exports.is_empty() || !seen_paths.insert(path.clone()) {
        return;
    }
    candidates.push(WorkspaceCandidate { path, exports });
}

fn entry_export_flags(model: &SemanticModel, path: &str) -> Option<ExportFlags> {
    let module = model.modules().module(model.modules().entry);
    if module.is_stdlib || module.path != path {
        return None;
    }
    let exports = model.symbols().module_exports(module.id)?;
    Some(export_flags(&exports.named))
}

fn paths_under_stdlib(workspace: &Workspace, path: &str) -> bool {
    workspace
        .stdlib_dir()
        .is_some_and(|dir| Path::new(path).starts_with(dir))
}

fn export_flags(named: &HashMap<String, tsp_sema::ExportTarget>) -> ExportFlags {
    named
        .iter()
        .map(|(name, target)| (name.clone(), (target.value.is_some(), target.ty.is_some())))
        .collect()
}
