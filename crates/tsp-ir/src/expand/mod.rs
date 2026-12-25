//! Compile-time macro expansion fixed-point engine.
//!
//! This module discovers user macro annotations, evaluates the macro bodies
//! through the unified evaluator, rewrites module sources, and re-runs semantic
//! analysis until no macro invocation remains or a depth limit is reached.

use std::collections::HashMap;

use tsp_diagnostics::{Diagnostic, Severity};
use tsp_sema::{CompilationTarget, MemoryFs, ModuleSource, SemanticModel, SymbolKind};

use self::rewrite::{collect_invocations, evaluate_invocations, SourceEdit};

mod ast_bridge;
mod rewrite;

pub use ast_bridge::render_macro_result;

/// Maximum number of rewrite iterations before macro recursion is rejected.
pub const MAX_MACRO_EXPANSION_DEPTH: usize = 32;

/// Result of running compile-time macro expansion on a semantic model.
pub struct ExpandedModel {
    /// Final semantic model after every macro rewrite has been re-analyzed.
    pub model: SemanticModel,
    /// Diagnostics produced by macro evaluation and expansion itself.
    pub diagnostics: Vec<Diagnostic>,
}

impl ExpandedModel {
    /// Returns whether expansion or the final semantic model has any error.
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
            || self.model.has_errors()
    }

    /// Combines expansion diagnostics with the final model diagnostics.
    pub fn all_diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = self.diagnostics.clone();
        diagnostics.extend(self.model.diagnostics());
        diagnostics
    }
}

/// Fast O(symbols) check for any non-standard-library macro declaration.
///
/// When this returns `false`, callers can skip expansion with zero work.
pub fn has_user_macros(model: &SemanticModel) -> bool {
    model.symbols().iter_symbols().any(|symbol| {
        symbol.kind == SymbolKind::Macro && !model.modules().module(symbol.module).is_stdlib
    })
}

/// Expands every user macro in `model` to a fixed point.
pub fn expand_model(model: &SemanticModel) -> ExpandedModel {
    if !has_user_macros(model) {
        return ExpandedModel {
            model: model.clone(),
            diagnostics: Vec::new(),
        };
    }

    let target = model.modules().target;
    let entry = model.modules().module(model.modules().entry).path.clone();
    let mut current = model.clone();
    let mut diagnostics = Vec::new();

    for _ in 0..MAX_MACRO_EXPANSION_DEPTH {
        let invocations = collect_invocations(&current);
        if invocations.is_empty() {
            return ExpandedModel {
                model: current,
                diagnostics,
            };
        }

        let edits = evaluate_invocations(&current, invocations, &mut diagnostics);
        if edits.is_empty() {
            diagnostics.push(Diagnostic::error(
                "macro expansion produced no source edits",
            ));
            return ExpandedModel {
                model: current,
                diagnostics,
            };
        }

        let mut files = module_texts(&current);
        if let Err(message) = apply_edits(&mut files, &edits) {
            diagnostics.push(Diagnostic::error(message).with_code("E5003"));
            return ExpandedModel {
                model: current,
                diagnostics,
            };
        }

        let mut fs = MemoryFs::new();
        for (path, text) in files {
            fs.add(path, text);
        }
        current = SemanticModel::analyze_project_with_target(&entry, &fs, target);
    }

    if !collect_invocations(&current).is_empty() {
        diagnostics.push(
            Diagnostic::error(format!(
                "macro expansion exceeded maximum recursion depth ({MAX_MACRO_EXPANSION_DEPTH})"
            ))
            .with_code("E5001"),
        );
    }

    ExpandedModel {
        model: current,
        diagnostics,
    }
}

/// Analyzes one entry source and expands its user macros for `target`.
///
/// The entry path is served from memory while relative imports resolve from
/// disk, allowing both standalone in-memory sources and cross-module projects.
pub fn expand_file_with_target(
    path: &str,
    source: &str,
    target: CompilationTarget,
) -> ExpandedModel {
    let fs = EntryOverlay {
        entry_path: path,
        entry_source: source,
    };
    let model = SemanticModel::analyze_project_with_target(path, &fs, target);
    expand_model(&model)
}

struct EntryOverlay<'a> {
    entry_path: &'a str,
    entry_source: &'a str,
}

impl ModuleSource for EntryOverlay<'_> {
    fn read_module(&self, path: &str) -> Option<String> {
        if path == self.entry_path {
            Some(self.entry_source.to_string())
        } else {
            std::fs::read_to_string(path).ok()
        }
    }
}

fn module_texts(model: &SemanticModel) -> HashMap<String, String> {
    let mut files = HashMap::new();
    for module in model.modules().iter() {
        if module.is_stdlib || files.contains_key(&module.path) {
            continue;
        }
        let text = model.sources().get(module.source_id).text().to_string();
        files.insert(module.path.clone(), text);
    }
    files
}

fn apply_edits(files: &mut HashMap<String, String>, edits: &[SourceEdit]) -> Result<(), String> {
    let mut grouped: HashMap<&str, Vec<&SourceEdit>> = HashMap::new();
    for edit in edits {
        grouped.entry(edit.path.as_str()).or_default().push(edit);
    }

    for (path, mut path_edits) in grouped {
        let text = files
            .get_mut(path)
            .ok_or_else(|| format!("cannot rewrite unknown module `{path}`"))?;
        path_edits.sort_by_key(|edit| (edit.start, edit.end));

        let mut previous_end = 0u32;
        for edit in &path_edits {
            if edit.start > edit.end {
                return Err(format!("invalid macro rewrite range in `{path}`"));
            }
            if edit.end as usize > text.len() || edit.start < previous_end {
                return Err(format!("overlapping macro rewrites in module `{path}`"));
            }
            if !text.is_char_boundary(edit.start as usize)
                || !text.is_char_boundary(edit.end as usize)
            {
                return Err(format!("macro rewrite split a UTF-8 character in `{path}`"));
            }
            previous_end = edit.end;
        }

        for edit in path_edits.into_iter().rev() {
            text.replace_range(edit.start as usize..edit.end as usize, &edit.replacement);
        }
    }
    Ok(())
}
