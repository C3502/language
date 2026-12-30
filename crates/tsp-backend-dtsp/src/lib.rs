//! Declaration (`.d.tsp`) generation from implementation modules.
//!
//! The generated files contain only the public type and callable surface of a
//! `.tsp` module. Every declaration whose implementation must survive into
//! Layer 2 receives an explicit `@Implementation` link back to its source
//! module. Package-internal modules are mirrored next to the entry declaration
//! so re-exports never expose paths into the package's implementation tree.

mod emit;
mod paths;
mod render;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use tsp_sema::{ModuleId, SemanticModel};

use crate::emit::{emit_module_declaration, relative_module_specifiers};
use crate::paths::{mirror_module_output_path, path_to_posix};

/// One generated declaration file and its output location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmittedDeclarationFile {
    pub output_path: PathBuf,
    pub content: String,
}

/// Emits a single `.d.tsp` declaration file for `module_id`.
///
/// Relative import specifiers and every `@Implementation` link are rebased so
/// that the result is valid at `output_dtsp_path`, independently of where the
/// source module lives relative to the output directory.
pub fn emit_declaration_file(
    model: &SemanticModel,
    module_id: ModuleId,
    output_dtsp_path: &Path,
) -> Result<String, String> {
    emit_module_declaration(model, module_id, output_dtsp_path, None)
}

/// Convenience wrapper that generates the declaration file for the entry
/// module of `model`.
pub fn emit_entry_declaration_file(
    model: &SemanticModel,
    output_dtsp_path: &Path,
) -> Result<String, String> {
    emit_declaration_file(model, model.modules().entry, output_dtsp_path)
}

/// Emits a declaration graph for `entry_module` and every package-internal
/// `.tsp` module reachable through static imports and re-exports.
///
/// The entry declaration is returned first. Internal import and re-export
/// specifiers are rewritten to the mirrored declaration paths, while
/// `@Implementation` annotations continue to point at the original `.tsp`
/// implementation modules.
pub fn emit_declaration_graph(
    model: &SemanticModel,
    entry_module: ModuleId,
    entry_output_dtsp_path: &Path,
) -> Result<Vec<EmittedDeclarationFile>, String> {
    let entry = model.modules().module(entry_module);
    if entry.is_declaration_file {
        return Err(format!(
            "cannot generate a declaration file from declaration module `{}`",
            entry.path
        ));
    }
    if entry.is_stdlib {
        return Err("cannot generate a declaration file from a standard-library module".to_owned());
    }

    let module_ids = collect_package_modules(model, entry_module)?;
    let entry_source_dir = source_parent(&entry.path);
    let mut outputs = HashMap::with_capacity(module_ids.len());
    outputs.insert(entry_module, entry_output_dtsp_path.to_path_buf());
    for &module_id in module_ids.iter().skip(1) {
        let module = model.modules().module(module_id);
        let output =
            mirror_module_output_path(entry_output_dtsp_path, &entry_source_dir, &module.path)?;
        outputs.insert(module_id, output);
    }

    let mut files = Vec::with_capacity(module_ids.len());
    for module_id in module_ids {
        let output_path = outputs
            .get(&module_id)
            .cloned()
            .expect("every discovered module has an output path");
        let content = emit_module_declaration(model, module_id, &output_path, Some(&outputs))?;
        files.push(EmittedDeclarationFile {
            output_path,
            content,
        });
    }
    Ok(files)
}

fn collect_package_modules(
    model: &SemanticModel,
    entry_module: ModuleId,
) -> Result<Vec<ModuleId>, String> {
    let entry = model.modules().module(entry_module);
    let entry_package_root = package_root(model, &entry.path);
    let mut visited = HashSet::from([entry_module]);
    let mut order = vec![entry_module];
    let mut queue = VecDeque::from([entry_module]);

    while let Some(module_id) = queue.pop_front() {
        let module = model.modules().module(module_id);
        for specifier in relative_module_specifiers(&module.ast) {
            if entry_package_root.is_none()
                && !(specifier.starts_with("./") || specifier.starts_with("../"))
            {
                continue;
            }
            let Some(target_id) = model.modules().resolve_specifier(module_id, &specifier) else {
                continue;
            };
            if !should_emit_module(model, target_id, entry_package_root.as_deref()) {
                continue;
            }
            if visited.insert(target_id) {
                order.push(target_id);
                queue.push_back(target_id);
            }
        }
    }
    Ok(order)
}

fn should_emit_module(
    model: &SemanticModel,
    module_id: ModuleId,
    entry_package_root: Option<&str>,
) -> bool {
    let module = model.modules().module(module_id);
    if module.is_declaration_file || module.is_stdlib {
        return false;
    }
    package_root(model, &module.path).as_deref() == entry_package_root
}

fn package_root(model: &SemanticModel, path: &str) -> Option<String> {
    model
        .modules()
        .package_graph
        .package_for_path(path)
        .map(|package| package.root.clone())
}

fn source_parent(path: &str) -> String {
    let path = path_to_posix(Path::new(path));
    let parent = Path::new(&path).parent().unwrap_or_else(|| Path::new(""));
    path_to_posix(parent)
}
