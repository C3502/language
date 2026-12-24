//! Multi-file relative module discovery and topological ordering for the native backend.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use tsp::ast;
use tsp::ast_helpers::collect_binding_names;
use tsp::{Diagnostic, Span};

/// Whether an exported binding exists at runtime.
///
/// The specification (1.13.4 / 1.13.5) states that `macro` declarations
/// execute at compile time only and never reach the runtime, and that
/// importing a macro does not trigger a runtime module initialisation. The
/// same holds for `annotation`, `interface` and `type` declarations, which
/// are pure compile-time contracts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// A runtime value: function, class, enum, variable or namespace.
    Runtime,
    /// A compile-time-only declaration: `macro`, `annotation`, `interface`
    /// or `type`.
    CompileTime,
}

/// One expanded TSP module participating in a native build, along with its
/// resolved relative dependencies.
#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub id: usize,
    pub path: PathBuf,
    pub source_file: ast::SourceFile,
    /// Maps each relative import/re-export specifier in this module to the
    /// loaded dependency's `id`. Only runtime-relevant specifiers are listed:
    /// a specifier whose bindings are all compile-time-only declarations never
    /// requires the target module at runtime.
    pub resolved_imports: BTreeMap<String, usize>,
    /// Relative specifiers whose import bindings are all compile-time-only
    /// declarations in the target module. Such imports are erased instead of
    /// demanding a runtime binding from the target module.
    pub compile_time_imports: BTreeSet<String>,
}

/// Returns true if `source_file` contains any runtime (non-type-only) relative
/// `import` or `export ... from` declarations.
pub fn has_relative_runtime_imports(source_file: &ast::SourceFile) -> bool {
    !collect_relative_specifiers(source_file).is_empty()
}

/// Loads `entry_file` and all transitively imported/re-exported relative
/// modules from disk, returning them in topological order (dependencies before
/// importers, with the entry module last).
///
/// Modules that are only reachable through compile-time-only imports (for
/// example a module that solely exports macros) are dropped: importing them
/// must not trigger a runtime module initialisation.
pub fn load_module_graph(
    entry_path: &Path,
    entry_file: ast::SourceFile,
    target: tsp::CompilationTarget,
) -> Result<Vec<LoadedModule>, Vec<Diagnostic>> {
    let mut loader = ModuleLoader {
        target,
        expanded: None,
        ..ModuleLoader::default()
    };
    let norm_entry = canonical_or_normalise(entry_path);
    loader.visit(norm_entry, Some(entry_file))?;
    loader.finalize();
    Ok(loader.ordered)
}

/// Like [`load_module_graph`], but reuses module ASTs that the frontend check
/// pipeline already macro-expanded instead of parsing and expanding every
/// dependency again.
pub fn load_module_graph_from_expansion(
    entry_path: &Path,
    entry_file: ast::SourceFile,
    expanded: &tsp::ExpandedProject,
    target: tsp::CompilationTarget,
) -> Result<Vec<LoadedModule>, Vec<Diagnostic>> {
    let mut loader = ModuleLoader {
        target,
        expanded: Some(expanded),
        ..ModuleLoader::default()
    };
    let norm_entry = canonical_or_normalise(entry_path);
    loader.visit(norm_entry, Some(entry_file))?;
    loader.finalize();
    Ok(loader.ordered)
}

/// Runs the mid-end tree shaking pass over a loaded module graph.
///
/// The entry module is the last module in topological order. Only modules
/// retained by the pass are returned, preserving their original order and
/// metadata; completely unreachable pure modules are dropped so they never
/// reach MIR lowering or LLVM IR emission.
pub fn tree_shake_loaded_modules(modules: &[LoadedModule]) -> Vec<LoadedModule> {
    let Some(entry) = modules.last() else {
        return Vec::new();
    };
    let entry_path = entry.path.clone();
    let modules_map: BTreeMap<PathBuf, ast::SourceFile> = modules
        .iter()
        .map(|module| (module.path.clone(), module.source_file.clone()))
        .collect();
    let mut shaken = tsp::tree_shake_project(
        &entry_path,
        &modules_map,
        tsp::TreeShakeRoots::EntrySideEffectsOnly,
    );
    modules
        .iter()
        .filter_map(|module| {
            shaken.remove(&module.path).map(|source_file| LoadedModule {
                id: module.id,
                path: module.path.clone(),
                source_file,
                resolved_imports: module.resolved_imports.clone(),
                compile_time_imports: module.compile_time_imports.clone(),
            })
        })
        .collect()
}

#[derive(Default)]
struct ModuleLoader<'a> {
    target: tsp::CompilationTarget,
    expanded: Option<&'a tsp::ExpandedProject>,
    path_to_id: BTreeMap<PathBuf, usize>,
    visiting: BTreeSet<PathBuf>,
    ordered: Vec<LoadedModule>,
    next_id: usize,
    /// Every relative import edge discovered while loading, in discovery order.
    edges: Vec<ImportEdge>,
}

/// A relative import edge between two loaded modules.
struct ImportEdge {
    /// The importing module.
    module_id: usize,
    /// The raw specifier written in the import declaration.
    specifier: String,
    /// The imported module.
    dep_id: usize,
    /// The import declaration that produced this edge.
    import: ast::ImportDeclaration,
}

impl ModuleLoader<'_> {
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
            None => match self.expanded.and_then(|expanded| expanded.get(&path)) {
                Some(source_file) => source_file.clone(),
                None => tsp::expand_project_with_target(".", &path, self.target)?,
            },
        };

        let specs = collect_relative_specifiers(&source_file);
        let mut resolved_imports = BTreeMap::new();
        for spec in specs {
            let dep_path = resolve_relative_module(&path, &spec.specifier, spec.span)?;
            let dep_id = if let Some(&existing) = self.path_to_id.get(&dep_path) {
                existing
            } else if self.visiting.contains(&dep_path) {
                self.path_to_id[&dep_path]
            } else {
                self.visit(dep_path, None)?
            };
            resolved_imports.insert(spec.specifier.clone(), dep_id);
            self.edges.push(ImportEdge {
                module_id: id,
                specifier: spec.specifier,
                dep_id,
                import: spec.import,
            });
        }

        self.visiting.remove(&path);
        self.ordered.push(LoadedModule {
            id,
            path,
            source_file,
            resolved_imports,
            compile_time_imports: BTreeSet::new(),
        });
        Ok(id)
    }

    /// Classifies every export of every loaded module, then keeps only the
    /// modules that are reachable through runtime-relevant imports.
    fn finalize(&mut self) {
        let export_kinds = self.compute_export_kinds();

        let mut runtime_imports: BTreeMap<usize, BTreeMap<String, usize>> = BTreeMap::new();
        let mut compile_time_imports: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for edge in &self.edges {
            let dep_exports = export_kinds.get(&edge.dep_id);
            let runtime = import_needs_runtime(&edge.import, dep_exports);
            if runtime {
                runtime_imports
                    .entry(edge.module_id)
                    .or_default()
                    .insert(edge.specifier.clone(), edge.dep_id);
            } else {
                compile_time_imports
                    .entry(edge.module_id)
                    .or_default()
                    .insert(edge.specifier.clone());
            }
        }

        // Only modules reachable through runtime imports take part in the
        // runtime program; a module that is imported for its macros alone is
        // never initialised.
        let mut reachable = BTreeSet::new();
        let mut pending = self
            .ordered
            .last()
            .map(|module| module.id)
            .into_iter()
            .collect::<Vec<_>>();
        while let Some(id) = pending.pop() {
            if !reachable.insert(id) {
                continue;
            }
            if let Some(deps) = runtime_imports.get(&id) {
                pending.extend(deps.values().copied());
            }
        }

        let mut kept = Vec::new();
        for module in std::mem::take(&mut self.ordered) {
            if !reachable.contains(&module.id) {
                continue;
            }
            kept.push(LoadedModule {
                id: module.id,
                path: module.path,
                source_file: module.source_file,
                resolved_imports: runtime_imports.get(&module.id).cloned().unwrap_or_default(),
                compile_time_imports: compile_time_imports
                    .get(&module.id)
                    .cloned()
                    .unwrap_or_default(),
            });
        }
        self.ordered = kept;
    }

    /// Computes the export table of every loaded module, classifying each
    /// exported binding as a runtime value or a compile-time-only declaration.
    ///
    /// Re-exports (`export ... from "./other"`) are resolved through a
    /// fixpoint so that chains of re-exports converge.
    fn compute_export_kinds(&self) -> BTreeMap<usize, BTreeMap<String, ExportKind>> {
        let mut locals: BTreeMap<usize, BTreeMap<String, ExportKind>> = BTreeMap::new();
        for module in &self.ordered {
            let mut bindings = BTreeMap::new();
            for statement in &module.source_file.statements {
                for (name, kind) in declared_bindings(statement) {
                    bindings.insert(name, kind);
                }
            }
            locals.insert(module.id, bindings);
        }

        let mut exports: BTreeMap<usize, BTreeMap<String, ExportKind>> = BTreeMap::new();
        for _ in 0..=self.ordered.len() {
            let mut changed = false;
            for module in &self.ordered {
                let local = locals.get(&module.id).cloned().unwrap_or_default();
                let mut table: BTreeMap<String, ExportKind> = BTreeMap::new();
                for statement in &module.source_file.statements {
                    let ast::StatementKind::Export(export) = &statement.kind else {
                        continue;
                    };
                    match &export.kind {
                        ast::ExportKind::Declaration(inner)
                        | ast::ExportKind::DefaultDeclaration(inner) => {
                            let mut kinds = declared_bindings(inner);
                            if matches!(export.kind, ast::ExportKind::DefaultDeclaration(_)) {
                                let kind = kinds
                                    .first()
                                    .map(|(_, kind)| *kind)
                                    .unwrap_or(ExportKind::Runtime);
                                kinds.push(("default".to_owned(), kind));
                            }
                            for (name, kind) in kinds {
                                changed |= insert_export_kind(&mut table, name, kind);
                            }
                        }
                        ast::ExportKind::DefaultExpression(_) => {
                            changed |= insert_export_kind(
                                &mut table,
                                "default".to_owned(),
                                ExportKind::Runtime,
                            );
                        }
                        ast::ExportKind::Named {
                            is_type_only: false,
                            specifiers,
                            source: None,
                        } => {
                            for specifier in specifiers {
                                if specifier.is_type_only {
                                    continue;
                                }
                                let Some(local_name) = specifier.local.as_identifier() else {
                                    continue;
                                };
                                let exported = specifier
                                    .exported
                                    .as_ref()
                                    .and_then(|name| name.as_identifier())
                                    .unwrap_or(local_name);
                                let kind = local
                                    .get(&local_name.name)
                                    .copied()
                                    .unwrap_or(ExportKind::Runtime);
                                changed |=
                                    insert_export_kind(&mut table, exported.name.clone(), kind);
                            }
                        }
                        ast::ExportKind::Named {
                            is_type_only: false,
                            specifiers,
                            source: Some(source),
                        } => {
                            let dep = module
                                .resolved_imports
                                .get(&source.value)
                                .and_then(|dep_id| exports.get(dep_id));
                            for specifier in specifiers {
                                if specifier.is_type_only {
                                    continue;
                                }
                                let Some(imported) = specifier.local.as_identifier() else {
                                    continue;
                                };
                                let exported = specifier
                                    .exported
                                    .as_ref()
                                    .and_then(|name| name.as_identifier())
                                    .unwrap_or(imported);
                                let kind = dep
                                    .and_then(|table| table.get(&imported.name))
                                    .copied()
                                    .unwrap_or(ExportKind::Runtime);
                                changed |=
                                    insert_export_kind(&mut table, exported.name.clone(), kind);
                            }
                        }
                        ast::ExportKind::All {
                            is_type_only: false,
                            namespace,
                            source,
                        } => {
                            let dep = module
                                .resolved_imports
                                .get(&source.value)
                                .and_then(|dep_id| exports.get(dep_id));
                            if let Some(dep) = dep {
                                if let Some(namespace) =
                                    namespace.as_ref().and_then(|name| name.as_identifier())
                                {
                                    changed |= insert_export_kind(
                                        &mut table,
                                        namespace.name.clone(),
                                        ExportKind::Runtime,
                                    );
                                } else {
                                    for (name, kind) in dep {
                                        if name == "default" {
                                            continue;
                                        }
                                        changed |=
                                            insert_export_kind(&mut table, name.clone(), *kind);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let entry = exports.entry(module.id).or_default();
                for (name, kind) in table {
                    changed |= insert_export_kind(entry, name, kind);
                }
            }
            if !changed {
                break;
            }
        }
        exports
    }
}

/// Inserts `kind` for `name`, reporting whether the table changed.
fn insert_export_kind(
    table: &mut BTreeMap<String, ExportKind>,
    name: String,
    kind: ExportKind,
) -> bool {
    match table.get(&name) {
        Some(existing) if *existing == kind => false,
        Some(existing) => {
            // A name that is both a runtime value and a compile-time
            // declaration stays a runtime value: the runtime binding is the
            // one the importer can observe.
            let merged = if *existing == ExportKind::Runtime || kind == ExportKind::Runtime {
                ExportKind::Runtime
            } else {
                ExportKind::CompileTime
            };
            let changed = merged != *existing;
            table.insert(name, merged);
            changed
        }
        None => {
            table.insert(name, kind);
            true
        }
    }
}

/// Lists the top-level bindings a statement declares, together with their
/// runtime or compile-time nature.
fn declared_bindings(statement: &ast::Statement) -> Vec<(String, ExportKind)> {
    let mut out = Vec::new();
    match &statement.kind {
        ast::StatementKind::Macro(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::CompileTime));
        }
        ast::StatementKind::Annotation(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::CompileTime));
        }
        ast::StatementKind::Interface(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::CompileTime));
        }
        ast::StatementKind::TypeAlias(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::CompileTime));
        }
        ast::StatementKind::Function(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::Runtime));
        }
        ast::StatementKind::Class(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::Runtime));
        }
        ast::StatementKind::Enum(declaration) => {
            out.push((declaration.name.name.clone(), ExportKind::Runtime));
        }
        ast::StatementKind::Variable(variable) => {
            let mut names = Vec::new();
            for declarator in &variable.declarations {
                collect_binding_names(&declarator.pattern, &mut names);
            }
            for name in names {
                out.push((name, ExportKind::Runtime));
            }
        }
        ast::StatementKind::Namespace(declaration) => {
            if let Some(first) = declaration.name.segments.first() {
                out.push((first.name.clone(), ExportKind::Runtime));
            }
        }
        _ => {}
    }
    out
}

/// Decides whether an import requires the imported module at runtime.
///
/// An import that binds only compile-time declarations (macros, annotations,
/// interfaces or types) never needs a runtime binding and never triggers a
/// runtime module initialisation.
fn import_needs_runtime(
    import: &ast::ImportDeclaration,
    dep_exports: Option<&BTreeMap<String, ExportKind>>,
) -> bool {
    if import.is_type_only {
        return false;
    }
    if import.default_import.is_none()
        && import.namespace_import.is_none()
        && import.named_imports.is_empty()
    {
        // A side-effect-only import (`import "./init"`) executes the target
        // module for its initialization effects. Tree shaking decides later
        // whether those effects are observable or the module is pure.
        return true;
    }
    let Some(exports) = dep_exports else {
        // The imported module could not be classified: keep it in the runtime
        // graph so that the usual diagnostics stay observable.
        return true;
    };
    if import.default_import.is_some() && exports.get("default") == Some(&ExportKind::Runtime) {
        return true;
    }
    if import.namespace_import.is_some()
        && exports.values().any(|kind| *kind == ExportKind::Runtime)
    {
        return true;
    }
    for specifier in &import.named_imports {
        if specifier.is_type_only {
            continue;
        }
        let Some(imported) = specifier.imported.as_identifier() else {
            return true;
        };
        match exports.get(&imported.name) {
            Some(ExportKind::Runtime) => return true,
            Some(ExportKind::CompileTime) => {}
            // An unknown binding is treated conservatively: the imported module
            // stays a runtime dependency so the missing export is reported by
            // the regular lowering path.
            None => return true,
        }
    }
    false
}

/// A relative import statement found in a module.
struct RelativeImport {
    specifier: String,
    span: Span,
    import: ast::ImportDeclaration,
}

fn collect_relative_specifiers(source_file: &ast::SourceFile) -> Vec<RelativeImport> {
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
                    out.push(RelativeImport {
                        specifier: spec.clone(),
                        span: import.source.span,
                        import: import.clone(),
                    });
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
                        out.push(RelativeImport {
                            specifier: src.value.clone(),
                            span: src.span,
                            import: ast::ImportDeclaration {
                                span: export.span,
                                annotations: Vec::new(),
                                is_type_only: false,
                                default_import: None,
                                namespace_import: None,
                                named_imports: specifiers
                                    .iter()
                                    .map(|specifier| ast::ImportSpecifier {
                                        span: specifier.span,
                                        is_type_only: specifier.is_type_only,
                                        imported: specifier.local.clone(),
                                        local: None,
                                    })
                                    .collect(),
                                source: src.clone(),
                            },
                        });
                    }
                }
                ast::ExportKind::All {
                    is_type_only: false,
                    namespace,
                    source: src,
                } if is_relative_specifier(&src.value) && seen.insert(src.value.clone()) => {
                    // `export * from "./other"` re-exports every binding of the
                    // target module, so the edge behaves like a namespace
                    // import of that module.
                    let namespace_name = namespace
                        .as_ref()
                        .and_then(|name| name.as_identifier())
                        .map(|identifier| identifier.name.clone())
                        .unwrap_or_else(|| "$export_all".to_owned());
                    out.push(RelativeImport {
                        specifier: src.value.clone(),
                        span: src.span,
                        import: ast::ImportDeclaration {
                            span: export.span,
                            annotations: Vec::new(),
                            is_type_only: false,
                            default_import: None,
                            namespace_import: Some(ast::Identifier::new(src.span, namespace_name)),
                            named_imports: Vec::new(),
                            source: src.clone(),
                        },
                    });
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
