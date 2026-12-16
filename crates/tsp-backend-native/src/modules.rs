//! Multi-file relative module discovery and topological ordering for the native backend.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use tsp::ast;
use tsp::{Diagnostic, Span};

/// One expanded TSP module participating in a native build, along with its
/// resolved relative dependencies.
#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub id: usize,
    pub path: PathBuf,
    pub source_file: ast::SourceFile,
    /// Maps each relative import/re-export specifier in this module to the
    /// loaded dependency's `id`.
    pub resolved_imports: BTreeMap<String, usize>,
}

/// Returns true if `source_file` contains any runtime (non-type-only) relative
/// `import` or `export ... from` declarations.
pub fn has_relative_runtime_imports(source_file: &ast::SourceFile) -> bool {
    !collect_relative_specifiers(source_file).is_empty()
}

/// Loads `entry_file` and all transitively imported/re-exported relative
/// modules from disk, returning them in topological order (dependencies before
/// importers, with the entry module last).
pub fn load_module_graph(
    entry_path: &Path,
    entry_file: ast::SourceFile,
) -> Result<Vec<LoadedModule>, Vec<Diagnostic>> {
    let mut loader = ModuleLoader::default();
    let norm_entry = canonical_or_normalise(entry_path);
    loader.visit(norm_entry, Some(entry_file))?;
    Ok(loader.ordered)
}

#[derive(Default)]
struct ModuleLoader {
    path_to_id: BTreeMap<PathBuf, usize>,
    visiting: BTreeSet<PathBuf>,
    ordered: Vec<LoadedModule>,
    next_id: usize,
}

impl ModuleLoader {
    fn visit(
        &mut self,
        path: PathBuf,
        preloaded: Option<ast::SourceFile>,
    ) -> Result<usize, Vec<Diagnostic>> {
        if let Some(&existing) = self.path_to_id.get(&path) {
            return Ok(existing);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.path_to_id.insert(path.clone(), id);
        self.visiting.insert(path.clone());

        let source_file = match preloaded {
            Some(sf) => sf,
            None => tsp::expand_path(&path)?,
        };

        let specs = collect_relative_specifiers(&source_file);
        let mut resolved_imports = BTreeMap::new();
        for (specifier, span) in specs {
            let dep_path = resolve_relative_module(&path, &specifier, span)?;
            let dep_id = if let Some(&existing) = self.path_to_id.get(&dep_path) {
                existing
            } else if self.visiting.contains(&dep_path) {
                self.path_to_id[&dep_path]
            } else {
                self.visit(dep_path, None)?
            };
            resolved_imports.insert(specifier, dep_id);
        }

        self.visiting.remove(&path);
        self.ordered.push(LoadedModule {
            id,
            path,
            source_file,
            resolved_imports,
        });
        Ok(id)
    }
}

fn collect_relative_specifiers(source_file: &ast::SourceFile) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for stmt in &source_file.statements {
        match &stmt.kind {
            ast::StatementKind::Import(import) => {
                if import.is_type_only {
                    continue;
                }
                if import.default_import.is_none()
                    && import.namespace_import.is_none()
                    && !import.named_imports.is_empty()
                    && import.named_imports.iter().all(|s| s.is_type_only)
                {
                    continue;
                }
                let spec = &import.source.value;
                if is_relative_specifier(spec) && seen.insert(spec.clone()) {
                    out.push((spec.clone(), import.source.span));
                }
            }
            ast::StatementKind::Export(export) => match &export.kind {
                ast::ExportKind::Named {
                    is_type_only: false,
                    specifiers,
                    source: Some(src),
                } => {
                    if !specifiers.is_empty() && specifiers.iter().all(|s| s.is_type_only) {
                        continue;
                    }
                    if is_relative_specifier(&src.value) && seen.insert(src.value.clone()) {
                        out.push((src.value.clone(), src.span));
                    }
                }
                ast::ExportKind::All {
                    is_type_only: false,
                    source: src,
                    ..
                } if is_relative_specifier(&src.value) && seen.insert(src.value.clone()) => {
                    out.push((src.value.clone(), src.span));
                }
                _ => {}
            },
            _ => {}
        }
    }
    out
}

pub fn is_relative_specifier(spec: &str) -> bool {
    spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == ".."
}

fn resolve_relative_module(
    from_file: &Path,
    specifier: &str,
    span: Span,
) -> Result<PathBuf, Vec<Diagnostic>> {
    let dir = from_file.parent().unwrap_or_else(|| Path::new("."));
    let base = normalise_path(&dir.join(specifier));

    let mut candidates = Vec::with_capacity(3);
    if base.extension().is_some() {
        candidates.push(base.clone());
    }
    let mut with_tsp = base.as_os_str().to_os_string();
    with_tsp.push(".tsp");
    candidates.push(PathBuf::from(with_tsp));
    candidates.push(base.join("index.tsp"));
    if base.extension().is_none() {
        candidates.push(base);
    }

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(canonical_or_normalise(&candidate));
        }
    }

    Err(vec![Diagnostic::error_with_code(
        span,
        "project-load",
        format!(
            "无法解析相对模块导入 `{specifier}`（位于 `{}`）",
            from_file.display()
        ),
    )])
}

fn canonical_or_normalise(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| normalise_path(path))
}

fn normalise_path(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => output.push(prefix.as_os_str()),
            Component::RootDir => output.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            Component::Normal(part) => output.push(part),
        }
    }
    output
}
